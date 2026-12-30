//! `src/camera/trigger/cameratriggerfactory.cpp`, native (cluster n32, list
//! `list-n32-camera-cameratriggerfactory-14`): `Post_Race_1ChaseCameraAlgorithm_StaticInit`
//! (0x178f58) and `Post_Race_1ChaseCameraAlgorithm_GlobalCtor` (0x179738).
//!
//! The static initialiser writes the post-race chase camera's 56 `sColor` globals (four float
//! words each, from `0x4c5c10` to `0x4c5f8c`), only when `priority == 0xffff` and `initialize`
//! is non-zero (both compared as full 64-bit registers, as the old body does). The values are
//! copied as raw 32-bit words: the `sColor` words that come from the `.lit4` constant pool are
//! read from guest memory at their `gp - off` addresses when stored (like the sibling camera
//! units), and the `1.0`/`0.5` and zero words are the bit patterns the old body writes. No FPU
//! arithmetic happens, so no float helper is involved.
//!
//! The global constructor calls the static initialiser with `(1, 0xffff)`. The call stays a
//! `gcall` by address (`0x0017_8f58`), through the generated wrapper and its override slot, so
//! the call log matches the old body's.
//!
//! Not reproduced on purpose: cycle charges, the 0x90-byte stack frame and its GPR save/restore
//! slots, and the scratch values the old bodies leave in registers and FPU registers. Kernel
//! services: none.

use crate::call::Unwound;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

// --- Guest data. -------------------------------------------------------------------------------

/// `gp` as the game runs (the `.lit4` constants are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;

// The post-race chase camera colour globals (`sColor`: four 32-bit float words, 0x10 bytes).
const SUN_COLOUR: u32 = 0x004c_5c10;
const SUN_LENS0_COLOUR: u32 = 0x004c_5c20;
const SUN_LENS1_COLOUR: u32 = 0x004c_5c30;
const SUN_LENS2_COLOUR: u32 = 0x004c_5c40;
const SUN_LENS3_COLOUR: u32 = 0x004c_5c50;
const SUN_LENS4_COLOUR: u32 = 0x004c_5c60;
const D_004C5C70: u32 = 0x004c5c70;
const D_004C5C80: u32 = 0x004c5c80;
const D_004C5C90: u32 = 0x004c5c90;
const D_004C5CA0: u32 = 0x004c5ca0;
const D_004C5CB0: u32 = 0x004c5cb0;
const D_004C5CC0: u32 = 0x004c5cc0;
const D_004C5CD0: u32 = 0x004c5cd0;
const D_004C5CE0: u32 = 0x004c5ce0;
const D_004C5CF0: u32 = 0x004c5cf0;
const D_004C5D00: u32 = 0x004c5d00;
const D_004C5D10: u32 = 0x004c5d10;
const D_004C5D20: u32 = 0x004c5d20;
const D_004C5D30: u32 = 0x004c5d30;
const D_004C5D40: u32 = 0x004c5d40;
const D_004C5D50: u32 = 0x004c5d50;
const D_004C5D60: u32 = 0x004c5d60;
const D_004C5D70: u32 = 0x004c5d70;
const D_004C5D80: u32 = 0x004c5d80;
const D_004C5D90: u32 = 0x004c5d90;
const D_004C5DA0: u32 = 0x004c5da0;
const D_004C5DB0: u32 = 0x004c5db0;
const D_004C5DC0: u32 = 0x004c5dc0;
const D_004C5DD0: u32 = 0x004c5dd0;
const D_004C5DE0: u32 = 0x004c5de0;
const D_004C5DF0: u32 = 0x004c5df0;
const D_004C5E00: u32 = 0x004c5e00;
const D_004C5E10: u32 = 0x004c5e10;
const D_004C5E20: u32 = 0x004c5e20;
const D_004C5E30: u32 = 0x004c5e30;
const D_004C5E40: u32 = 0x004c5e40;
const D_004C5E50: u32 = 0x004c5e50;
const D_004C5E60: u32 = 0x004c5e60;
const D_004C5E70: u32 = 0x004c5e70;
const D_004C5E80: u32 = 0x004c5e80;
const D_004C5E90: u32 = 0x004c5e90;
const D_004C5EA0: u32 = 0x004c5ea0;
const D_004C5EB0: u32 = 0x004c5eb0;
const D_004C5EC0: u32 = 0x004c5ec0;
const D_004C5ED0: u32 = 0x004c5ed0;
const D_004C5EE0: u32 = 0x004c5ee0;
const D_004C5EF0: u32 = 0x004c5ef0;
const D_004C5F00: u32 = 0x004c5f00;
const D_004C5F10: u32 = 0x004c5f10;
const D_004C5F20: u32 = 0x004c5f20;
const D_004C5F30: u32 = 0x004c5f30;
const D_004C5F40: u32 = 0x004c5f40;
const D_004C5F50: u32 = 0x004c5f50;
const D_004C5F60: u32 = 0x004c5f60;
const D_004C5F70: u32 = 0x004c5f70;
const D_004C5F80: u32 = 0x004c5f80;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// One stored word: an immediate bit pattern or a word from the `.lit4` pool (`gp - back`).
#[derive(Clone, Copy)]
enum Value {
    Bits(u32),
    Pool(u32),
}

use Value::{Bits, Pool};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
const BITS_ONE: Value = Bits(0x3f80_0000);
const BITS_HALF: Value = Bits(0x3f00_0000);
const BITS_ZERO: Value = Bits(0);

fn run_colors(c: &mut Cpu, table: &[(u32, [Value; 4])]) {
    for &(addr, lanes) in table {
        for (i, &value) in lanes.iter().enumerate() {
            let bits = match value {
                Bits(bits) => bits,
                Pool(back) => rd32(c, GP_BASE.wrapping_sub(back)),
            };
            wr32(c, addr + 4 * i as u32, bits);
        }
    }
}

// --- Post_Race_1ChaseCameraAlgorithm_StaticInit (0x178f58). -----------------------------------

/// `void Post_Race_1ChaseCameraAlgorithm_StaticInit(int initialize, int priority)` (0x178f58):
/// when `priority == 0xffff` and `initialize != 0` (full 64-bit comparisons), fill the 56
/// `sColor` globals; otherwise do nothing.
pub fn post_race_1chase_camera_algorithm_static_init(c: &mut Cpu, initialize: u64, priority: u64) {
    if priority != 0xffff || initialize == 0 {
        return;
    }
    run_colors(c, COLORS);
}

/// The 56 `sColor` entries in the C++ declaration order.
const COLORS: &[(u32, [Value; 4])] = &[
    (SUN_COLOUR, [BITS_ONE, BITS_ONE, BITS_ONE, BITS_HALF]),
    (
        SUN_LENS0_COLOUR,
        [Pool(0x5d48), BITS_ONE, BITS_ONE, BITS_ZERO],
    ),
    (
        SUN_LENS1_COLOUR,
        [Pool(0x5d44), BITS_ONE, BITS_ONE, BITS_ZERO],
    ),
    (
        SUN_LENS2_COLOUR,
        [Pool(0x5d40), Pool(0x5d20), Pool(0x5d1c), Pool(0x5d3c)],
    ),
    (
        SUN_LENS3_COLOUR,
        [Pool(0x5d38), Pool(0x5d18), Pool(0x5d14), BITS_ZERO],
    ),
    (
        SUN_LENS4_COLOUR,
        [Pool(0x5d34), BITS_ONE, BITS_ONE, BITS_ZERO],
    ),
    (
        D_004C5C70,
        [Pool(0x5d30), Pool(0x5d10), Pool(0x5d0c), Pool(0x5d2c)],
    ),
    (D_004C5C80, [Pool(0x5d28), Pool(0x5d08), BITS_ONE, BITS_ONE]),
    (
        D_004C5C90,
        [Pool(0x5d24), Pool(0x5d04), Pool(0x5cf4), BITS_ZERO],
    ),
    (
        D_004C5CA0,
        [Pool(0x5d00), Pool(0x5cf0), Pool(0x5cec), Pool(0x5cfc)],
    ),
    (D_004C5CB0, [BITS_ONE, BITS_ONE, BITS_ONE, BITS_ONE]),
    (D_004C5CC0, [BITS_ONE, BITS_ZERO, BITS_ZERO, BITS_ZERO]),
    (
        D_004C5CD0,
        [BITS_ONE, Pool(0x5cf8), Pool(0x5ce8), Pool(0x5cf8)],
    ),
    (D_004C5CE0, [BITS_ONE, BITS_ONE, BITS_ONE, BITS_ONE]),
    (D_004C5CF0, [BITS_ONE, BITS_ONE, BITS_ONE, BITS_ONE]),
    (D_004C5D00, [BITS_ONE, BITS_ZERO, BITS_ZERO, BITS_ZERO]),
    (D_004C5D10, [BITS_ONE, BITS_ZERO, BITS_ZERO, BITS_ZERO]),
    (D_004C5D20, [BITS_ONE, BITS_ONE, BITS_ONE, BITS_ONE]),
    (D_004C5D30, [BITS_ONE, BITS_HALF, BITS_ONE, BITS_HALF]),
    (D_004C5D40, [BITS_ONE, BITS_HALF, BITS_ONE, BITS_HALF]),
    (D_004C5D50, [BITS_ONE, BITS_HALF, BITS_ONE, BITS_HALF]),
    (
        D_004C5D60,
        [BITS_ONE, Pool(0x5cd4), Pool(0x5cdc), Pool(0x5ce4)],
    ),
    (D_004C5D70, [BITS_ONE, BITS_ONE, Pool(0x5cd8), BITS_ZERO]),
    (
        D_004C5D80,
        [Pool(0x5ce0), Pool(0x5cd0), Pool(0x5ccc), BITS_ZERO],
    ),
    (D_004C5D90, [BITS_ONE, BITS_ONE, BITS_ONE, BITS_ONE]),
    (D_004C5DA0, [BITS_ONE, BITS_ONE, Pool(0x5cb0), BITS_ZERO]),
    (
        D_004C5DB0,
        [BITS_ONE, Pool(0x5cac), Pool(0x5ca8), BITS_ZERO],
    ),
    (
        D_004C5DC0,
        [BITS_ONE, Pool(0x5ca4), Pool(0x5cb4), Pool(0x5cc8)],
    ),
    (D_004C5DD0, [BITS_ONE, Pool(0x5c9c), Pool(0x5ca0), BITS_ONE]),
    (D_004C5DE0, [BITS_ONE, Pool(0x5cc0), BITS_ONE, Pool(0x5cc4)]),
    (D_004C5DF0, [BITS_ONE, BITS_ONE, BITS_ONE, BITS_ONE]),
    (D_004C5E00, [BITS_ONE, BITS_ONE, BITS_ONE, BITS_ONE]),
    (
        D_004C5E10,
        [BITS_ONE, Pool(0x5cbc), Pool(0x5cb8), BITS_ZERO],
    ),
    (D_004C5E20, [BITS_ONE, BITS_ONE, BITS_ONE, BITS_ONE]),
    (D_004C5E30, [BITS_ONE, Pool(0x5c88), BITS_ONE, BITS_ZERO]),
    (D_004C5E40, [BITS_ONE, BITS_ONE, BITS_ONE, BITS_ONE]),
    (D_004C5E50, [BITS_ONE, BITS_ONE, BITS_ZERO, BITS_ZERO]),
    (D_004C5E60, [Pool(0x5c98), BITS_ZERO, BITS_ZERO, BITS_ZERO]),
    (
        D_004C5E70,
        [BITS_ONE, Pool(0x5c84), Pool(0x5c80), Pool(0x5c94)],
    ),
    (D_004C5E80, [BITS_ONE, Pool(0x5c7c), BITS_ONE, Pool(0x5c90)]),
    (D_004C5E90, [BITS_ONE, BITS_ONE, Pool(0x5c78), BITS_ZERO]),
    (D_004C5EA0, [BITS_ONE, Pool(0x5c74), BITS_ONE, Pool(0x5c8c)]),
    (D_004C5EB0, [BITS_ONE, BITS_ONE, BITS_ONE, BITS_ONE]),
    (D_004C5EC0, [BITS_ONE, Pool(0x5c9c), BITS_ONE, Pool(0x5c9c)]),
    (D_004C5ED0, [BITS_ONE, BITS_ONE, BITS_ZERO, BITS_ZERO]),
    (D_004C5EE0, [BITS_ONE, BITS_ONE, BITS_ZERO, BITS_ZERO]),
    (D_004C5EF0, [BITS_ONE, BITS_ONE, BITS_ZERO, BITS_ZERO]),
    (D_004C5F00, [BITS_ONE, Pool(0x5c68), BITS_ONE, Pool(0x5c70)]),
    (D_004C5F10, [BITS_ONE, BITS_ONE, Pool(0x5c64), Pool(0x5c6c)]),
    (D_004C5F20, [BITS_ONE, BITS_ONE, Pool(0x5c60), BITS_ZERO]),
    (
        D_004C5F30,
        [BITS_ONE, Pool(0x5c5c), Pool(0x5c58), BITS_ZERO],
    ),
    (
        D_004C5F40,
        [BITS_ONE, Pool(0x5c4c), Pool(0x5c48), BITS_ZERO],
    ),
    (
        D_004C5F50,
        [BITS_ONE, Pool(0x5c44), Pool(0x5c40), Pool(0x5c54)],
    ),
    (
        D_004C5F60,
        [BITS_ONE, Pool(0x5c3c), Pool(0x5c38), Pool(0x5c50)],
    ),
    (D_004C5F70, [BITS_ONE, BITS_ZERO, BITS_ONE, BITS_ZERO]),
    (D_004C5F80, [BITS_ONE, BITS_ONE, BITS_ZERO, BITS_ZERO]),
];

// --- Post_Race_1ChaseCameraAlgorithm_GlobalCtor (0x179738). ----------------------------------

/// `void Post_Race_1ChaseCameraAlgorithm_GlobalCtor(void)` (0x179738): call the static
/// initialiser with `initialize = 1`, `priority = 0xffff`.
pub fn post_race_1_chase_camera_global_ctor(c: &mut Cpu) -> R<()> {
    call_post_race_1chase_camera_algorithm_static_init(c, 1, 0xffff)?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_post_race_1chase_camera_algorithm_static_init(c: &mut Cpu) {
    adapt(c, e_post_race_1chase_camera_algorithm_static_init)
}

fn e_post_race_1chase_camera_algorithm_static_init(c: &mut Cpu, a: &Args) -> Done {
    post_race_1chase_camera_algorithm_static_init(c, a.d(0), a.d(1));
    Ok(Out::VOID)
}

fn a_post_race_1_chase_camera_global_ctor(c: &mut Cpu) {
    adapt(c, e_post_race_1_chase_camera_global_ctor)
}

fn e_post_race_1_chase_camera_global_ctor(c: &mut Cpu, _: &Args) -> Done {
    post_race_1_chase_camera_global_ctor(c)?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// Post_Race_1ChaseCameraAlgorithm_StaticInit called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_post_race_1chase_camera_algorithm_static_init(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00178f58;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_post_race_1chase_camera_algorithm_static_init)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        post_race_1chase_camera_algorithm_static_init(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
        );
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0017_8f58,
        a_post_race_1chase_camera_algorithm_static_init,
        "Post_Race_1ChaseCameraAlgorithm_StaticInit",
    ),
    (
        0x0017_9738,
        a_post_race_1_chase_camera_global_ctor,
        "Post_Race_1ChaseCameraAlgorithm_GlobalCtor",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, elf_image, fill};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 64;
    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row
    /// `cameratriggerfactory_14`).
    const GATE: u32 = DATA + 0x4820;
    const MAGIC: u32 = 0x5e32_0013;

    const ENTRY_STATIC_INIT: u32 = 0x0017_8f58;
    const ENTRY_GLOBAL_CTOR: u32 = 0x0017_9738;
    /// The number of 32-bit words in the 56-entry colour table.
    const COLOR_WORDS: u32 = 56 * 4;

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// The fake static initialiser: answers zero when the gate is open; otherwise runs the
    /// generated body.
    fn fake_static_init(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        answer(c, 0);
    }

    fn arm(c: &mut Cpu) {
        hook(0x0017_8f58, fake_static_init);
        c.bus.write32(GATE, MAGIC);
    }

    /// `Post_Race_1ChaseCameraAlgorithm_StaticInit` against the generated body. Branches
    /// reached: priority != 0xffff (including a high word with the low word 0xffff), priority
    /// == 0xffff with initialize == 0, priority == 0xffff with initialize non-zero (normal 1,
    /// low word zero with non-zero high word, and random non-zero 64-bit). The destination
    /// table and the `.lit4` pool come from the ELF image; the destination is scrambled first
    /// so every one of the 224 stores is checked, including the zero words. The fixture
    /// makes no calls (`kernel_map`, no skips).
    #[test]
    fn post_race_1chase_camera_algorithm_static_init_boundary() {
        fakes::boundary_mapped(
            a_post_race_1chase_camera_algorithm_static_init,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY_STATIC_INIT as u64, 0);
                c.pc = ENTRY_STATIC_INIT;
                elf_image(c);
                fill(c, &mut r, SUN_COLOUR, COLOR_WORDS);
                let (initialize, priority): (u64, u64) = match seed % 6 {
                    0 => (1, 0x0000_0001_0000_ffff),
                    1 => (1, 0x0000_0000_0000_fffe),
                    2 => (0, 0x0000_0000_0000_ffff),
                    3 => (0x0000_0001_0000_0000, 0xffff),
                    4 => (1, 0xffff),
                    _ => {
                        let hi = r.next_u32() as u64;
                        let lo = r.next_u32() as u64;
                        (hi << 32 | lo | 1, 0xffff)
                    }
                };
                c.g[A0][0] = initialize;
                c.g[A1][0] = priority;
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// `Post_Race_1ChaseCameraAlgorithm_GlobalCtor` against the generated body: the static
    /// initialiser is faked behind the gate, so the test checks the single call to `0x178f58`
    /// with `(1, 0xffff)` (the trace records `a0`/`a1` at the wrapper entry) and that the
    /// caller's incoming arguments are replaced. The fixture varies the incoming registers
    /// and stack frame.
    #[test]
    fn post_race_1_chase_camera_global_ctor_boundary() {
        fakes::boundary_mapped(
            a_post_race_1_chase_camera_global_ctor,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY_GLOBAL_CTOR as u64, 0);
                c.pc = ENTRY_GLOBAL_CTOR;
                arm(c);
                c.g[A0][0] = r.next_u32() as u64;
                c.g[A1][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }
}
