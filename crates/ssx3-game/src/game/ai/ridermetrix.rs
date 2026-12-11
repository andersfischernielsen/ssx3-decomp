//! `src/ai/ridermetrix.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

#[cfg(test)]
pub(crate) use crate::game::ai::rider::rate_step_60;
pub(crate) use crate::game::main::gamemode::low as low_2;
#[cfg(test)]
use crate::ps2f::FpuF32;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// Direct calls (same shard; these go through the shard's override slots, so
/// an installed replacement is reached as well).
pub(crate) mod callee {}

/// `RiderBase` (and its owner/board sub-objects) fields the HUD reads.
pub(crate) mod rider {}

/// `gp`-relative globals used here.
pub(crate) mod g {}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod addr {}

// ---------------------------------------------------------------------------
// Field offsets.

/// `RiderMetrix` fields the trick HUD reads and writes (the reference names
/// from `sMetrix17C28`; the ones the C++ left unnamed keep their offset).
pub(crate) mod mx {}

/// Cross-shard calls the generator emitted as `call_indirect`.
pub(crate) mod table {

    /// `func_00312aa0(anim, int)` (0x312aa0): play an animation.
    pub const PLAY_ANIM: u32 = 0x0031_2aa0;
}

// ---------------------------------------------------------------------------
// RiderMetrix_Update.

// ---------------------------------------------------------------------------
// Forwards with extra arguments or a result the wrapper re-reads.

// ---------------------------------------------------------------------------
// Rider metrics / BE.

// ---------------------------------------------------------------------------
// Rider metrics and state.

/// `swc1 f, off(reg)`.
#[inline]
pub(crate) fn swc1_r(c: &mut Cpu, f: usize, reg: usize, off: u32) {
    let a = low_2(c, reg).wrapping_add(off);
    c.swc1(f, a);
}

// ---------------------------------------------------------------------------
// Rider metrics HUD slots.

// ---------------------------------------------------------------------------
// Rider metrics.

// ---------------------------------------------------------------------------
// Rider tricks and effects.

// ---------------------------------------------------------------------------
// RiderMetrix_OnSplitMarker (0x00001194c0).

// ---------------------------------------------------------------------------
// Memory helpers (the same widths and sign extension as the original's).
#[cfg(test)]

/// The trick HUD's number animation steps toward its target by at most one
/// `1/30` entry per tick (two 60 Hz frames of progress): [`rate_step_60`].
#[inline]
pub(crate) fn hud_step_30(c: &mut Cpu) -> FpuF32 {
    rate_step_60(c, FpuF32::from_f32(1.0f32 / 30.0))
}
#[cfg(test)]

/// The trick-name banner's alpha oscillates with `sin(frameCounter * 6°)`:
/// 6° per 60 Hz frame, so the phase per tick is [`rate_step_60`] of it (exact
/// at 60, where nothing is written; the 120/240 factors are 1/2, 1/4).
#[inline]
pub(crate) fn hud_wave_step(c: &mut Cpu, six_degrees: FpuF32) -> FpuF32 {
    rate_step_60(c, six_degrees)
}
#[cfg(test)]

/// The boost-level bar's slew step: `1/150` per 60 Hz tick (the game's entry
/// at gp-0x7a64).
#[inline]
pub(crate) fn hud_step_150(c: &mut Cpu) -> FpuF32 {
    rate_step_60(c, FpuF32(0x3bda_740f))
}
#[cfg(test)]

/// The band `1 ± step` around a bar's 1.0 target in which the step snaps to it
/// (`above`: `1 + step`, else `1 - step`). At 60 the baked thresholds are used
/// instead, so this is only called on the other branch.
#[inline]
pub(crate) fn hud_band(step: FpuF32, above: bool) -> FpuF32 {
    if above {
        FpuF32::ONE + step
    } else {
        FpuF32::ONE - step
    }
}

pub(crate) mod target_speed {}

// ---------------------------------------------------------------------------
// RiderMetrix_SetFlipAmount (0x1198d8)

// ---------------------------------------------------------------------------
// RiderMetrix_SetSpinAmount (0x119898)

// ---------------------------------------------------------------------------
// RiderMetrix_GetTrickBonus (0x117908)

pub(crate) mod finish_trick_callee {}

pub(crate) mod land_trick_callee {}

pub(crate) mod add_trick_callee {}

// ---------------------------------------------------------------------------
// RiderMetrix_InterruptTrick (0x119e38)

// ---------------------------------------------------------------------------
// RiderMetrix_BankCombo (0x117718)

pub(crate) mod combo_points {}

// ---------------------------------------------- RiderMetrix_AddTrickHistory

// ---------------------------------------------------------------------------
// RiderMetrix_CountTrickRepeats (0x1190f0)

// ---------------------------------------------------------------------------
// RiderMetrix_ShowHUDText (0x117ae8).

// ---------------------------------------------------------------------------
// RiderMetrix_ShowTrickName (0x118ff8)

// ---------------------------------------------------------------------------
// RiderMetrix_BankPendingScore (0x11a7a8)
// ---------------------------------------------------------------------------

// 1.5f

// ---------------------------------------------------------------------------
// 0x00117990 RiderMetrix_GetTrickScore

// ---------------------------------------------------------------------------
// RiderMetrix_OnWipeout (0x119b08)

// -- Callees ----------------------------------------------------------------

// -- HUD message wrappers -------------------------------------------------------

// -- RiderMetrix_AwardPoints ---------------------------------------------------------

// -- RiderTuning_FillTable4a6310 --------------------------------------------------------

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::game::ai::rider::smoothing_60;

    use crate::difftest::DATA;

    // ------------------------------------------------------------------
    // Rider metrics / BE.

    // ---------------------------------------------------------- rider metrics

    /// The metrix, its rider and the objects the HUD callees walk through.
    pub(crate) const M: u32 = DATA + 0x4000;

    /// The BE-library singleton and the audio system the HUD calls into.
    pub(crate) const BELIB: u32 = DATA + 0x30000;

    /// The trick HUD's two hand-converted per-tick quantities: the banner's
    /// tracking step (a `1/30` `.lit4` entry: two 60 Hz frames of progress per
    /// tick) and its oscillation phase (`6°` per 60 Hz frame). A tick at `r` Hz
    /// must carry `60 / r` of the 60 Hz amount, so a second of ticks covers as
    /// much of the animation as a second at 60. At 60 both keep the game's
    /// values (the entries are loaded unchanged).
    #[test]
    fn rider_metrix_update_trick_hud_follows_the_rate() {
        use crate::tick;
        // The game's `6°` in radians (the entry at gp-0x7ae0).
        const SIX_DEGREES: FpuF32 = FpuF32(0x3dd6_7751);
        let mut c = crate::difftest::fresh();
        tick::set_for_test(&mut c, 60);
        assert_eq!(
            hud_wave_step(&mut c, SIX_DEGREES),
            SIX_DEGREES,
            "60 Hz phase"
        );
        assert_eq!(hud_step_30(&mut c).to_f32(), 1.0f32 / 30.0, "60 Hz step");
        assert_eq!(hud_step_150(&mut c), FpuF32(0x3bda_740f), "60 Hz bar step");
        for hz in [120u32, 240] {
            tick::set_for_test(&mut c, hz);
            // The same progress per tick, measured in 60 Hz frames.
            let frames = hz / 60;
            let step = hud_step_30(&mut c).to_f32() * frames as f32;
            assert!(
                (step - 1.0f32 / 30.0).abs() < 1e-9,
                "{hz} Hz: {frames} ticks of the step cover {step}, not 1/30"
            );
            // ... and the same phase per tick, so the wave keeps its period.
            let phase = hud_wave_step(&mut c, SIX_DEGREES).to_f32() * frames as f32;
            assert!(
                (phase - SIX_DEGREES.to_f32()).abs() < 1e-7,
                "{hz} Hz: {frames} ticks of the wave cover {phase} rad, not 6°"
            );
            // The boost bar's step, and the band it snaps inside: one tick
            // wide, so a second of ticks moves the bar as far as at 60.
            let bar = hud_step_150(&mut c).to_f32() * frames as f32;
            let want_bar = FpuF32(0x3bda_740f).to_f32();
            assert!(
                (bar - want_bar).abs() < 1e-9,
                "{hz} Hz: {frames} ticks of the bar step cover {bar}, not {want_bar}"
            );
            let one_tick = FpuF32(tick::step_bits(hz)); // the 1/60 entry, patched
            for (above, want) in [
                (true, 1.0f32 + 1.0 / hz as f32),
                (false, 1.0 - 1.0 / hz as f32),
            ] {
                let band = hud_band(one_tick, above).to_f32();
                assert!(
                    (band - want).abs() < 1e-6,
                    "{hz} Hz: band {band}, not {want}"
                );
            }
        }
    }

    /// `RiderMetrix_Update`'s smoothed speed (`avg = avg*0.9 + speed*0.1` per
    /// tick): after one second of ticks the average must be the same at any
    /// rate, so the filter's time constant (and the peak speed it feeds) does
    /// not change with the tick rate.
    #[test]
    fn rider_metrix_update_smoothed_speed_follows_the_rate() {
        use crate::tick;
        const TARGET: f32 = 100.0;
        let mut c = crate::difftest::fresh();
        let run = |c: &mut Cpu, hz: u32| -> f32 {
            tick::set_for_test(c, hz);
            // The two factors the function multiplies by (`0.9` and `0.1`).
            let a = smoothing_60(c, FpuF32::from_f32(0.1));
            let keep = FpuF32::ONE - a;
            let mut avg = FpuF32::ZERO;
            for _ in 0..hz {
                avg = avg * keep + FpuF32::from_f32(TARGET) * a;
            }
            avg.to_f32()
        };
        let at_60 = run(&mut c, 60);
        // One time constant (~0.158 s) of a 100 unit/s step.
        assert!(at_60 > 99.0 && at_60 < 100.0, "{at_60}");
        for hz in [120u32, 240] {
            let at = run(&mut c, hz);
            assert!(
                (at - at_60).abs() < 1e-3,
                "{hz} Hz: {at} after 1 s, 60 Hz: {at_60}"
            );
        }
    }

    // ------------------------------------------------ Rider_UpdateTargetSpeed

    pub(crate) mod target_speed_fixture {}

    // -- 0x00117ae8 RiderMetrix_ShowHUDText -----------------------------------

    // -- 0x00118ff8 RiderMetrix_ShowTrickName --------------------------------

    // -- RiderMetrix_OnWipeout -------------------------------------------

    // -------------------------------------- RiderMetrix_GetRecoveryBoost

    // -- HUD wrappers ------------------------------------------------------------

    // -- RiderMetrix_AwardPoints -------------------------------------------------------

    // -- RiderTuning_FillTable4a6310 -----------------------------------------------------
}
