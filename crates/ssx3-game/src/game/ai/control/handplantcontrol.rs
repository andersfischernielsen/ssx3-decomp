//! `src/ai/control/handplantcontrol.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

#[cfg(test)]
use crate::ps2f::FpuF32;
#[cfg(test)]
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;
#[cfg(test)]
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// Direct call targets, as the generated body calls them (the shard alias,
/// which dispatches through its override slot).
pub(crate) mod callee {

    // No generated slot; called through `call_ptr` like the bare-`u32` entries below.
}

// ---------------------------------------------------------------------------
// Ground probe.

/// `Contact` records (0x80 bytes) as the collision queries fill them.
pub(crate) mod contact {}

/// Rider fields this function reads or writes.
pub(crate) mod rider {}

/// gp offsets of the globals this module reads.
pub(crate) mod global {}

/// The computer rider's AI bookkeeping.
pub(crate) mod computer {}

// ---------------------------------------------------------------------------
// Speed curve and the carve response.

/// `sCurvePt_13D028` pairs: four `{x, y}` points, x ascending.
pub(crate) mod speed_curve {}

/// `RiderGroundState` fields used by the friction model, and the rider field
/// the model publishes its normalised slip to.
pub(crate) mod ground_state {}

// ---------------------------------------------------------------------------
// Rider air state.

/// Rider fields used by the air-state update.
pub(crate) mod air {}

/// Air-predictor fields.
pub(crate) mod anim {}

/// `gp`-relative globals used here.
pub(crate) mod g {}

/// Calls the generator emitted as `call_indirect` (cross-shard `jal`).
pub(crate) mod target {}

// ---------------------------------------------------------------------------
// Focus manager octree.

// 0.036

// 4.0086374

// `D_004A1140`

// ---------------------------------------------------------------------------
// Flags64_Test.

// 0.9250819683074951f

// ---------------------------------------------------------------------------
// Register and memory helpers.

#[cfg(test)]
/// On the ground the board turns towards the velocity by a share of its
/// heading error every tick (0x13e6cc), stock once per 1/60 s. Keep the share
/// left per 1/60 s at finer ticks; a share outside (0, 1) stays as it is.
fn yaw_align_gain(hz: u32, gain: f32) -> f32 {
    if hz == 60 || !(gain > 0.0 && gain < 1.0) {
        return gain;
    }
    1.0 - (1.0 - gain).powf(60.0 / hz as f32)
}

// ---------------------------------------------------------------------------
// Riders.

#[cfg(test)]
/// The turn gain `RiderAirState_Update` (0x139a20) hands
/// `Rider_UpdateOrientation` (0x121aa0) when less than one tick of the air
/// window is left. The gain is per second: the other branch passes `time scale
/// / window left`, and the consumer turns by `min(angle * gain, cap) * step`.
/// Here the window counts as one tick: the original `time scale * 59.999996`
/// (the reciprocal of `1/60`), `time scale / step` at any other rate.
#[inline]
pub(crate) fn air_last_turn_fraction(c: &mut Cpu, time_scale: FpuF32, fallback: FpuF32) -> FpuF32 {
    if crate::tick::rate(c) == 60 {
        time_scale * fallback
    } else {
        time_scale * FpuF32::ONE.div(FpuF32::from_f32(crate::tick::dt(c)))
    }
}

// ---------------------------------------------------------------------------
// Board ray.

// ---------------------------------------------------------------------------
// Rider and game-state predicates.

// ---------------------------------------------------------------------------
// VU0 sequences (macro mode), exactly as the original issues them.

// ---------------------------------------------------------------------------
// RiderAirState_PostUpdate.

// ---------------------------------------------------------------------------
// RiderRailslideState_Update (0x13af28, handplantcontrol.cpp).

// `RiderRailslideState` fields (offsets from the state object).

// Rider fields the rail update reads or writes (offsets from the rider).

// Stack slots (offsets from the frame base).

// Callee-saved spill slots.

// Reused VU spill slots, kept in address order; neutral names.

/// Pool floats the rail update loads (gp-relative, subtracted), with the
/// values from the ELF.
pub(crate) mod rail_pool {}

/// Named float immediates (each loaded through AT/mtc1 exactly as written).
pub(crate) mod rail_float {}

// ---------------------------------------------------------------------------
// RiderGroundState_Enter / _Exit.

// ---------------------------------------------------------------------------
// Rider_InitData.

// Rider / ground-state layout used below (byte offsets):
//
//   GroundState: +0 steering angle, +4/+8 ground speeds, +0xc grounded flag,
//                +0x18 Rider*.
//   Rider:       +0x110/+0x120 position/quaternion, +0x1e0 direction
//                quaternion, +0x1f0 pitch, +0x208 roll, +0x214 dead zone,
//                +0x220 grip, +0x2c0..+0x2dc lean/speed outputs,
//                +0x2e4 max tilt, +0x300 steering, +0x308 airborne flag,
//                +0x31c lean output, +0x370 contact normal,
//                +0x378 vertical speed, +0x390/+0x3a0/+0x3b0/+0x3d0 contact
//                frame, +0x3f8 drag output, +0x438 ground index,
//                +0x454 ground contact parameter, +0x758 friction output,
//                +0x77c state object, +0x780 model, +0x784 animation,
//                +0x860 overlap list, +0x864 collision group, +0x86c/+0xb34
//                character record ids, +0x874 wind enabled.
//
// The frame at sp holds the accumulated force and collision output.

pub(crate) mod air_walls {}

pub(crate) mod boost_accel {}

// ---------------------------------------------------------------------------
// RiderGroundState_CollideWalls (0x13f488, handplantcontrol.cpp)

// ---------------------------------------------------------------------------
// RiderGroundState_PostUpdate (0x13f178, handplantcontrol.cpp)

// --------------------------------------------- RiderGroundState_ComputeDrag

// ---------------------------------------------------------------------------
// 0x13f8f8 ObjPtrArray_MergeSort

// ---------------------------------------------------------------------------
// RiderAirState_PlayLandAnim2 (0x13a968)

// ---------------------------------------------------------------------------
// RiderAirState_Enter (0x1399e0).

// ---------------------------------------------------------------------------
// ObjPtrArray_Sort (0x13fad8)

// ---------------------------------------------------------------------------
// RiderAirState_CollideWalls (0x13aa48)

// ---------------------------------------------------------------------------
// RiderRailslideState_CollideWalls (0x13c140)

// ---------------------------------------------------------------------------
// RiderRailslideState_ComputeRailFrame (0x13bd80)

// ---------------------------------------------------------------------------
// Rider-derived state constructors (RiderGroundState_ctor, RiderWipeoutState_ctor,
// RiderWipeoutSub_ctor, RiderHandplantState_ctor): gcc 2.9x constructors of
// objects with a virtual `cRider` base.

#[cfg(test)]
pub(crate) mod tests {
    use ssx3_game_base::difftest::Portable as _;

    #[test]
    fn yaw_align_gain_keeps_the_stock_share_per_sixtieth() {
        for hz in [60, 120, 240] {
            for gain in [0.05f32, 0.1, 0.5, 0.9] {
                let mut error = 1.0f32;
                for _ in 0..hz / 60 {
                    error -= super::yaw_align_gain(hz, gain) * error;
                }
                assert!((error - (1.0 - gain)).abs() < 1e-6, "{hz} {gain}: {error}");
            }
            for gain in [0.0f32, 1.0, -0.5, 9.7] {
                assert_eq!(super::yaw_align_gain(hz, gain).to_bits(), gain.to_bits());
            }
        }
    }

    use super::*;

    use crate::difftest::elf_image;

    use crate::difftest::GAME_GP;
    use crate::difftest::Rng;

    use ssx3_ee::s00;

    // -----------------------------------------------------------------
    // Ground probe.

    /// What `Rider_UpdateOrientation` (0x121aa0) and its callees read from the game image, which
    /// the synthetic image holds hash words for: its `.lit4` words (`gp - 0x78e8..0x78cc`: -pi/2,
    /// pi/2, pi, pi, then pi/2 and 1e-5 for each half; the step at `gp - 0x78c8` is the test's),
    /// the zero vector it compares the heading with and the reference axis (0x4ff120, 0x4ff140,
    /// `.bss` written at boot), `Quat_FromTwoVectors`' sine limit and pi (`gp - 0x2ed0`,
    /// `gp - 0x2ecc`), and `Math_Asin`'s series coefficients (0x4a3ee0, initialised data: the
    /// arcsine's Taylor terms 1/6, 3/40, 15/336, 105/3456).
    fn orientation_data(c: &mut Cpu) {
        use crate::difftest::put_words;
        const PI: u32 = 0x4049_0fdb;
        const HALF_PI: u32 = 0x3fc9_0fdb;
        const NEG_HALF_PI: u32 = 0xbfc9_0fdb;
        const EPS: u32 = 0x3727_c5ac;
        put_words(
            c,
            GAME_GP - 0x78e8,
            &[NEG_HALF_PI, HALF_PI, PI, PI, HALF_PI, EPS, HALF_PI, EPS],
        );
        put_words(c, 0x004f_f120, &[0; 4]);
        put_words(c, 0x004f_f140, &[0, 0, 0x3f80_0000, 0]);
        put_words(c, GAME_GP - 0x2ed0, &[0x3f80_0000, PI]);
        put_words(
            c,
            0x004a_3ee0,
            &[0x3e2a_aaab, 0x3d99_999a, 0x3d36_db6e, 0x3cf8_e38e],
        );
    }

    /// `RiderAirState_Update`'s last-partial-tick turn through the real
    /// `Rider_UpdateOrientation` (0x121aa0), which turns by `min(angle * gain,
    /// cap) * step`: the whole remaining turn at 60/120/240 when the cap does
    /// not bind, the same turn per second when it does, and the original
    /// multiply at 60. A gain of 1.0 would turn 1/rate of the angle per tick.
    #[test]
    fn rider_air_state_last_turn_follows_the_rate() {
        use crate::tick;
        const R: u32 = 0x0080_0000;
        const TARGET: u32 = R + 0x1000;
        // The game's value at gp-0x71cc: 59.999996 (0x426fffff), the
        // reciprocal of the 1/60 bits.
        let fallback = FpuF32(0x426f_ffff);
        assert!((fallback.to_f32() - 59.999_996f32).abs() < 1e-4);
        // The heading after `ticks` last-partial turns towards a target 0.05
        // rad away, at time scale 1.0 and angular cap `cap` (rad/s).
        let turn = |hz: u32, cap: f32, ticks: u32| {
            let mut c = crate::difftest::fresh();
            elf_image(&mut c);
            c.g[GP][0] = GAME_GP as u64;
            tick::set_for_test(&mut c, hz);
            orientation_data(&mut c);
            // The consumer's `.lit4` step.
            c.bus.write32(0x0049_b828, tick::step_bits(hz));
            // Identity orientation (quaternion at +0x120).
            c.bus.write32(R + 0x12c, 1.0f32.to_bits());
            for (i, v) in [0.05f32.psin(), 0.0, 0.05f32.pcos(), 0.0]
                .into_iter()
                .enumerate()
            {
                c.bus.write32(TARGET + i as u32 * 4, v.to_bits());
            }
            for _ in 0..ticks {
                c.g[A0][0] = R as u64;
                c.g[A1][0] = TARGET as u64;
                // The caller's default up vector (0x4ff120).
                c.g[A2][0] = 0x004f_f120;
                c.g[RA][0] = crate::difftest::RA as u64;
                c.f[12] = air_last_turn_fraction(&mut c, FpuF32::ONE, fallback).0;
                c.f[13] = cap.to_bits();
                crate::difftest::run_generated(&mut c, s00::f_00121aa0);
                assert_eq!(c.pc, crate::difftest::RA);
            }
            // The up row of the world matrix (`+0x1c0`), through the typed rider.
            let up = ssx3_game_base::race::read_rider(&mut c, R, |r| r.matrix[2]);
            up[0].patan2(up[2]).abs()
        };
        // The cap does not bind: one tick lands the whole turn.
        for hz in [60, 120, 240] {
            let heading = turn(hz, 100.0, 1);
            assert!((heading - 0.05).abs() < 0.0002, "{hz} Hz: {heading}");
        }
        // The game's cap (gp-0x71c8, 80°/s) binds: two ticks at 120 turn as
        // far as one at 60, short of the target.
        let at_60 = turn(60, 1.3962634, 1);
        let at_120 = turn(120, 1.3962634, 2);
        assert!(
            (at_120 - at_60).abs() < 0.0002,
            "capped: {at_120} at 120 Hz, {at_60} at 60"
        );
        assert!(at_120 < 0.03);
        // At 60 the original multiply, at any time scale.
        let mut c = crate::difftest::fresh();
        tick::set_for_test(&mut c, 60);
        for s in [0.5f32, 1.0, 1.15] {
            let s = FpuF32::from_f32(s);
            assert_eq!(air_last_turn_fraction(&mut c, s, fallback), s * fallback);
        }
    }

    // ------------------------------------------------------------------
    // State predicates.

    // `RiderRailslideState_Update` fixtures live in `DATA` pages: the state,
    // rider, sub-state, pose source and pose, overlap list, the rail under
    // test, its material, the flexible-rail fixtures (space, object, vtable,
    // curve; contact cases 14+ search these), and the library behind the
    // attribute lookup. `CONTACT_CASE` selects the setup variant (seed
    // layout is documented on `rail_update_setup`).

    // Geometry and the 0x1086b8 attachment guard are real. Only the moving
    // object's virtual methods and the library interface lookup are fakes;
    // their complete argument registers are logged by the shared harness.

    // -----------------------------------------------------------------
    // RiderGroundState_Enter / _Exit.

    // -- 0x0013ccf0 RiderGroundState_ComputeDrag ------------------------------

    // -- 0x001399e0 RiderAirState_Enter ---------------------------------------

    // ------------------------------------------------------- ObjPtrArray_Sort

    // ------------------------------------------- RiderAirState_CollideWalls

    /// Gated fakes for callees that have override slots, and the function
    /// that puts them in the slots (once per process; with the gate clear
    /// they run what the slots held before).
    macro_rules! oc425_fakes {
        ($($fake:ident = $shard:ident :: $slot:ident / $gen:ident @ $addr:expr $(, pre $pre:ident)?;)*) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC425_CTRL) != OC425_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($fake), ee::$shard::$gen);
                    }
                    $( $pre(c); )?
                    oc425_fake_body(c, $addr);
                }
            )*
        };
    }

    oc425_fakes! {
        // ==== FAKES ====
    }

    // -------------------------------------------------- focus octree node

    /// An edge-case 64-bit register value (0, 1, -1, small, random).
    #[allow(dead_code)]
    pub(crate) fn leaf_val(r: &mut Rng) -> u64 {
        match r.next_u32() % 8 {
            0 => 0,
            1 => 1,
            2 => u64::MAX,
            3 => (r.next_u32() % 64) as u64,
            4 => sx(r.next_u32()),
            5 => r.next_u32() as u64,
            6 => 0x8000_0000,
            _ => (r.next_u32() as u64) << 32 | r.next_u32() as u64,
        }
    }

    /// Fill `size` bytes at `start` with zero / small / random words, or, when
    /// `chase` is set, with pointers (16-byte aligned) into `ptr_lo..ptr_lo + 0x200`.
    #[allow(dead_code)]
    pub(crate) fn leaf_fill(
        c: &mut Cpu,
        r: &mut Rng,
        start: u32,
        size: u32,
        chase: bool,
        ptr_lo: u32,
    ) {
        for i in 0..size / 4 {
            let w = if chase {
                ptr_lo + 16 * (r.next_u32() % 32)
            } else {
                match r.next_u32() % 4 {
                    0 => 0,
                    1 => r.next_u32() % 16,
                    _ => r.next_u32(),
                }
            };
            c.bus.write32(start + 4 * i, w);
        }
    }
}
