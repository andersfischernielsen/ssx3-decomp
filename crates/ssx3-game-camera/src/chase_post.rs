//! `ChaseCameraAlgorithm_PostUpdate` (0x166228, `cLookAtChaseAlgorithm::doRaceCamFinalPhase`),
//! native (cluster n45, list C), and the chase algorithms' tuning record.
//!
//! The old body lent a 0x14-byte stack record to the algorithm's `GetTuning` (vtable slot 7, at
//! `vtable + 0x38`): four floats and a flag at `+0x10`, read back after `ComputeAngles`. Eight
//! of the sixteen concrete algorithms only clear the flag, and the old body still loaded the
//! record's first word into `f12` (the delay slot at 0x166264). Here the tuning is a Rust value,
//! [`ChaseTuning`], from the owned core of each class's getter (the getter's adapter stores the
//! same bytes with [`store_tuning`] for any guest caller left). The virtual call becomes a
//! direct call of the core for the getter the algorithm's vtable names; the getters of the
//! sixteen chase vtables in the image (`0x45b968` .. `0x45ccc8`, all with this function in slot
//! 8) are the only ones known. The abstract `ChaseCameraAlgorithm` vtable (0x45bbc0, whose
//! `CameraAlgorithm_GetTuning` 0x167e58 writes nothing, so the old body read an uninitialised
//! flag) exists only inside the constructors and destructors, and any other target is not data
//! this port knows: both halt with a message.
//!
//! The algorithm stays in guest RAM (register-level code still reads it); its vtable is read
//! through named offsets. The four steps (`ComputeAngles`, `SmoothPitch`,
//! `CheckDistanceReset_Wrapper`, `BuildOutputView`) are still called by address so the call logs
//! match; `SmoothPitch` gets the tuning in `f12`..`f15` as before.
//!
//! Not reproduced on purpose: the stack frame and the tuning record in it, the stale record
//! word in `f12` when the flag is clear (`CheckDistanceReset` never reads `f12` and
//! `BuildOutputView` writes it first), the stale `a1` the old body left for `SmoothPitch` and
//! the last two steps (none of them reads it), the vtable / method left in `v0` / `v1` by the
//! virtual call (the steps after it overwrite both), cycle charges. Kernel services: none.

use crate::abi::arg;
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::RA;
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

/// A chase algorithm's tuning (`GetTuning`, slot 7): the pitch smoothing's `(x, y, z, w)` when
/// the record's flag is set, `None` when the getter clears it.
pub type ChaseTuning = Option<[FpuF32; 4]>;

/// The tuning record's flag word (after `x`, `y`, `z`, `w` at `+0`..`+0xc`).
const TUNING_FLAG: u32 = 0x10;

/// Store a tuning as the old getters did: the flag (1) and `y`, `x`, `w`, `z`, or only the
/// cleared flag.
pub fn store_tuning(c: &mut Cpu, out: u32, tuning: ChaseTuning) {
    match tuning {
        Some([x, y, z, w]) => {
            c.sw(out.wrapping_add(TUNING_FLAG), 1);
            c.sw(out.wrapping_add(4), y.0 as u64);
            c.sw(out, x.0 as u64);
            c.sw(out.wrapping_add(0xc), w.0 as u64);
            c.sw(out.wrapping_add(8), z.0 as u64);
        }
        None => c.sw(out.wrapping_add(TUNING_FLAG), 0),
    }
}

// --- Guest functions still called by address. ------------------------------------------------

const POST_UPDATE: u32 = 0x0016_6228;
/// `ChaseCameraAlgorithm_ComputeAngles(this, flag)`.
const COMPUTE_ANGLES: u32 = 0x0016_6640;
/// `ChaseCameraAlgorithm_SmoothPitch(this, x, y, z, w)` (floats in `f12`..`f15`).
const SMOOTH_PITCH: u32 = 0x0016_62a0;
/// `ChaseCameraAlgorithm_CheckDistanceReset_Wrapper(this)`.
const CHECK_DISTANCE: u32 = 0x0016_6530;
/// `ChaseCameraAlgorithm_BuildOutputView(this)`.
const BUILD_OUTPUT_VIEW: u32 = 0x0016_6f90;

// --- The algorithm and its vtable. ---------------------------------------------------------------

/// `CameraAlgorithm`'s vtable pointer, and the function word of slot 7 (`GetTuning`).
const ALGORITHM_VTABLE: u32 = 0x10;
const VT_GET_TUNING: u32 = 0x3c;

/// The `GetTuning` methods of the chase vtables (slot 7).
const MANUAL_GET_TUNING: u32 = 0x0016_04b0;
const MATRIX_GET_TUNING: u32 = 0x0016_07d8;
const RELATIVE_GET_TUNING: u32 = 0x0016_0bf0;
const SPLINE_GET_TUNING: u32 = 0x0016_13e8;
const IDLE_GET_TUNING: u32 = 0x0016_1720;
const BASE_GET_TUNING: u32 = 0x0016_7e58;
const LAZY_GET_TUNING: u32 = 0x0016_8330;
const LOOK_BACK_GET_TUNING: u32 = 0x0016_86c8;
const MID_RIGHT_GET_TUNING: u32 = 0x0016_8a40;
const MID_LEFT_GET_TUNING: u32 = 0x0016_8d50;
const DEFAULT_2_GET_TUNING: u32 = 0x0017_6ae0;
const DEFAULT_3_GET_TUNING: u32 = 0x0017_6de0;
const DEFAULT_4_GET_TUNING: u32 = 0x0017_70e0;
const DIRECTION_NE_GET_TUNING: u32 = 0x0017_7558;
const SPOKE_GET_TUNING: u32 = 0x0017_7ec8;
const SUPERPIPE_GET_TUNING: u32 = 0x0017_85c0;
const POST_RACE_GET_TUNING: u32 = 0x0017_8ba8;

/// The algorithm's tuning: its vtable's slot-7 getter, as a direct call of that getter's core.
fn tuning(c: &mut Cpu, algorithm: u32) -> R<ChaseTuning> {
    let vtable = c.lw(algorithm.wrapping_add(ALGORITHM_VTABLE)) as u32;
    let getter = c.lw(vtable.wrapping_add(VT_GET_TUNING)) as u32;
    Ok(match getter {
        MANUAL_GET_TUNING | MATRIX_GET_TUNING | RELATIVE_GET_TUNING | SPLINE_GET_TUNING
        | IDLE_GET_TUNING => crate::camera_7::algorithm_get_tuning_value(),
        LAZY_GET_TUNING => crate::camera_8::lazy_chase_camera_algorithm_get_tuning_value(),
        LOOK_BACK_GET_TUNING => {
            crate::camera_8::look_back_chase_camera_algorithm_get_tuning_value()
        }
        MID_RIGHT_GET_TUNING => crate::camera::mid_right_chase_camera_algorithm_get_tuning_value(c),
        MID_LEFT_GET_TUNING => crate::camera::mid_left_chase_camera_algorithm_get_tuning_value(c),
        DEFAULT_2_GET_TUNING => {
            crate::cameratriggerfactory_4::default_2_chase_camera_algorithm_get_tuning_value(c)
        }
        DEFAULT_3_GET_TUNING => {
            crate::cameratriggerfactory_4::default_3_chase_camera_algorithm_get_tuning_value(c)
        }
        DEFAULT_4_GET_TUNING => {
            crate::cameratriggerfactory_4::default_4_chase_camera_algorithm_get_tuning_value(c)
        }
        DIRECTION_NE_GET_TUNING => {
            crate::cameratriggerfactory_4::direction_ne_chase_camera_algorithm_get_tuning_value(c)
        }
        SPOKE_GET_TUNING => crate::cameratriggerfactory_4::spoke_chase_camera_get_tuning_value(c),
        SUPERPIPE_GET_TUNING => {
            crate::cameratriggerfactory_5::superpipe_chase_camera_get_tuning_value(c)
        }
        POST_RACE_GET_TUNING => {
            crate::cameratriggerfactory_17::post_race_1_chase_camera_algorithm_get_tuning_value()
        }
        BASE_GET_TUNING => {
            (c.hooks.fatal)(
                c,
                POST_UPDATE,
                &format!(
                    "ChaseCameraAlgorithm_PostUpdate: algorithm {algorithm:#x} still has the abstract chase vtable {vtable:#x}, whose GetTuning writes no tuning"
                ),
            );
            return Err(Unwound);
        }
        _ => {
            (c.hooks.fatal)(
                c,
                POST_UPDATE,
                &format!(
                    "ChaseCameraAlgorithm_PostUpdate: algorithm {algorithm:#x} (vtable {vtable:#x}) has GetTuning {getter:#x}, not a chase camera's"
                ),
            );
            return Err(Unwound);
        }
    })
}

/// `void ChaseCameraAlgorithm_PostUpdate(this)` (0x166228, vtable slot 8): the leaf class's
/// tuning, `ComputeAngles(this, 0)`, `SmoothPitch(this, x, y, z, w)` when the class has a
/// tuning, then `CheckDistanceReset_Wrapper(this)` and `BuildOutputView(this)`.
pub fn chase_camera_algorithm_post_update(c: &mut Cpu, algorithm: u32) -> R<()> {
    let tuning = tuning(c, algorithm)?;
    gcall(c, COMPUTE_ANGLES, [algorithm, 0])?;
    if let Some([x, y, z, w]) = tuning {
        c.f[12] = x.0;
        c.f[13] = y.0;
        c.f[14] = z.0;
        c.f[15] = w.0;
        gcall(c, SMOOTH_PITCH, [algorithm])?;
    }
    gcall(c, CHECK_DISTANCE, [algorithm])?;
    gcall(c, BUILD_OUTPUT_VIEW, [algorithm])?;
    Ok(())
}

/// The adapter: `v0` / `v1` stay as `BuildOutputView` left them (the old body's epilogue only
/// restored `s0`, `ra` and `sp`).
fn a_chase_camera_algorithm_post_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let algorithm = arg(c, 0);
    if chase_camera_algorithm_post_update(c, algorithm).is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    POST_UPDATE,
    a_chase_camera_algorithm_post_update,
    "ChaseCameraAlgorithm_PostUpdate",
)];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{DATA, GAME_GP, elf_image, fresh};
    use ssx3_ee_rt::cpu::reg::GP;

    /// The sixteen concrete chase vtables and the abstract one, with their slot-7 getters.
    pub(super) const VTABLES: [(u32, u32); 17] = [
        (0x0045_b968, SPLINE_GET_TUNING),
        (0x0045_b9e0, RELATIVE_GET_TUNING),
        (0x0045_ba58, MATRIX_GET_TUNING),
        (0x0045_bad0, MANUAL_GET_TUNING),
        (0x0045_bb48, IDLE_GET_TUNING),
        (0x0045_bbc0, BASE_GET_TUNING),
        (0x0045_c538, MID_RIGHT_GET_TUNING),
        (0x0045_c5b0, MID_LEFT_GET_TUNING),
        (0x0045_c628, LAZY_GET_TUNING),
        (0x0045_c6a0, LOOK_BACK_GET_TUNING),
        (0x0045_c9c0, DEFAULT_4_GET_TUNING),
        (0x0045_ca38, DEFAULT_3_GET_TUNING),
        (0x0045_cab0, DEFAULT_2_GET_TUNING),
        (0x0045_cb28, DIRECTION_NE_GET_TUNING),
        (0x0045_cbd8, POST_RACE_GET_TUNING),
        (0x0045_cc50, SUPERPIPE_GET_TUNING),
        (0x0045_ccc8, SPOKE_GET_TUNING),
    ];

    /// The getters that set the flag (the others clear it).
    const SETS_FLAG: [u32; 8] = [
        MID_RIGHT_GET_TUNING,
        MID_LEFT_GET_TUNING,
        DEFAULT_2_GET_TUNING,
        DEFAULT_3_GET_TUNING,
        DEFAULT_4_GET_TUNING,
        DIRECTION_NE_GET_TUNING,
        SPOKE_GET_TUNING,
        SUPERPIPE_GET_TUNING,
    ];

    const ALGO: u32 = DATA + 0x5e_3000;
    const VT: u32 = DATA + 0x5e_3800;

    thread_local! {
        static FATAL_PC: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }

    fn halting(_: &mut Cpu, pc: u32, _: &str) {
        FATAL_PC.with(|p| p.set(pc));
    }

    /// The image's chase vtables hold this function in slot 8 and the listed getter (delta 0)
    /// in slot 7, and the dispatch knows every concrete one; the image's tuning constants come
    /// out as the getters store them.
    #[test]
    fn post_update_vtables_match_the_image() {
        let mut c = fresh();
        elf_image(&mut c);
        c.g[GP][0] = GAME_GP as u64;
        c.hooks.fatal = halting;
        for (vtable, getter) in VTABLES {
            assert_eq!(c.bus.read32(vtable + 0x44), POST_UPDATE, "{vtable:#x}");
            assert_eq!(c.bus.read16(vtable + 0x40), 0, "{vtable:#x}");
            assert_eq!(c.bus.read32(vtable + VT_GET_TUNING), getter, "{vtable:#x}");
            assert_eq!(c.bus.read16(vtable + 0x38), 0, "{vtable:#x}");
            c.bus.write32(ALGO + ALGORITHM_VTABLE, vtable);
            FATAL_PC.with(|p| p.set(0));
            let t = tuning(&mut c, ALGO);
            if getter == BASE_GET_TUNING {
                assert!(t.is_err());
                assert_eq!(FATAL_PC.with(|p| p.get()), POST_UPDATE);
                continue;
            }
            let t = t.unwrap();
            assert_eq!(t.is_some(), SETS_FLAG.contains(&getter), "{getter:#x}");
            assert_eq!(FATAL_PC.with(|p| p.get()), 0);
        }
    }

    /// A vtable whose slot 7 is no chase getter halts before any call.
    #[test]
    fn post_update_halts_on_an_unknown_getter() {
        let mut c = fresh();
        c.g[GP][0] = GAME_GP as u64;
        c.hooks.fatal = halting;
        c.bus.write32(ALGO + ALGORITHM_VTABLE, VT);
        for getter in [0x0012_3450, BASE_GET_TUNING, 0] {
            c.bus.write32(VT + VT_GET_TUNING, getter);
            FATAL_PC.with(|p| p.set(0));
            assert!(chase_camera_algorithm_post_update(&mut c, ALGO).is_err());
            assert_eq!(FATAL_PC.with(|p| p.get()), POST_UPDATE);
        }
    }
}

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod boundary {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, RA as CALLER, Rng, fill};
    use crate::ssx3_ee::s02;
    use ssx3_ee_rt::cpu::reg::*;
    use std::ptr::addr_of_mut;

    /// This module's gate word (the fakes run only while it holds `MAGIC`), the call counter,
    /// the call that unwinds (0: none), the callees' journal (0x20 bytes per call) and the
    /// registers a returning run leaves.
    const GATE: u32 = DATA + 0x5e_0000;
    const MAGIC: u32 = 0x1662_28c7;
    const CALLS: u32 = GATE + 4;
    const STOP: u32 = GATE + 8;
    const JOURNAL: u32 = GATE + 0x100;
    const RESULT: u32 = GATE + 0x400;
    /// The algorithm (four placements) and its vtable (three placements).
    const ALGO: u32 = DATA + 0x5e_1000;
    const VT: u32 = DATA + 0x5e_2000;

    /// The concrete getters the fixtures point slot 7 at.
    const GETTERS: [u32; 16] = [
        SPLINE_GET_TUNING,
        RELATIVE_GET_TUNING,
        MATRIX_GET_TUNING,
        MANUAL_GET_TUNING,
        IDLE_GET_TUNING,
        MID_RIGHT_GET_TUNING,
        MID_LEFT_GET_TUNING,
        LAZY_GET_TUNING,
        LOOK_BACK_GET_TUNING,
        DEFAULT_4_GET_TUNING,
        DEFAULT_3_GET_TUNING,
        DEFAULT_2_GET_TUNING,
        DIRECTION_NE_GET_TUNING,
        POST_RACE_GET_TUNING,
        SUPERPIPE_GET_TUNING,
        SPOKE_GET_TUNING,
    ];

    /// A step: journal what it gets (the target and `a0`; `a1` of `ComputeAngles`; the four
    /// floats of `SmoothPitch`), leave a mark in the algorithm, then fresh caller-saved
    /// registers, and return or unwind.
    fn step(c: &mut Cpu, target: u32) {
        assert_eq!(c.pc, target);
        let n = c.bus.read32(CALLS) + 1;
        assert!(n <= 4, "more than four steps");
        c.bus.write32(CALLS, n);
        let at = JOURNAL + 0x20 * n;
        let algorithm = c.g[A0][0] as u32;
        c.bus.write32(at, target);
        c.bus.write32(at + 4, algorithm);
        if target == COMPUTE_ANGLES {
            c.bus.write32(at + 8, c.g[A1][0] as u32);
        }
        if target == SMOOTH_PITCH {
            for i in 0..4 {
                c.bus.write32(at + 0x10 + 4 * i as u32, c.f[12 + i]);
            }
        }
        c.bus
            .write32(algorithm.wrapping_add(0x50 + 4 * n), target ^ n);
        let h = 0x5a00_0000_0000_0000 | u64::from(target) << 8 | u64::from(n);
        for (i, r) in [
            AT, V0, V1, A0, A1, A2, A3, T0, T1, T2, T3, T4, T5, T6, T7, T8, T9,
        ]
        .into_iter()
        .enumerate()
        {
            c.g[r] = [h + i as u64, !h];
        }
        for f in 0..20 {
            c.f[f] = 0x3e00_0000 | (target & 0xf_fff0) | n | ((f as u32) << 20);
        }
        c.pc = if c.bus.read32(STOP) == n {
            0xdead_0000 | n << 4
        } else {
            c.g[RA][0] as u32
        };
    }

    macro_rules! gated_steps {
        ($($name:ident $slot:ident $gen:ident $target:expr;)*) => {
            $(fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), s02::$gen);
                }
                step(c, $target);
            })*

            /// Hook the steps into their override slots (once per process) and open the gate.
            fn arm(c: &mut Cpu) {
                $(hook(addr_of_mut!(s02::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_steps! {
        fake_compute_angles OVERRIDE_00166640 f_00166640__generated COMPUTE_ANGLES;
        fake_smooth_pitch OVERRIDE_001662A0 f_001662a0__generated SMOOTH_PITCH;
        fake_check_distance OVERRIDE_00166530 f_00166530__generated CHECK_DISTANCE;
        fake_build_output_view OVERRIDE_00166F90 f_00166f90__generated BUILD_OUTPUT_VIEW;
    }

    /// The old body's virtual `GetTuning` ran the real getter (its record is in the stack
    /// window); the typed side calls the getter's core. With the flag clear the old body passed
    /// the record's stale first word on in `f12` to the last two steps, which never read it.
    fn map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        let target = r[0] as u32;
        if super::tests::VTABLES.iter().any(|v| v.1 == target) {
            return Map::Drop(0);
        }
        if target == CHECK_DISTANCE || target == BUILD_OUTPUT_VIEW {
            let mut r = *r;
            r[5] = 0;
            return Map::As(r);
        }
        fakes::kernel_map(c, r)
    }

    /// Run an entry and store the registers it leaves when it returns.
    fn run(c: &mut Cpu, entry: fn(&mut Cpu)) {
        entry(c);
        c.bus.write32(RESULT, c.pc);
        if c.pc == CALLER {
            for i in 0..32 {
                c.bus.write64(RESULT + 0x10 + 16 * i as u32, c.g[i][0]);
                c.bus.write64(RESULT + 0x18 + 16 * i as u32, c.g[i][1]);
            }
            for i in 0..32 {
                c.bus.write32(RESULT + 0x210 + 4 * i as u32, c.f[i]);
            }
        }
    }

    fn old(c: &mut Cpu) {
        run(c, s02::f_00166228__generated);
    }

    fn typed(c: &mut Cpu) {
        run(c, a_chase_camera_algorithm_post_update);
    }

    /// Seeds: the getter (every concrete one: eight with a tuning, eight without), the call that
    /// unwinds (none, or each of the up to four steps), the algorithm and vtable placement, the
    /// slot's delta, random tuning constants and stack words, and garbage in the upper halves
    /// of the algorithm pointer and the return address.
    fn setup(c: &mut Cpu, seed: u32) {
        let mut r: Rng = fakes::machine(c, seed, 0x1662_28c7, 0);
        c.pc = POST_UPDATE;
        c.g[RA][0] = u64::from(r.next_u32()) << 32 | u64::from(CALLER);
        let algorithm = ALGO + 0x200 * (seed % 4);
        c.g[A0][0] = u64::from(r.next_u32()) << 32 | u64::from(algorithm);
        fill(c, &mut r, algorithm, 0x80);
        let vtable = VT + 0x100 * (seed % 3);
        fill(c, &mut r, vtable, 0x20);
        let delta = [0i16, -8, 12][(seed / 4 % 3) as usize];
        c.bus.write16(vtable + 0x38, delta as u16);
        c.bus
            .write32(vtable + VT_GET_TUNING, GETTERS[(seed % 16) as usize]);
        c.bus.write32(algorithm + ALGORITHM_VTABLE, vtable);
        // Every getter's constants (`gp - 0x66cc` .. `gp - 0x5db0`).
        fill(c, &mut r, GAME_GP - 0x6700, 0x280);
        c.bus.write32(CALLS, 0);
        c.bus.write32(STOP, seed / 16 % 5);
        arm(c);
    }

    /// Branches: every concrete getter, with a tuning (four steps, `SmoothPitch` with the
    /// tuning in `f12`..`f15`) and without (three steps); unwinding at each step.
    #[test]
    fn chase_camera_algorithm_post_update_boundary() {
        fakes::boundary_mapped(old, typed, 160, &setup, map, &[]);
    }
}
