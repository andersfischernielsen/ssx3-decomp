//! `src/camera/trigger/cameratriggerfactory.cpp`, native (cluster n32, list
//! `list-n32-camera-cameratriggerfactory-17`): the four `DebugPrintf` stubs, the empty camera
//! action method, the direction-NE / post-race eye-drop getters and the post-race tuning getter.
//!
//! All eight installed bodies are straight-line leaves: no calls, no locals, no guest memory
//! reads beyond `GetTuning`'s output word. The `DebugPrintf` stubs only spilled their variadic
//! argument registers into a frame below `sp`, which is gone on return; they answer their first
//! argument as the whole 64-bit register (`move v0, a0`). The eye drops answer 0.0f and the
//! tuning getter clears the word at `out + 0x10`.
//!
//! Not reproduced on purpose: cycle charges, stack frames/variadic save areas, and register
//! leftovers (other than the whole-register `v0` copy of the debug stubs). Kernel services: none.
//!
//! Held (not installed; Rule 4, legacy callee-written scratch read back):
//! - `DebugMenu_InitWorldList` (0x17a638): the 22-entry `sCamName names[22]` array at
//!   frame+0x00..frame+0xaf is filled by the caller and lent to legacy
//!   `DebugMenu_CheckWorldFiles` (0x0017a978), which reads each name pointer and rewrites the
//!   `ok` words (frame+0x04, +0x0c, ... +0xa8) read back by the selection loop. Frontier:
//!   frame+0x00..frame+0xaf.
//! - `DebugMenu_CheckWorldFiles` (0x17a978): legacy string/big-file constructors write the
//!   `sStr base` (frame+0x00..frame+0x0f), `sStr s` (frame+0x10..frame+0x1f) and `sBigFile bf`
//!   (frame+0x20..frame+0x2f) scratch objects; their `.s` words are read back and the objects
//!   are passed on to the destructors and `func_003A6948`. Frontier: frame+0x00..frame+0x2f.
//! - `DebugMenu_ParseWorldListFile` (0x17a378): legacy `func_00318350` writes the `sStr` at
//!   frame+0x00..frame+0x0f whose `.s` is read back and passed to `DebugMenu_AddWorldIfMissing`,
//!   `strcpy` and the destructor; legacy `FILE_loadsizez` writes the `size` out-word at
//!   frame+0x10..frame+0x13, read back as the scan bound. Frontier: frame+0x00..frame+0x13.

use crate::abi::{arg, ret, set_fret};
use crate::chase_post::{store_tuning, ChaseTuning};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// The word `GetTuning` clears in the tuning block (the fixtures read it).
#[cfg(test)]
const TUNING_CLEARED: u32 = 0x10;

// --- DebugPrintf stubs (straight-line leaves). -------------------------------------------------

/// `DebugPrintf_Stub_4808(fmt, ...)` (0x174808): saves its variadic registers below `sp` (gone
/// on return) and answers its first argument as the whole 64-bit register.
pub fn debug_printf_stub_4808(fmt: u64) -> u64 {
    fmt
}

/// `DebugPrintf_Stub_7610(fmt, ...)` (0x177610).
pub fn debug_printf_stub_7610(fmt: u64) -> u64 {
    fmt
}

/// `DebugPrintf_Stub_8f18(fmt, ...)` (0x178f18).
pub fn debug_printf_stub_8f18(fmt: u64) -> u64 {
    fmt
}

/// `DebugPrintf_Stub_9758(fmt, ...)` (0x179758).
pub fn debug_printf_stub_9758(fmt: u64) -> u64 {
    fmt
}

// --- Camera action and algorithm leaves. -------------------------------------------------------

/// `CameraAction_v01_Empty` (0x1765f8): empty virtual method.
pub fn camera_action_v01_empty_001765f8() {}

/// `float DirectionNeChaseCameraAlgorithm_GetEyeDrop(this)` (0x177548): 0.0f.
pub fn direction_ne_chase_camera_algorithm_get_eye_drop_00177548() -> FpuF32 {
    FpuF32::ZERO
}

/// `float Post_Race_1ChaseCameraAlgorithm_GetEyeDrop(this)` (0x178b98): 0.0f.
pub fn post_race_1_chase_camera_algorithm_get_eye_drop_00178b98() -> FpuF32 {
    FpuF32::ZERO
}

/// `void Post_Race_1ChaseCameraAlgorithm_GetTuning(this, out)` (0x178ba8): clears the word at
/// `out + 0x10`.
pub fn post_race_1_chase_camera_algorithm_get_tuning_00178ba8(c: &mut Cpu, out: u32) {
    store_tuning(
        c,
        out,
        post_race_1_chase_camera_algorithm_get_tuning_value(),
    );
}

/// The owned core of the getter above (`ChaseCameraAlgorithm_PostUpdate` calls it directly):
/// no tuning.
pub fn post_race_1_chase_camera_algorithm_get_tuning_value() -> ChaseTuning {
    None
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_debug_printf_stub_4808(c: &mut Cpu) {
    c.g[V0][0] = debug_printf_stub_4808(c.g[A0][0]);
    ret(c);
}

fn a_camera_action_v01_empty_001765f8(c: &mut Cpu) {
    camera_action_v01_empty_001765f8();
    ret(c);
}

fn a_direction_ne_chase_camera_algorithm_get_eye_drop_00177548(c: &mut Cpu) {
    set_fret(
        c,
        direction_ne_chase_camera_algorithm_get_eye_drop_00177548(),
    );
    ret(c);
}

fn a_debug_printf_stub_7610(c: &mut Cpu) {
    c.g[V0][0] = debug_printf_stub_7610(c.g[A0][0]);
    ret(c);
}

fn a_post_race_1_chase_camera_algorithm_get_eye_drop_00178b98(c: &mut Cpu) {
    set_fret(
        c,
        post_race_1_chase_camera_algorithm_get_eye_drop_00178b98(),
    );
    ret(c);
}

fn a_post_race_1_chase_camera_algorithm_get_tuning_00178ba8(c: &mut Cpu) {
    post_race_1_chase_camera_algorithm_get_tuning_00178ba8(c, arg(c, 1));
    ret(c);
}

fn a_debug_printf_stub_8f18(c: &mut Cpu) {
    c.g[V0][0] = debug_printf_stub_8f18(c.g[A0][0]);
    ret(c);
}

fn a_debug_printf_stub_9758(c: &mut Cpu) {
    c.g[V0][0] = debug_printf_stub_9758(c.g[A0][0]);
    ret(c);
}

/// The replacements of this unit: (address, adapter, name). The three world-list functions
/// listed in the header are held (not installed).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0017_4808,
        a_debug_printf_stub_4808,
        "DebugPrintf_Stub_4808",
    ),
    (
        0x0017_65f8,
        a_camera_action_v01_empty_001765f8,
        "CameraAction_v01_Empty",
    ),
    (
        0x0017_7548,
        a_direction_ne_chase_camera_algorithm_get_eye_drop_00177548,
        "DirectionNeChaseCameraAlgorithm_GetEyeDrop",
    ),
    (
        0x0017_7610,
        a_debug_printf_stub_7610,
        "DebugPrintf_Stub_7610",
    ),
    (
        0x0017_8b98,
        a_post_race_1_chase_camera_algorithm_get_eye_drop_00178b98,
        "Post_Race_1ChaseCameraAlgorithm_GetEyeDrop",
    ),
    (
        0x0017_8ba8,
        a_post_race_1_chase_camera_algorithm_get_tuning_00178ba8,
        "Post_Race_1ChaseCameraAlgorithm_GetTuning",
    ),
    (
        0x0017_8f18,
        a_debug_printf_stub_8f18,
        "DebugPrintf_Stub_8f18",
    ),
    (
        0x0017_9758,
        a_debug_printf_stub_9758,
        "DebugPrintf_Stub_9758",
    ),
];

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{Rng, DATA};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 120;
    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row
    /// `cameratriggerfactory_17`).
    const GATE: u32 = DATA + 0x4850;
    const MAGIC: u32 = 0x5e32_0016;
    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    /// Both sides store `v0` and `f0` here after the call.
    const RES: u32 = FIX;
    const RES_F: u32 = FIX + 8;
    const OUT: u32 = FIX + 0x100;

    macro_rules! wrap {
        ($old:ident, $typed:ident, $old_fn:expr, $typed_fn:expr) => {
            fn $old(c: &mut Cpu) {
                ($old_fn)(c);
                let v = c.g[V0][0];
                let f = c.f[0];
                c.bus.write64(RES, v);
                c.bus.write32(RES_F, f);
            }
            fn $typed(c: &mut Cpu) {
                ($typed_fn)(c);
                let v = c.g[V0][0];
                let f = c.f[0];
                c.bus.write64(RES, v);
                c.bus.write32(RES_F, f);
            }
        };
    }

    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                c.bus.write64(RES, 0);
                c.bus.write32(RES_F, 0);
                c.bus.write32(GATE, MAGIC);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Edge-case 64-bit register values (zero, low-word, sign-extended, high-word and random).
    fn leaf_val(r: &mut Rng, seed: u32) -> u64 {
        match seed % 5 {
            0 => 0,
            1 => r.next_u32() as u64,
            2 => sx(r.next_u32()) as u64,
            3 => (r.next_u32() as u64) << 32,
            _ => (r.next_u32() as u64) << 32 | r.next_u32() as u64,
        }
    }

    /// Straight-line stub, no branches: random variadic registers (`a0`..`a3`, `t0`..`t3`) and
    /// save-area floats; `v0` gets the whole 64-bit `a0`.
    fn printf_stub_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        for reg in [A0, A1, A2, A3, T0, T1, T2, T3] {
            c.g[reg][0] = leaf_val(r, seed);
        }
        for f in [12, 14, 16, 18] {
            c.f[f] = r.edge_f32();
        }
    }

    wrap!(
        old_4808,
        new_4808,
        ssx3_ee::s02::f_00174808__generated,
        a_debug_printf_stub_4808
    );

    /// `DebugPrintf_Stub_4808` against the generated body: straight-line leaf, no branches.
    #[test]
    fn debug_printf_stub_4808_boundary() {
        run(old_4808, new_4808, 0x0017_4808, &printf_stub_fix);
    }

    wrap!(
        old_empty,
        new_empty,
        ssx3_ee::s02::f_001765f8__generated,
        a_camera_action_v01_empty_001765f8
    );

    /// `CameraAction_v01_Empty` against the generated body: no branches, leaves every register
    /// and all RAM untouched.
    #[test]
    fn camera_action_v01_empty_001765f8_boundary() {
        run(old_empty, new_empty, 0x0017_65f8, &|_, _, _| {});
    }

    wrap!(
        old_dir_drop,
        new_dir_drop,
        ssx3_ee::s02::f_00177548__generated,
        a_direction_ne_chase_camera_algorithm_get_eye_drop_00177548
    );

    /// `DirectionNeChaseCameraAlgorithm_GetEyeDrop` against the generated body: no branches,
    /// writes `f0 = 0.0f`.
    #[test]
    fn direction_ne_chase_camera_algorithm_get_eye_drop_00177548_boundary() {
        run(old_dir_drop, new_dir_drop, 0x0017_7548, &|_, _, _| {});
    }

    wrap!(
        old_7610,
        new_7610,
        ssx3_ee::s02::f_00177610__generated,
        a_debug_printf_stub_7610
    );

    /// `DebugPrintf_Stub_7610` against the generated body: straight-line leaf, no branches.
    #[test]
    fn debug_printf_stub_7610_boundary() {
        run(old_7610, new_7610, 0x0017_7610, &printf_stub_fix);
    }

    wrap!(
        old_post_drop,
        new_post_drop,
        ssx3_ee::s02::f_00178b98__generated,
        a_post_race_1_chase_camera_algorithm_get_eye_drop_00178b98
    );

    /// `Post_Race_1ChaseCameraAlgorithm_GetEyeDrop` against the generated body: no branches,
    /// writes `f0 = 0.0f`.
    #[test]
    fn post_race_1_chase_camera_algorithm_get_eye_drop_00178b98_boundary() {
        run(old_post_drop, new_post_drop, 0x0017_8b98, &|_, _, _| {});
    }

    wrap!(
        old_post_tuning,
        new_post_tuning,
        ssx3_ee::s02::f_00178ba8__generated,
        a_post_race_1_chase_camera_algorithm_get_tuning_00178ba8
    );

    /// `Post_Race_1ChaseCameraAlgorithm_GetTuning` against the generated body: no branches;
    /// clears `out + 0x10` (already zero on some seeds) and leaves the rest of the block.
    #[test]
    fn post_race_1_chase_camera_algorithm_get_tuning_00178ba8_boundary() {
        run(
            old_post_tuning,
            new_post_tuning,
            0x0017_8ba8,
            &|c, r, seed| {
                for i in 0..0x40 / 4 {
                    c.bus.write32(OUT + 4 * i, r.next_u32());
                }
                if seed % 5 == 0 {
                    c.bus.write32(OUT + TUNING_CLEARED, 0);
                } else {
                    c.bus.write32(OUT + TUNING_CLEARED, r.next_u32() | 1);
                }
                c.g[A1][0] = sx(OUT);
            },
        );
    }

    wrap!(
        old_8f18,
        new_8f18,
        ssx3_ee::s02::f_00178f18__generated,
        a_debug_printf_stub_8f18
    );

    /// `DebugPrintf_Stub_8f18` against the generated body: straight-line leaf, no branches.
    #[test]
    fn debug_printf_stub_8f18_boundary() {
        run(old_8f18, new_8f18, 0x0017_8f18, &printf_stub_fix);
    }

    wrap!(
        old_9758,
        new_9758,
        ssx3_ee::s02::f_00179758__generated,
        a_debug_printf_stub_9758
    );

    /// `DebugPrintf_Stub_9758` against the generated body: straight-line leaf, no branches.
    #[test]
    fn debug_printf_stub_9758_boundary() {
        run(old_9758, new_9758, 0x0017_9758, &printf_stub_fix);
    }
}
