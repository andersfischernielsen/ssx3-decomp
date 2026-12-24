//! `worldpainterman_2` (worldpainter), native (`docs/plans/single-loop.md`, cluster n26,
//! list `list-n26-worldpainter-worldpainterman-2`): the world-painter manager's static
//! initialiser and its global-constructor entry from `src/worldpainter/worldpainterman.cpp`.
//!
//! `cWorldPainterMan_StaticInitDestroy` is a leaf static-data initialiser: only for
//! `priority == 0xffff` and `initialize != 0` (both whole 64-bit comparisons) it zeroes
//! `kNullNameField_3` at `gp+0x2268` (two words), fills the fourteen `sFlags` region-type
//! records at `gp+0x2270`..`gp+0x22d8` (8-byte stride, low word `id | id << 8`; the second
//! word of each record is left untouched), and constructs the 56 static `sColor` records at
//! `0x004d_42b8`..`0x004d_4634` from the gp-relative float literal pool (`gp - 0x4300` ..
//! `gp - 0x4410`). The original body's scheduled byte writes and read-backs for the flags
//! collapse to the same final low words; no call or reader observes the intermediate byte.
//!
//! `cWorldPainterMan_GlobalCtors` calls `cWorldPainterMan_StaticInitDestroy(1, 0xffff)` and
//! returns the callee's whole 64-bit `v0`. The call stays a guest call by address so the
//! call log matches the generated body while the callee is still register-level.
//!
//! Floats: the colour words are raw 32-bit copies through the FPU load/store of the old body
//! (no arithmetic or rounding); the typed code copies the same little-endian words with
//! 32-bit guest loads and stores.
//!
//! Not reproduced on purpose: cycle charges, the guest stack frame and its register saves,
//! stale FPU/scratch registers, and the intermediate `sb` writes before the `sFlags` words
//! are finalised. The live `v0` is preserved for both functions (`0xffff` for a rejected
//! priority, `1` for `initialize == 0`, `0x004d_0000` after the full initialise).
//! Kernel services: none.

use crate::abi::{arg64, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Static constants. -------------------------------------------------------------------------

/// `cWorldPainterMan_StaticInitDestroy` (0x002b_bc38).
const STATIC_INIT_DESTROY: u32 = 0x002b_bc38;

/// `D_004D42B8`: the first of the 56 static `sColor` records (16 bytes each).
const STATIC_COLOR_BASE: u32 = 0x004d_42b8;
const STATIC_COLOR_COUNT: usize = 56;

/// `kNullNameField_3` (`gp+0x2268`, two words) and the fourteen 8-byte `sFlags` records
/// (`gp+0x2270`..`gp+0x22d8`).
const GP_NULL_NAME_FIELD: u32 = 0x2268;
const GP_REGION_TYPES: u32 = 0x2270;
const REGION_TYPE_STRIDE: u32 = 8;
const REGION_TYPE_COUNT: u32 = 14;

/// One float component of a static `sColor`: a literal, or a word of the gp-relative
/// constant pool (`gp - offset`).
#[derive(Clone, Copy)]
enum ColorComp {
    Bits(u32),
    Pool(u32),
}

static STATIC_COLORS: [[ColorComp; 4]; STATIC_COLOR_COUNT] = [
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f000000),
    ], // 0x4d42b8
    [
        ColorComp::Pool(0x4410),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x00000000),
    ], // 0x4d42c8
    [
        ColorComp::Pool(0x440c),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x00000000),
    ], // 0x4d42d8
    [
        ColorComp::Pool(0x4408),
        ColorComp::Pool(0x43f8),
        ColorComp::Pool(0x43f4),
        ColorComp::Pool(0x4404),
    ], // 0x4d42e8
    [
        ColorComp::Pool(0x4400),
        ColorComp::Pool(0x43f0),
        ColorComp::Pool(0x43ec),
        ColorComp::Bits(0x00000000),
    ], // 0x4d42f8
    [
        ColorComp::Pool(0x43fc),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x00000000),
    ], // 0x4d4308
    [
        ColorComp::Pool(0x43e8),
        ColorComp::Pool(0x43cc),
        ColorComp::Pool(0x43c8),
        ColorComp::Pool(0x43e4),
    ], // 0x4d4318
    [
        ColorComp::Pool(0x43e0),
        ColorComp::Pool(0x43c4),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
    ], // 0x4d4328
    [
        ColorComp::Pool(0x43dc),
        ColorComp::Pool(0x43c0),
        ColorComp::Pool(0x43bc),
        ColorComp::Bits(0x00000000),
    ], // 0x4d4338
    [
        ColorComp::Pool(0x43d8),
        ColorComp::Pool(0x43b8),
        ColorComp::Pool(0x43b4),
        ColorComp::Pool(0x43d4),
    ], // 0x4d4348
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
    ], // 0x4d4358
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x00000000),
        ColorComp::Bits(0x00000000),
        ColorComp::Bits(0x00000000),
    ], // 0x4d4368
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(0x43d0),
        ColorComp::Pool(0x43b0),
        ColorComp::Pool(0x43d0),
    ], // 0x4d4378
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
    ], // 0x4d4388
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
    ], // 0x4d4398
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x00000000),
        ColorComp::Bits(0x00000000),
        ColorComp::Bits(0x00000000),
    ], // 0x4d43a8
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x00000000),
        ColorComp::Bits(0x00000000),
        ColorComp::Bits(0x00000000),
    ], // 0x4d43b8
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
    ], // 0x4d43c8
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f000000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f000000),
    ], // 0x4d43d8
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f000000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f000000),
    ], // 0x4d43e8
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f000000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f000000),
    ], // 0x4d43f8
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(0x43a8),
        ColorComp::Pool(0x43a4),
        ColorComp::Pool(0x43ac),
    ], // 0x4d4408
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(0x43a0),
        ColorComp::Bits(0x00000000),
    ], // 0x4d4418
    [
        ColorComp::Pool(0x439c),
        ColorComp::Pool(0x4390),
        ColorComp::Pool(0x438c),
        ColorComp::Bits(0x00000000),
    ], // 0x4d4428
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
    ], // 0x4d4438
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(0x4388),
        ColorComp::Bits(0x00000000),
    ], // 0x4d4448
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(0x4384),
        ColorComp::Pool(0x4380),
        ColorComp::Bits(0x00000000),
    ], // 0x4d4458
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(0x437c),
        ColorComp::Pool(0x4378),
        ColorComp::Pool(0x4398),
    ], // 0x4d4468
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(0x436c),
        ColorComp::Pool(0x4374),
        ColorComp::Bits(0x3f800000),
    ], // 0x4d4478
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(0x4370),
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(0x4394),
    ], // 0x4d4488
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
    ], // 0x4d4498
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
    ], // 0x4d44a8
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(0x435c),
        ColorComp::Pool(0x4358),
        ColorComp::Bits(0x00000000),
    ], // 0x4d44b8
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
    ], // 0x4d44c8
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(0x4354),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x00000000),
    ], // 0x4d44d8
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
    ], // 0x4d44e8
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x00000000),
        ColorComp::Bits(0x00000000),
    ], // 0x4d44f8
    [
        ColorComp::Pool(0x4368),
        ColorComp::Bits(0x00000000),
        ColorComp::Bits(0x00000000),
        ColorComp::Bits(0x00000000),
    ], // 0x4d4508
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(0x4350),
        ColorComp::Pool(0x434c),
        ColorComp::Pool(0x4364),
    ], // 0x4d4518
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(0x4348),
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(0x4360),
    ], // 0x4d4528
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(0x433c),
        ColorComp::Bits(0x00000000),
    ], // 0x4d4538
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(0x4338),
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(0x4344),
    ], // 0x4d4548
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
    ], // 0x4d4558
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(0x436c),
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(0x436c),
    ], // 0x4d4568
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x00000000),
        ColorComp::Bits(0x00000000),
    ], // 0x4d4578
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x00000000),
        ColorComp::Bits(0x00000000),
    ], // 0x4d4588
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x00000000),
        ColorComp::Bits(0x00000000),
    ], // 0x4d4598
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(0x4334),
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(0x4340),
    ], // 0x4d45a8
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(0x4330),
        ColorComp::Pool(0x432c),
    ], // 0x4d45b8
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(0x4320),
        ColorComp::Bits(0x00000000),
    ], // 0x4d45c8
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(0x431c),
        ColorComp::Pool(0x4318),
        ColorComp::Bits(0x00000000),
    ], // 0x4d45d8
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(0x4314),
        ColorComp::Pool(0x4310),
        ColorComp::Bits(0x00000000),
    ], // 0x4d45e8
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(0x430c),
        ColorComp::Pool(0x4308),
        ColorComp::Pool(0x4328),
    ], // 0x4d45f8
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Pool(0x4304),
        ColorComp::Pool(0x4300),
        ColorComp::Pool(0x4324),
    ], // 0x4d4608
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x00000000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x00000000),
    ], // 0x4d4618
    [
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x3f800000),
        ColorComp::Bits(0x00000000),
        ColorComp::Bits(0x00000000),
    ], // 0x4d4628
];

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

// --- cWorldPainterMan_StaticInitDestroy (0x002bbc38). ------------------------------------------

/// `void cWorldPainterMan_StaticInitDestroy(int initialize, int priority)` (0x002bbc38): build
/// the region-type table and the 56 static colours when `priority == 0xffff` and
/// `initialize != 0`; returns the old body's live `v0` (`0xffff`, `1`, or `0x004d_0000`).
pub fn c_world_painter_man_static_init_destroy(c: &mut Cpu, initialize: u64, priority: u64) -> u64 {
    if priority != 0xffff {
        return 0xffff;
    }
    if initialize == 0 {
        return 1;
    }
    let gp = c.g[GP][0] as u32;
    for (i, color) in STATIC_COLORS.iter().enumerate() {
        for (j, comp) in color.iter().enumerate() {
            let v = match *comp {
                ColorComp::Bits(bits) => bits,
                ColorComp::Pool(off) => c.bus.read32(gp.wrapping_sub(off)),
            };
            c.bus
                .write32(STATIC_COLOR_BASE + 16 * i as u32 + 4 * j as u32, v);
        }
    }
    for off in [GP_NULL_NAME_FIELD, GP_NULL_NAME_FIELD + 4] {
        c.bus.write32(gp.wrapping_add(off), 0);
    }
    let mut at = GP_REGION_TYPES;
    for id in 0..REGION_TYPE_COUNT {
        c.bus.write32(gp.wrapping_add(at), (id << 8) | id);
        at = at.wrapping_add(REGION_TYPE_STRIDE);
    }
    0x004d_0000
}

// --- cWorldPainterMan_GlobalCtors (0x2bc4e0). --------------------------------------------------

/// `void cWorldPainterMan_GlobalCtors(void)` (0x2bc4e0): call the static initialiser with
/// `(1, 0xffff)` and return its whole 64-bit `v0`; the call unwinds the caller on an event.
pub fn wp_man_global_ctors(c: &mut Cpu) -> R<u64> {
    call_full(c, STATIC_INIT_DESTROY, [1, 0xffff, 0, 0, 0, 0, 0, 0])
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_c_world_painter_man_static_init_destroy(c: &mut Cpu) {
    let v = c_world_painter_man_static_init_destroy(c, arg64(c, 0), arg64(c, 1));
    c.g[V0][0] = v;
    ret(c);
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_wp_man_global_ctors(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = wp_man_global_ctors(c);
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002b_bc38,
        a_c_world_painter_man_static_init_destroy,
        "cWorldPainterMan_StaticInitDestroy",
    ),
    (
        0x002b_c4e0,
        a_wp_man_global_ctors,
        "cWorldPainterMan_GlobalCtors",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n26/gates.tsv` row
    /// `worldpainterman_2`).
    const GATE: u32 = DATA + 0x3be0;
    const MAGIC: u32 = 0x5e26_000c;

    /// Private fixture range: `0x01c0_0000 .. 0x01c4_0000`.
    const F: u32 = 0x01c0_0000;
    const RESULT: u32 = F;
    const CTRL: u32 = F + 0x100;
    const CTRL_UNWIND_STATIC_INIT: u32 = CTRL + 4;
    const UNWIND_PC: u32 = 0x00de_ad00;

    /// Gated fake of `cWorldPainterMan_StaticInitDestroy`: returns a full 64-bit deterministic
    /// hash of `(a0, a1)`, and optionally unwinds the caller through the `CTRL` word.
    fn fake_static_init(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_static_init),
                ssx3_ee::s08::f_002bbc38__generated,
            );
        }
        let h = fakes::mix(c.g[A0][0] ^ c.g[A1][0].rotate_left(19) ^ 0x33);
        c.g[V0][0] = h;
        if c.bus.read32(CTRL_UNWIND_STATIC_INIT) != 0 {
            c.pc = UNWIND_PC;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn base(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002BBC38),
            fake_static_init,
            prev_cell(fake_static_init),
        );
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);
        c.bus.write64(RESULT, 0);
        r
    }

    // --- cWorldPainterMan_StaticInitDestroy. --------------------------------------------------

    fn old_static_init(c: &mut Cpu) {
        ssx3_ee::s08::f_002bbc38__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_static_init(c: &mut Cpu) {
        a_c_world_painter_man_static_init_destroy(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// Branches by `seed % 6`: 0 priority not `0xffff`; 1 priority low word `0xffff` with high
    /// bits set (whole 64-bit reject); 2 exact `0xffff` with `initialize == 0`; 3 exact
    /// `0xffff` with only high bits in `initialize` (full init); 4 and 5 full init. The gp
    /// literal pool, all 56 static colours and the gp name/region-type area are pre-filled
    /// with random words, so every byte of the no-write and full-init paths is compared,
    /// including the untouched second word of each 8-byte `sFlags` record. The live `v0` of
    /// all three paths is captured into `RESULT`.
    #[test]
    fn c_world_painter_man_static_init_destroy_boundary() {
        fakes::boundary_mapped(
            old_static_init,
            new_static_init,
            48,
            &|c, seed| {
                let mut r = base(c, seed, 0x002b_bc38);
                c.g[GP][0] = GAME_GP as u64;
                for off in (0x4300u32..=0x4410).step_by(4) {
                    let v = r.next_u32();
                    c.bus.write32(GAME_GP.wrapping_sub(off), v);
                }
                fill(c, &mut r, STATIC_COLOR_BASE, 0x380 / 4);
                fill(
                    c,
                    &mut r,
                    GAME_GP.wrapping_add(GP_NULL_NAME_FIELD),
                    0x78 / 4,
                );
                match seed % 6 {
                    0 => {
                        let mut p = r.next_u32() as u64;
                        if p == 0xffff {
                            p = 0xfffe;
                        }
                        c.g[A1][0] = p;
                        c.g[A0][0] = full64(&mut r);
                    }
                    1 => {
                        let hi = 1 + (r.next_u32() as u64 & 0x7fff_ffff);
                        c.g[A1][0] = (hi << 32) | 0xffff;
                        c.g[A0][0] = 1;
                    }
                    2 => {
                        c.g[A1][0] = 0xffff;
                        c.g[A0][0] = 0;
                    }
                    3 => {
                        c.g[A1][0] = 0xffff;
                        c.g[A0][0] = 0x1_0000_0000;
                    }
                    4 => {
                        c.g[A1][0] = 0xffff;
                        c.g[A0][0] = 1;
                    }
                    _ => {
                        c.g[A1][0] = 0xffff;
                        let mut a0 = full64(&mut r);
                        if a0 == 0 {
                            a0 = 0x8000_0000_0000_0000;
                        }
                        c.g[A0][0] = a0;
                    }
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cWorldPainterMan_GlobalCtors. --------------------------------------------------------

    fn old_global_ctors(c: &mut Cpu) {
        ssx3_ee::s08::f_002bc4e0__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_global_ctors(c: &mut Cpu) {
        a_wp_man_global_ctors(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// Branches by `seed % 5`: the static initialiser returns normally (call logged with
    /// `a0 = 1`, `a1 = 0xffff`, the fake's whole 64-bit `v0` left in `v0` and copied to
    /// `RESULT`) for seeds 0..3, and unwinds at the call (`seed % 5 == 4`, early return with
    /// the fake's `v0` and `pc` untouched) for the rest. Incoming `a0`..`a3` are randomized to
    /// prove the wrapper overwrites `a0`/`a1`.
    #[test]
    fn wp_man_global_ctors_boundary() {
        fakes::boundary(old_global_ctors, new_global_ctors, 40, &|c, seed| {
            let mut r = base(c, seed, 0x002b_c4e0);
            c.bus
                .write32(CTRL_UNWIND_STATIC_INIT, (seed % 5 == 4) as u32);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }
}
