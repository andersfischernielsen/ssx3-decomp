//! `worldlightman_6` (visualfx), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-worldlightman-6`): the second half of the attached-emitter type-data
//! initialiser from `src/visualfx/worldlightman.cpp`.
//!
//! `AttachedEmitterTypeData_InitPart2` fills emitter types 10 through 19 (ten `0x110`-byte
//! records at `base + 0xaa0 .. base + 0x1540`, where `base` is the pointer stored at
//! `gp + 0xac0`). The old body is a straight line of 680 32-bit stores that loads its float
//! literals from the `.lit4` pool via `gp - 0x35f0 ..`; the typed body embeds those exact
//! words and writes each record word in order. It leaves `v0` holding the sign-extended base
//! pointer, as the old body did (`lw v0, 0xac0(gp)` at entry), and returns it through the
//! adapter.
//!
//! Not reproduced on purpose: cycle charges, the guest stack frame and the `f20`..`f31`
//! save/restore, volatile GPR/FPU register leftovers, and the gp-relative literal loads (the
//! constants are embedded). Kernel services: none.

use crate::abi::ret;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

// --- Guest data and table. ---------------------------------------------------------------------

/// `gp + 0xac0`: the global pointer to the 5440-byte attached-emitter type-data array.
const GP_TYPE_DATA_ARRAY: u32 = 0xac0;
/// Emitter type 10 starts `10 * 0x110` bytes into the type-data array.
const EMITTER_TYPE_10_OFFSET: u32 = 0xaa0;

/// Emitter types 10..19: ten `0x110`-byte records (`0xaa0..0x1540` from the array base), 680
/// 32-bit words. The old body loaded each float from the `.lit4` pool and each integer from a
/// constant register; these are those exact bit patterns in table order.
const EMITTER_TYPE_DATA_10_TO_19: [u32; 680] = [
    0x00000005, 0x00000000, 0xbf800000, 0x3f4ccccd, 0x40a00000, 0x3e800000, 0x00000000, 0x3dcccccd,
    0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000,
    0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x43c80000, 0x00000000, 0x00000000,
    0x00000000, 0x43c80000, 0x00000000, 0x00000000, 0x00000000, 0x43c80000, 0x00000000, 0x00000000,
    0xc3390000, 0x3f800000, 0x3f800000, 0x3ec83127, 0x3d71a9fc, 0x00000000, 0x3f800000, 0x3f790625,
    0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x3eb3f7cf, 0x00000000,
    0x00000000, 0x00000029, 0x00000000, 0x00000000, 0x00000001, 0x41a00000, 0x3f99999a, 0x00000000,
    0x00000000, 0x41820000, 0x40400000, 0x41900000, 0x00000000, 0x00000000, 0x00000000, 0x00000000,
    0x430c0000, 0x3f800000, 0x3ee66666, 0x3f333333, 0x0000000a, 0x00000000, 0xbf800000, 0x3f800000,
    0x40800000, 0x3f99999a, 0x40a00000, 0x40000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000,
    0x418e0000, 0x00000000, 0x00000000, 0x00000000, 0x418e0000, 0x00000000, 0x00000000, 0x00000000,
    0x00000000, 0x42960000, 0x00000000, 0x00000000, 0x00000000, 0x42960000, 0x00000000, 0x00000000,
    0x00000000, 0x42f00000, 0x00000000, 0x00000000, 0x41200000, 0x3f1051ec, 0x3f43e76d, 0x3f41db23,
    0x3f46872b, 0x00000000, 0x3f800000, 0x3f800000, 0x3f800000, 0x00000000, 0x3cf3b646, 0x3cf3b646,
    0x00000000, 0x00000000, 0x3ee10625, 0x3edf5c29, 0x3ee5a1cb, 0x00000005, 0x00000001, 0x428c0000,
    0x00000001, 0x41a00000, 0x3f8ccccd, 0x00000000, 0x00000000, 0x42960000, 0x00000000, 0xc2700000,
    0x432c8000, 0x00000000, 0xc35f0000, 0x00000000, 0x425c0000, 0x3f800000, 0x3ed70a3d, 0x3e4ccccd,
    0x00000008, 0x00000004, 0xbf800000, 0x3f800000, 0x3727c5ac, 0x3c23d70a, 0x4121cac1, 0x00000000,
    0x3a83126f, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000,
    0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000,
    0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000,
    0x00000000, 0x3f800000, 0x3f800000, 0x3ec0624e, 0x3e610625, 0x00000000, 0x3f800000, 0x3f790625,
    0x00000000, 0x00000000, 0x3d3851ec, 0x3d3851ec, 0x3d46a7f0, 0x00000000, 0x3e8b851f, 0x00000000,
    0x00000000, 0x00000029, 0x00000000, 0x00000000, 0x00000001, 0x41a00000, 0x3f99999a, 0x00000000,
    0x00000000, 0x41820000, 0x40400000, 0x41900000, 0x00000000, 0x00000000, 0x00000000, 0x00000000,
    0x430c0000, 0x3f800000, 0x3f800000, 0x3f800000, 0x0000000f, 0x00000000, 0xbf800000, 0x3f800000,
    0x40000000, 0x3f99999a, 0x40200000, 0x40000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000,
    0x418e0000, 0x00000000, 0x00000000, 0x00000000, 0x418e0000, 0x00000000, 0x00000000, 0x00000000,
    0x00000000, 0x42af0000, 0x00000000, 0x00000000, 0x00000000, 0x43188000, 0x00000000, 0x00000000,
    0x00000000, 0x42c80000, 0x00000000, 0x00000000, 0x41200000, 0x3f1353f8, 0x3f2947ae, 0x3f260419,
    0x3f2b126f, 0x00000000, 0x3e8b851f, 0x3e8b851f, 0x3e91cac1, 0x00000000, 0x3cf3b646, 0x3cf3b646,
    0x00000000, 0x00000000, 0x3e7b22d1, 0x3e7b22d1, 0x3e889375, 0x00000005, 0x00000001, 0x43480000,
    0x00000001, 0x41a00000, 0x3f99999a, 0x00000000, 0x00000000, 0x42960000, 0x00000000, 0xc2700000,
    0x432c8000, 0x00000000, 0xc35f0000, 0x425c0000, 0x42d20000, 0x3f800000, 0x3f000000, 0x3e99999a,
    0x0000000a, 0x00000000, 0xbf800000, 0x3f800000, 0x406147d8, 0x3f99999a, 0x400f5c29, 0x40133333,
    0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x418e0000, 0x00000000, 0x00000000, 0x00000000,
    0x418e0000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x42af0000, 0x00000000, 0x00000000,
    0x00000000, 0x43188000, 0x00000000, 0x00000000, 0x00000000, 0x43870000, 0x00000000, 0x00000000,
    0x41200000, 0x3ea8f5c3, 0x3eb8f5c3, 0x3eb26e98, 0x3ec83127, 0x00000000, 0x00000000, 0x00000000,
    0x00000000, 0x00000000, 0x3e049ba6, 0x3e049ba6, 0x00000000, 0x00000000, 0x3ee3f7cf, 0x3ee3f7cf,
    0x3eeed917, 0x00000005, 0x00000001, 0x43960000, 0x00000001, 0x41a00000, 0x3f8ccccd, 0x00000000,
    0x00000000, 0x42960000, 0x00000000, 0xc2700000, 0x43480000, 0x00000000, 0xc3888000, 0x42d20000,
    0x430c0000, 0x3f800000, 0x3f800000, 0x3ecccccd, 0x00000001, 0x00000000, 0xbf800000, 0x3f800000,
    0x40800000, 0x3f800000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000,
    0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000,
    0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000,
    0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x3f800000, 0x3f800000, 0x3f800000,
    0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000, 0x00000000, 0x00000000, 0x00000000,
    0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000005, 0x00000001, 0x00000000,
    0x00000001, 0x41a00000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000,
    0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x430c0000, 0x3f800000, 0x3f800000, 0x3f800000,
    0x00000003, 0x00000000, 0xbf800000, 0x3f800000, 0x411374c7, 0x3db8572a, 0x4146a7f0, 0x3d9c28f6,
    0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x3dcccccd, 0x00000000, 0x00000000, 0x00000000,
    0x3dcccccd, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x41a00000, 0x00000000, 0x00000000,
    0x00000000, 0x41a00000, 0x00000000, 0x00000000, 0x00000000, 0x41a00000, 0x00000000, 0x00000000,
    0x00000000, 0x3ee89375, 0x00000000, 0x00000000, 0x3f800000, 0x00000000, 0x3f800000, 0x3f209375,
    0x3f7b53f8, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000,
    0x00000000, 0x00000005, 0x00000000, 0x00000000, 0x00000001, 0x41a00000, 0x3f99999a, 0x00000000,
    0x00000000, 0x41100000, 0x40c80000, 0x41100000, 0x00000000, 0x00000000, 0x00000000, 0x00000000,
    0x430c0000, 0x3f800000, 0x3ee66666, 0x3e75c28f, 0x00000008, 0x00000000, 0xbf800000, 0x3f800000,
    0x419b22d6, 0x3dcccccd, 0x4211a9fc, 0x3db851ec, 0x00000000, 0x00000000, 0x00000000, 0x00000000,
    0x40400000, 0x00000000, 0x00000000, 0x00000000, 0x40400000, 0x00000000, 0x00000000, 0x00000000,
    0x00000000, 0x42c80000, 0x00000000, 0x00000000, 0x00000000, 0x42c80000, 0x00000000, 0x00000000,
    0x00000000, 0x42c80000, 0x00000000, 0x00000000, 0x00000000, 0x3eebc6a8, 0x00000000, 0x00000000,
    0x00000000, 0x00000000, 0x3f800000, 0x3f800000, 0x3f800000, 0x00000000, 0x3f800000, 0x00000000,
    0x00000000, 0x00000000, 0x00000000, 0x3f800000, 0x00000000, 0x00000026, 0x00000000, 0x3fe00000,
    0x00000001, 0x41a00000, 0x3f99999a, 0x00000000, 0x00000000, 0x42100000, 0xc1740000, 0xc1400000,
    0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x430c0000, 0x3f800000, 0x3f3e147b, 0x40880000,
    0x00000003, 0x00000000, 0xbf800000, 0x3f800000, 0x41820c4f, 0x3e8b866e, 0x413f7cee, 0x3e0b851f,
    0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x41200000, 0x41200000,
    0x41200000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x43318000, 0x00000000, 0x00000000,
    0x00000000, 0x43728000, 0x00000000, 0x00000000, 0x00000000, 0x43728000, 0x00000000, 0x00000000,
    0xc3700000, 0x3f800000, 0x3f671aa0, 0x3f0b851f, 0x00000000, 0x00000000, 0x3e2dd2f2, 0x3c0f5c29,
    0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x3e2a7efa, 0x00000000, 0x3e7851ec, 0x00000000,
    0x00000000, 0x00000029, 0x00000000, 0x4019999a, 0x00000001, 0x41a00000, 0x3fc00000, 0x00000000,
    0x00000000, 0x41740000, 0xc1140000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000,
    0x430c0000, 0x3f800000, 0x3f800000, 0x3f800000, 0x00000003, 0x00000000, 0xbf800000, 0x3f800000,
    0x411374c7, 0x3db8572a, 0x4146a7f0, 0x3d9c28f6, 0x00000000, 0x00000000, 0x00000000, 0x00000000,
    0x3dcccccd, 0x00000000, 0x00000000, 0x00000000, 0x3dcccccd, 0x00000000, 0x00000000, 0x00000000,
    0x00000000, 0x41a00000, 0x00000000, 0x00000000, 0x00000000, 0x41a00000, 0x00000000, 0x00000000,
    0x00000000, 0x41a00000, 0x00000000, 0x00000000, 0x00000000, 0x3ee89375, 0x00000000, 0x00000000,
    0x3f800000, 0x00000000, 0x3f800000, 0x3f209375, 0x3f7b53f8, 0x00000000, 0x00000000, 0x00000000,
    0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x00000005, 0x00000000, 0x00000000,
    0x00000001, 0x41a00000, 0x3f99999a, 0x00000000, 0x00000000, 0x41100000, 0xc0c80000, 0x41100000,
    0x00000000, 0x00000000, 0x00000000, 0x00000000, 0x430c0000, 0x3f800000, 0x3ef20c4a, 0x3e4ccccd,
];

// --- AttachedEmitterTypeData_InitPart2 (0x2f9838). --------------------------------------------

/// `void AttachedEmitterTypeData_InitPart2(void)` (0x2f9838): fill emitter types 10..19 in the
/// type-data array pointed to by `gp + 0xac0`. Returns the sign-extended array base pointer, the
/// value the old body leaves in `v0`.
pub fn attached_emitter_type_data_init_part2(c: &mut Cpu) -> u32 {
    let gp = c.g[GP][0] as u32;
    let base = c.lw(gp.wrapping_add(GP_TYPE_DATA_ARRAY)) as u32;
    for (i, &word) in EMITTER_TYPE_DATA_10_TO_19.iter().enumerate() {
        c.sw(
            base.wrapping_add(EMITTER_TYPE_10_OFFSET + 4 * i as u32),
            word as u64,
        );
    }
    base
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_attached_emitter_type_data_init_part2(c: &mut Cpu) {
    adapt(c, e_attached_emitter_type_data_init_part2)
}

fn e_attached_emitter_type_data_init_part2(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(attached_emitter_type_data_init_part2(c)))
}

/// The replacements of this unit: (address, adapter, name).
/// AttachedEmitterTypeData_InitPart2 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_attached_emitter_type_data_init_part2(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002f9838;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_attached_emitter_type_data_init_part2)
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
        let base = attached_emitter_type_data_init_part2(c);
        c.g[V0][0] = sx(base);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x002f_9838,
    a_attached_emitter_type_data_init_part2,
    "AttachedEmitterTypeData_InitPart2",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row
    /// `worldlightman_6`).
    const GATE: u32 = DATA + 0x3f80;
    const MAGIC: u32 = 0x5e27_0030;
    /// Private fixture range `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F + 0x3_ff00;

    const ENTRY_INIT_PART2: u32 = 0x002f_9838;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write32(GATE, MAGIC);
        r
    }

    fn new_init_part2(c: &mut Cpu) {
        a_attached_emitter_type_data_init_part2(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    // --- AttachedEmitterTypeData_InitPart2 (0x2f9838). -----------------------------------------
    // Leaf, no branches, no calls. The fixture loads the ELF image for the old body's
    // gp-relative .lit4 loads, points gp+0xac0 at an aligned array base inside the private range,
    // and fills the 680-word table plus a four-word guard tail with random data so every store
    // (types 10..19, covering 0xaa0..0x1540) and the live v0 (the array base) are observed.

    fn init_part2_fixture(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, ENTRY_INIT_PART2);
        elf_image(c);
        // Populate GP-relative operands from the existing record fields.
        crate::difftest::put_words(
            c,
            0x0049_fb00,
            &[
                7, 3, 36, 39, 46, 35, 54, 66, 67, 110, 101, 102, 103, 104, 114, 115, 116, 122, 128,
                134, 140, 141, 142, 144, 135, 182, 178, 171, 172, 180, 229, 250, 237, 238, 239,
                240, 244, 252, 271, 276, 278, 279, 305, 314, 318, 306, 307, 320, 334, 35, 339, 412,
                413, 414, 415, 441, 447, 448, 66, 475, 480, 482, 483, 509, 542, 569, 548, 549, 550,
                551, 565, 578, 579, 582, 583, 588, 590, 595, 678, 135,
            ]
            .map(|i| EMITTER_TYPE_DATA_10_TO_19[i]),
        );
        c.g[GP][0] = GAME_GP as u64;
        let base = F + 0x1000 + 0x40 * (seed % 8);
        fill(c, &mut r, base, 0x1540 / 4 + 4);
        c.bus.write32(GAME_GP + GP_TYPE_DATA_ARRAY, base);
        c.g[A0][0] = r.next_u32() as u64;
        c.g[A1][0] = r.next_u32() as u64;
        c.g[A2][0] = (r.next_u32() as u64) << 32;
        c.g[A3][0] = r.next_u32() as u64;
    }

    #[test]
    fn attached_emitter_type_data_init_part2_boundary() {
        fakes::boundary_mapped(
            new_init_part2,
            32,
            &|c, seed| init_part2_fixture(c, seed),
            fakes::kernel_map,
            &[],
        );
    }
}
