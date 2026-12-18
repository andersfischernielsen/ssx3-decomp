//! `ps2bezierman` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-ps2bezierman-1`): the `PS2BezierMan` constructor and destructor.
//!
//! The manager stays in guest RAM at its game layout: the object v-table pointer at `+0x4` and
//! the embedded `BezierPatchCache` at `+0x10`. The constructor runs the base constructor, installs
//! the `PS2BezierMan` v-table (`0x0049_3760`), constructs the patch cache and runs `Init`, then
//! returns its whole incoming `this`. The destructor installs the same v-table, frees the VIF
//! caches and runs the base destructor with the caller's whole `flags`.
//!
//! The callees are already typed in this crate (`PS2BezierMan_FreeCaches`, `BezierManBase_dtor`,
//! `BezierManBase_ctor`, `BezierPatchCache_ctor`, `PS2BezierMan_Init`), but they stay by-address
//! calls through the shard wrappers with whole 64-bit argument lanes so the call logs match the
//! generated twins'. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, and scratch `v0`/`v1` left before the calls. Kernel services: none.

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. --------------------------------------------------------

/// `void PS2BezierMan_FreeCaches(PS2BezierMan* self)` (0x0038_b0f8).
const PS2_BEZIER_MAN_FREE_CACHES: u32 = 0x0038_b0f8;
/// `void BezierManBase_dtor(BezierManBase* self, int flags)` (0x0037_4ca8).
const BEZIER_MAN_BASE_DTOR: u32 = 0x0037_4ca8;
/// `BezierManBase* BezierManBase_ctor(BezierManBase* self)` (0x0037_4c90).
const BEZIER_MAN_BASE_CTOR: u32 = 0x0037_4c90;
/// `BezierPatchCache* BezierPatchCache_ctor(BezierPatchCache* self)` (0x0037_2b30).
const BEZIER_PATCH_CACHE_CTOR: u32 = 0x0037_2b30;
/// `void PS2BezierMan_Init(PS2BezierMan* self)` (0x0038_af30).
const PS2_BEZIER_MAN_INIT: u32 = 0x0038_af30;

// --- Guest object offsets and constants. -------------------------------------------------------

/// Object v-table pointer (`BezierManBase` layout).
const OBJ_VTABLE: u32 = 0x04;
/// Embedded `BezierPatchCache` (`PS2BezierMan` layout).
const PATCH_CACHE: u32 = 0x10;
/// `cPS2BezierMan` v-table installed by the constructor and destructor (`D_00493760`).
const PS2_BEZIER_MAN_VTABLE: u32 = 0x0049_3760;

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

// --- PS2BezierMan_dtor (0x38aeb0). -------------------------------------------------------------

/// `void PS2BezierMan_dtor(PS2BezierMan* this, int flags)` (0x0038_aeb0, `cPS2BezierMan::~`):
/// install the bezier manager v-table at `this+4`, free the caches and run the bezier-base
/// destructor with the whole incoming flags.
pub fn ps2_bezier_man_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    c.sw(this.wrapping_add(OBJ_VTABLE), PS2_BEZIER_MAN_VTABLE as u64);
    call_full(
        c,
        PS2_BEZIER_MAN_FREE_CACHES,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        BEZIER_MAN_BASE_DTOR,
        [this_full, flags_full, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- PS2BezierMan_ctor (0x38ae60). -------------------------------------------------------------

/// `PS2BezierMan* PS2BezierMan_ctor(PS2BezierMan* this)` (0x0038_ae60, `cPS2BezierMan::`): run
/// the base constructor, install the v-table at `this+4`, construct the patch cache at
/// `this+0x10`, run `PS2BezierMan_Init` and return the whole incoming `this`.
pub fn ps2_bezier_man_ctor(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    call_full(c, BEZIER_MAN_BASE_CTOR, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(this.wrapping_add(OBJ_VTABLE), PS2_BEZIER_MAN_VTABLE as u64);
    let cache = sx(this.wrapping_add(PATCH_CACHE));
    call_full(c, BEZIER_PATCH_CACHE_CTOR, [cache, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, PS2_BEZIER_MAN_INIT, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(this_full)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ps2_bezier_man_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_bezier_man_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_ps2_bezier_man_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_bezier_man_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0038_aeb0, a_ps2_bezier_man_dtor, "PS2BezierMan_dtor"),
    (0x0038_ae60, a_ps2_bezier_man_ctor, "PS2BezierMan_ctor"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `ps2bezierman`).
    const GATE: u32 = DATA + 0x3ac0;
    const MAGIC: u32 = 0x5e25_003d;

    /// Private fixture range: `DATA + 0x160_0000 .. DATA + 0x164_0000`.
    const BASE: u32 = DATA + 0x160_0000;
    const RESULT: u32 = BASE + 0x3_fff8;

    const DTOR_ENTRY: u32 = 0x0038_aeb0;
    const CTOR_ENTRY: u32 = 0x0038_ae60;

    fn fake_free_caches(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_free_caches),
                ssx3_ee::s12::f_0038b0f8__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, PS2_BEZIER_MAN_FREE_CACHES, ra);
    }

    fn fake_base_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_base_dtor),
                ssx3_ee::s12::f_00374ca8__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, BEZIER_MAN_BASE_DTOR, ra);
    }

    fn fake_base_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_base_ctor),
                ssx3_ee::s12::f_00374c90__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, BEZIER_MAN_BASE_CTOR, ra);
    }

    fn fake_cache_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_cache_ctor),
                ssx3_ee::s12::f_00372b30__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, BEZIER_PATCH_CACHE_CTOR, ra);
    }

    fn fake_init(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_init), ssx3_ee::s12::f_0038af30__generated);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, PS2_BEZIER_MAN_INIT, ra);
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038B0F8),
                fake_free_caches,
                prev_cell(fake_free_caches),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00374CA8),
                fake_base_dtor,
                prev_cell(fake_base_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00374C90),
                fake_base_ctor,
                prev_cell(fake_base_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00372B30),
                fake_cache_ctor,
                prev_cell(fake_cache_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038AF30),
                fake_init,
                prev_cell(fake_init),
            );
        });
    }

    /// Seeds vary the low `this` address inside the fixture range, the upper 32 bits of the whole
    /// 64-bit `this`/`flags` arguments, and the memory around `this+4` (where the v-table is
    /// written); all `flags` classes (zero, low bit set/clear, high bits non-zero) are exercised.
    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => (r.next_u32() as u64) << 32,
        }
    }

    // --- PS2BezierMan_dtor. --------------------------------------------------------------------
    // Branch: single path (v-table store, FreeCaches call with whole `this`, BaseDtor call with
    // whole `this` and whole `flags`); both fake callees reached on every seed.

    #[test]
    fn ps2_bezier_man_dtor_boundary() {
        install_fakes();
        fn old_entry(c: &mut Cpu) {
            ssx3_ee::s12::f_0038aeb0__generated(c);
        }
        fn new_entry(c: &mut Cpu) {
            a_ps2_bezier_man_dtor(c);
        }
        fakes::boundary(old_entry, new_entry, 64, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ DTOR_ENTRY as u64, 0);
            c.pc = DTOR_ENTRY;
            c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
            c.bus.write32(GATE, MAGIC);
            let this_lo = BASE + 0x1000 + (seed % 0x40) * 4;
            fill(c, &mut r, this_lo, 0x20 / 4);
            let high = high_bits(&mut r, seed);
            let flags = match seed % 4 {
                0 => 0u64,
                1 => 1u64,
                2 => (0xdead_beefu64 << 32) | 0xffff_fffe,
                _ => ((r.next_u32() as u64) << 32) | ((r.next_u32() & 1) as u64),
            };
            c.g[A0][0] = high | this_lo as u64;
            c.g[A1][0] = flags;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    // --- PS2BezierMan_ctor. --------------------------------------------------------------------
    // Branch: single path (BaseCtor with whole `this`, v-table store at `this+4`, CacheCtor with
    // sign-extended `this+0x10`, Init with whole `this`, whole `this` returned); all three fake
    // callees reached on every seed.

    #[test]
    fn ps2_bezier_man_ctor_boundary() {
        install_fakes();
        fn old_entry(c: &mut Cpu) {
            ssx3_ee::s12::f_0038ae60__generated(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fn new_entry(c: &mut Cpu) {
            a_ps2_bezier_man_ctor(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fakes::boundary(old_entry, new_entry, 64, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ CTOR_ENTRY as u64, 0);
            c.pc = CTOR_ENTRY;
            c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
            c.bus.write32(GATE, MAGIC);
            c.bus.write64(RESULT, 0);
            let this_lo = BASE + 0x2000 + (seed % 0x40) * 4;
            fill(c, &mut r, this_lo, 0x20 / 4);
            let high = high_bits(&mut r, seed);
            c.g[A0][0] = high | this_lo as u64;
            c.g[A1][0] = r.next_u32() as u64;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }
}
