//! `src/ai/control/handplantcontrol.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::Frame;
pub(crate) use crate::game::ai::computer::fr_2 as fr;
pub(crate) use crate::game::ai::computer::setf_2 as setf;
#[cfg(test)]
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::reg::*;
#[cfg(test)]
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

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

/// A `gp_2`-relative global address.
#[inline(always)]
pub(crate) fn gp_2(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
}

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

/// A `gp_4`-relative global.
#[inline(always)]
pub(crate) fn gp_4(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
}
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

/// `vf5 = q(at) * x` with `x` passed through gpr `gpr` (`mfc1`/`qmtc2`).
#[inline]
pub(crate) fn vu_scale(c: &mut Cpu, gpr: usize, at: u32) {
    use ssx3_ee_rt::vu0::{Src, X};
    c.lqc2(4, at);
    c.qmtc2(gpr, 3);
    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
}

/// `vf5 = q(a) - q(b)`.
#[inline]
pub(crate) fn vu_sub(c: &mut Cpu, a: u32, b: u32) {
    use ssx3_ee_rt::vu0::Src;
    c.lqc2(3, a);
    c.lqc2(4, b);
    c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
}

/// `sqc2 vf5, tmp; lq v0, tmp; sq v0, dst...` (the compiler's VU spill).
#[inline]
pub(crate) fn vu_spill(c: &mut Cpu, frame: Frame, tmp: u32, dst: &[u32]) {
    let t = frame.at(c, tmp);
    c.sqc2(5, t);
    c.lq(2, t);
    for &d in dst {
        let a = frame.at(c, d);
        c.sq(2, a);
    }
}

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

/// The table base the generated code builds with `lui 0x46` (`0x460000`):
/// the `Rider*Sub_dtor` bodies copy their constants from `HI - k`.
pub(crate) const HI: u32 = 0x0046_0000;

#[cfg(test)]
pub(crate) mod tests {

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

    use crate::difftest::fakes;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use ssx3_ee as ee;
    use ssx3_ee::s00;

    // -----------------------------------------------------------------
    // Ground probe.

    pub(crate) const SEEDS_2: u32 = 200;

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
            // The consumer's `.lit4` step.
            c.bus.write32(0x0049_b828, tick::step_bits(hz));
            // Identity orientation (quaternion at +0x120).
            c.bus.write32(R + 0x12c, 1.0f32.to_bits());
            for (i, v) in [0.05f32.sin(), 0.0, 0.05f32.cos(), 0.0]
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
            let x = f32::from_bits(c.bus.read32(R + 0x1c0));
            let z = f32::from_bits(c.bus.read32(R + 0x1c8));
            x.atan2(z).abs()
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

    pub(crate) fn put(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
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

    /// A call-logging fake for `addr`, gated on `ctrl == magic` and chaining
    /// to the override it replaced (the slots are shared across test modules).
    macro_rules! oc318_gated {
        ($name:ident, $prev:ident, $ctrl:expr, $magic:expr, $addr:expr, $gen:path) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $name(c: &mut Cpu) {
                if c.bus.read32($ctrl) == $magic {
                    let ra = c.g[RA][0] as u32;
                    return fake(c, $addr, ra);
                }
                crate::difftest::fakes::fall_back(c, &$prev, $gen)
            }
        };
    }
    pub(crate) use oc318_gated;

    // ------------------------------------------------------- ObjPtrArray_Sort

    // ------------------------------------------- RiderAirState_CollideWalls

    /// Gate of this module's callee fakes (in each test machine's own RAM).
    pub(crate) const OC425_CTRL: u32 = DATA + 0x0f_0400;

    pub(crate) const OC425_MAGIC: u32 = 0x4f43_3425;

    /// Forced results by fake call index: 16-byte records `{flags, v0, f0}`
    /// (flags: 1 = set v0 (sign-extended), 2 = set f0), 64 calls.
    pub(crate) const OC425_FORCED: u32 = OC425_CTRL + 0x100;

    /// Forced results by callee: 16-byte records `{target, flags, v0, f0}`
    /// (flags as above), 14 records, used when no result is forced for the
    /// call index.
    pub(crate) const OC425_TARGETS: u32 = OC425_CTRL + 0x20;

    /// The logging fake (it records every register the caller set up, so the
    /// RAM comparison checks the call), then the results the fixture forced
    /// for this call index or callee.
    pub(crate) fn oc425_fake_body(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(fakes::LOG_COUNT);
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, target, ra);
        if c.pc != ra {
            return;
        }
        let mut e = 0;
        if n < 64 && c.bus.read32(OC425_FORCED + 0x10 * n) != 0 {
            e = OC425_FORCED + 0x10 * n;
        } else {
            for k in 0..14 {
                let at = OC425_TARGETS + 0x10 * k;
                if c.bus.read32(at) == target {
                    e = at + 4;
                    break;
                }
            }
        }
        if e == 0 {
            return;
        }
        let flags = c.bus.read32(e);
        if flags & 1 != 0 {
            c.g[V0][0] = sx(c.bus.read32(e + 4));
        }
        if flags & 2 != 0 {
            c.f[0] = c.bus.read32(e + 8);
        }
    }

    /// `ScriptRider_ReadFields(rider, out)`: the fixture's list of script
    /// events (count at CTRL+0x10, pointer at CTRL+0x14) goes to `out+0x10`
    /// and `out+0x14`.
    pub(crate) fn oc425_pre_read_fields(c: &mut Cpu) {
        let out = c.g[A1][0] as u32;
        let count = c.bus.read32(OC425_CTRL + 0x10);
        let events = c.bus.read32(OC425_CTRL + 0x14);
        c.bus.write32(out + 0x10, count);
        c.bus.write32(out + 0x14, events);
    }

    /// `SpatialKey_FromAABB(out, box)`: the fixture's key signs (CTRL+4, +8,
    /// +0xc) go to `out+4`, `out+8` and `out+0xc`.
    pub(crate) fn oc425_pre_key(c: &mut Cpu) {
        let out = c.g[A0][0] as u32;
        for k in 1..4 {
            let w = c.bus.read32(OC425_CTRL + 4 * k);
            c.bus.write32(out + 4 * k, w);
        }
    }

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
            pub(crate) fn oc425_install() {
                $(
                    fakes::hook(
                        std::ptr::addr_of_mut!(ee::$shard::$slot),
                        $fake,
                        fakes::prev_cell($fake),
                    );
                )*
            }
        };
    }

    oc425_fakes! {
        fake_ea_mem_alloc_named = s10::OVERRIDE_00317D70 / f_00317d70__generated @ 0x0031_7d70;
        fake_memset = s15::OVERRIDE_00416210 / f_00416210__generated @ 0x0041_6210;
        fake_strcmp = s15::OVERRIDE_004165A8 / f_004165a8__generated @ 0x0041_65a8;
        fake_strcpy = s15::OVERRIDE_004166F4 / f_004166f4__generated @ 0x0041_66f4;
        fake_qsort = s15::OVERRIDE_00418EF8 / f_00418ef8__generated @ 0x0041_8ef8;
        fake_section_man_queue_section = s05::OVERRIDE_0022E298 / f_0022e298__generated @ 0x0022_e298;
        fake_world_cache_activate_section = s13::OVERRIDE_003A99D8 / f_003a99d8__generated @ 0x003a_99d8;
        fake_cmd_queue_is_empty = s07::OVERRIDE_00283DA0 / f_00283da0__generated @ 0x0028_3da0;
        fake_cmd_queue_at = s07::OVERRIDE_00283D70 / f_00283d70__generated @ 0x0028_3d70;
        fake_cmd_queue_pop = s07::OVERRIDE_00283DC0 / f_00283dc0__generated @ 0x0028_3dc0;
        fake_script_list_is_movie_entry = s07::OVERRIDE_00277DD8 / f_00277dd8__generated @ 0x0027_7dd8;
        fake_script_movie_get_id = s07::OVERRIDE_00283BB8 / f_00283bb8__generated @ 0x0028_3bb8;
        fake_script_movie_stop = s07::OVERRIDE_00283818 / f_00283818__generated @ 0x0028_3818;
        fake_audio_system_get_instance = s07::OVERRIDE_0028B180 / f_0028b180__generated @ 0x0028_b180;
        fake_anim_controller_play_anim = s10::OVERRIDE_003128E8 / f_003128e8__generated @ 0x0031_28e8;
        fake_script_rider_read_fields = s07::OVERRIDE_0027C9B0 / f_0027c9b0__generated @ 0x0027_c9b0, pre oc425_pre_read_fields;
        fake_audio_rider_speech2 = s08::OVERRIDE_002A1B58 / f_002a1b58__generated @ 0x002a_1b58;
        fake_audio_rider_speech01 = s08::OVERRIDE_002A1B88 / f_002a1b88__generated @ 0x002a_1b88;
        fake_ea_mem_copy = s14::OVERRIDE_003E6574 / f_003e6574__generated @ 0x003e_6574;
        fake_world_get_instances_man = s09::OVERRIDE_002D1CE0 / f_002d1ce0__generated @ 0x002d_1ce0;
        fake_serialize_read_u32 = s09::OVERRIDE_002D2510 / f_002d2510__generated @ 0x002d_2510;
        fake_str_hash = s10::OVERRIDE_00317670 / f_00317670__generated @ 0x0031_7670;
        fake_ui_state_find_state = s13::OVERRIDE_0039F9D8 / f_0039f9d8__generated @ 0x0039_f9d8;
        fake_script_play_instance = s07::OVERRIDE_00279720 / f_00279720__generated @ 0x0027_9720;
        fake_game_module_get_transition_man = s06::OVERRIDE_00230698 / f_00230698__generated @ 0x0023_0698;
        fake_transition_man_stop = s09::OVERRIDE_002E4578 / f_002e4578__generated @ 0x002e_4578;
        fake_script_get_process_in_seq = s07::OVERRIDE_00282BF0 / f_00282bf0__generated @ 0x0028_2bf0;
        fake_transition_man_start_captured = s09::OVERRIDE_002E4540 / f_002e4540__generated @ 0x002e_4540;
        fake_script_pause_process = s07::OVERRIDE_002826D8 / f_002826d8__generated @ 0x0028_26d8;
        fake_cutscene_start_in = s09::OVERRIDE_002EA6B8 / f_002ea6b8__generated @ 0x002e_a6b8;
        fake_cutscene_force_on = s09::OVERRIDE_002EA860 / f_002ea860__generated @ 0x002e_a860;
        fake_script_movie_update = s07::OVERRIDE_00283AA0 / f_00283aa0__generated @ 0x0028_3aa0;
        fake_transition_alloc_data = s09::OVERRIDE_002E4CE8 / f_002e4ce8__generated @ 0x002e_4ce8;
        fake_transition_wipe_ctor = s09::OVERRIDE_002EBBA8 / f_002ebba8__generated @ 0x002e_bba8;
        fake_transition_random2_ctor = s09::OVERRIDE_002EBE20 / f_002ebe20__generated @ 0x002e_be20;
        fake_transition_effect_ctor = s09::OVERRIDE_002E4D70 / f_002e4d70__generated @ 0x002e_4d70;
        fake_script_list_poll_loading = s07::OVERRIDE_00277778 / f_00277778__generated @ 0x0027_7778;
        fake_rider_get_character = s00::OVERRIDE_00123128 / f_00123128__generated @ 0x0012_3128;
        fake_script_obj_cam_set_binding = s07::OVERRIDE_0027D688 / f_0027d688__generated @ 0x0027_d688;
        fake_world_get_nash = s09::OVERRIDE_002D1BE0 / f_002d1be0__generated @ 0x002d_1be0;
        fake_world_get_instance = s09::OVERRIDE_002D1BD8 / f_002d1bd8__generated @ 0x002d_1bd8;
        fake_spatial_key_from_aabb = s10::OVERRIDE_00328F28 / f_00328f28__generated @ 0x0032_8f28, pre oc425_pre_key;
        fake_spatial_hash_remove = s10::OVERRIDE_003284B8 / f_003284b8__generated @ 0x0032_84b8;
        fake_spatial_hash_insert = s10::OVERRIDE_00328C20 / f_00328c20__generated @ 0x0032_8c20;
        fake_builtin_delete = s10::OVERRIDE_00317E50 / f_00317e50__generated @ 0x0031_7e50;
        fake_rail_list_unlink = s11::OVERRIDE_0035B6D0 / f_0035b6d0__generated @ 0x0035_b6d0;
        fake_coll_segment_ctor = s11::OVERRIDE_0032E100 / f_0032e100__generated @ 0x0032_e100;
        fake_cell_collide_column = s11::OVERRIDE_0033DBE8 / f_0033dbe8__generated @ 0x0033_dbe8, pre oc425_pre_collide;
        // ==== FAKES ====
    }

    /// `Nash_ProbeVertical`'s hit collector: `Cell_CollideColumnRecursive(...,
    /// query, ...)` appends 0..1 hit records (point and normal vectors, the two
    /// object pointers at +0x50/+0x54) to the query's hit list and count,
    /// with z values taken from a small set so that ties happen.
    pub(crate) fn oc425_pre_collide(c: &mut Cpu) {
        let n = c.bus.read32(fakes::LOG_COUNT);
        let h = fakes::mix((c.bus.read32(OC425_CTRL + 0x10) as u64) << 8 ^ n as u64);
        if h & 3 == 0 {
            return;
        }
        let query = c.g[A1][0] as u32;
        let hits = c.bus.read32(query + 4);
        let count_ptr = c.bus.read32(query + 0xc);
        let count = c.bus.read32(count_ptr);
        if count >= 8 {
            return;
        }
        let rec = hits + 0x80 * count;
        let z = [-1.0f32, 0.0, 0.0, 1.0, 2.0][((h >> 8) % 5) as usize];
        let base = f32::from_bits(c.bus.read32(OC425_CTRL + 0x14));
        let obj_a = DATA + 0x2400 + 0x40 * ((h >> 16) % 4) as u32;
        let obj_b = DATA + 0x2500 + 0x40 * ((h >> 20) % 4) as u32;
        for (i, v) in [3.0f32, 4.0, base + z, 1.0, 0.0, 1.0, 0.0, 0.0]
            .into_iter()
            .enumerate()
        {
            c.bus.write32(rec + 4 * i as u32, v.to_bits());
        }
        c.bus
            .write32(rec + 0x50, if h >> 24 & 1 == 0 { 0 } else { obj_a });
        c.bus.write32(rec + 0x54, obj_b);
        c.bus.write32(count_ptr, count + 1);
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
