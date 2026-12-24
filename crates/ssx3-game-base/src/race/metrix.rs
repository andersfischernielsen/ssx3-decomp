//! `cRiderMetrix`, the rider's trick scoring (0x1cc bytes, `Rider::metrix`): the trick under
//! way, its points and the race totals.
//!
//! The declaration below is generated from the reference header (`tools/gen_guest_struct.py
//! tools/guest_specs/metrix.json`; regenerate it, do not edit it by hand). It is `partial`: it
//! owns its named fields only; the bytes the reference does not name (`unk_*`) stay guest.
//!
//! Accessors go through [`read_metrix`] and [`with_metrix`]: the typed object when one lives at the
//! address, else a value loaded from the block for that access (and written straight back).

use ssx3_ee_rt::Cpu;

ssx3_ee_rt::guest_record! {
    /// `tTrickNameDef`.
    pub struct TrickNameDef: 0x8 {
    }
}

ssx3_ee_rt::guest_record! {
    /// `tRiderStats`.
    pub struct RiderStats: 0xac {
        0x000 =>
            /// `SpinDegs` [O]; [U] earnNameAndPoints adds the trick's spin
            pub spin_degs: i32,
        0x004 =>
            /// `FlipDegs` [O]
            pub flip_degs: i32,
        0x008 =>
            /// `NumGrabs` [O]
            pub num_grabs: i32,
        0x00c =>
            /// `NumHandplants` [O]
            pub num_handplants: i32,
        0x010 =>
            /// `NumRails` [O]
            pub num_rails: i32,
        0x014 =>
            /// `NumTricksLanded` [O]
            pub num_tricks_landed: i32,
        0x018 =>
            /// `NumUberTricks` [O]
            pub num_uber_tricks: i32,
        0x01c =>
            /// `NumSuperUberTricks` [O]
            pub num_super_uber_tricks: i32,
        0x020 =>
            /// `NumUberGrindTricks` [O]
            pub num_uber_grind_tricks: i32,
        0x024 =>
            /// `NumResets` [O]; [U] evReset counts
            pub num_resets: i32,
        0x028 =>
            /// `NumWipeouts` [O]; [U] evWipeout counts
            pub num_wipeouts: i32,
        0x02c =>
            /// `NumFrags` [O]
            pub num_frags: i32,
        0x030 =>
            /// `NumDeaths` [O]; [U] evWipeout
            pub num_deaths: i32,
        0x034 =>
            /// `NumMultipliers` [O]
            pub num_multipliers: i32,
        0x038 =>
            /// `NumComboChainLinks` [O]
            pub num_combo_chain_links: i32,
        0x03c =>
            /// `NumPerfectLandingBonus` [O]
            pub num_perfect_landing_bonus: i32,
        0x040 =>
            /// `NumLastSecondLandingBonus` [O]
            pub num_last_second_landing_bonus: i32,
        0x044 =>
            /// `AirTime` [O]
            pub air_time: f32,
        0x048 =>
            /// `GrabTime` [O]
            pub grab_time: f32,
        0x04c =>
            /// `RailDist` [O]
            pub rail_dist: f32,
        0x050 =>
            /// `BiggestAirTime` [O]
            pub biggest_air_time: f32,
        0x054 =>
            /// `BiggestGrabTime` [O]
            pub biggest_grab_time: f32,
        0x058 =>
            /// `BiggestRailDist` [O]
            pub biggest_rail_dist: f32,
        0x05c =>
            /// `BiggestHandplantTime` [O]
            pub biggest_handplant_time: f32,
        0x060 =>
            /// `MaxSpeedCPS` [O]
            pub max_speed_cps: f32,
        0x064 =>
            /// `MaxAvgSpeedCPS` [O]
            pub max_avg_speed_cps: f32,
        0x068 =>
            /// `SumSpeedCPS` [O]
            pub sum_speed_cps: f32,
        0x06c =>
            /// `SumTick` [O]
            pub sum_tick: f32,
        0x070 =>
            /// `TricksAtLevel` [O]
            pub tricks_at_level: [i32; 6],
        0x088 =>
            /// `LongestCombo` [O]
            pub longest_combo: i32,
        0x08c =>
            /// `BestComboPoints` [O]
            pub best_combo_points: i32,
        0x090 =>
            /// `BestTrickPoints` [O]; [U] earnNameAndPoints keeps the best
            pub best_trick_points: i32,
        0x094 =>
            /// `BestTrick` [O] (8 bytes in retail); [U] stored with BestTrickPoints
            pub best_trick: TrickNameDef,
        0x09c =>
            /// `TotalPoints` [O]; [U] evAddPoints
            pub total_points: i32,
        0x0a0 =>
            /// `TotalStylePoints` [O]
            pub total_style_points: i32,
        0x0a4 =>
            /// `TotalPointsLostToWipeouts` [O]; [U] evWipeout
            pub total_points_lost_to_wipeouts: i32,
        0x0a8 =>
            /// `TotalPointsLostToResets` [O]; [U] evReset
            pub total_points_lost_to_resets: i32,
    }
}

ssx3_ee_rt::guest_struct! {
    /// `cRiderMetrix` (0x1cc bytes): the rider's trick scoring (`Rider::metrix`).
    pub struct RiderMetrix: 0x1cc {
        0x000 =>
            /// `InitTrickIsFakie` [O] (bool there)
            pub init_trick_is_fakie: i32,
        0x004 =>
            /// `InitTrickIsPipe` [O] (bool there)
            pub init_trick_is_pipe: i32,
        0x008 =>
            /// `InitTrickIsLateSpin` [O] (bool there); [U] evLateSpin
            pub init_trick_is_late_spin: i32,
        0x00c =>
            /// `InitTrickRailslideMode` [O]
            pub init_trick_railslide_mode: i32,
        0x010 =>
            /// `InitTrickPressMode` [O]
            pub init_trick_press_mode: i32,
        0x014 =>
            /// `CurTrickPower` [O]; [U] earnName / earnNameAndPoints
            pub cur_trick_power: f32,
        0x018 =>
            /// `CurTrickPointMult` [O]; [U] getCurTrickPointsWithMult
            pub cur_trick_point_mult: f32,
        0x01c =>
            /// `CurTrickStylePower` [O]; [U] getCurTrickStyleSubPoints
            pub cur_trick_style_power: f32,
        0x020 =>
            /// `CurTrickRailslideMode` [O]
            pub cur_trick_railslide_mode: i32,
        0x024 =>
            /// `CurTrickRailslideDist` [O]
            pub cur_trick_railslide_dist: f32,
        0x028 =>
            /// `CurTrickPressMode` [O]
            pub cur_trick_press_mode: i32,
        0x02c =>
            /// `CurTrickPressSec` [O]
            pub cur_trick_press_sec: f32,
        0x030 =>
            /// `CurTrickAirSec` [O]
            pub cur_trick_air_sec: f32,
        0x034 =>
            /// `CurTrickSpinAng` [O]; [U] evLateSpin
            pub cur_trick_spin_ang: f32,
        0x038 =>
            /// `CurTrickFlipAng` [O]; [U] evFlip
            pub cur_trick_flip_ang: f32,
        0x03c =>
            /// `CurGrabPowerPerTick` [O]
            pub cur_grab_power_per_tick: f32,
        0x040 =>
            /// `CurGrabHoldSec` [O]
            pub cur_grab_hold_sec: f32,
        0x044 =>
            /// `CurTrickTotalGrabHoldSec` [O]
            pub cur_trick_total_grab_hold_sec: f32,
        0x048 =>
            /// `CurTrickMaxGrabHoldSec` [O]
            pub cur_trick_max_grab_hold_sec: f32,
        0x04c =>
            /// `CurTrickNumGrabs` [O]
            pub cur_trick_num_grabs: i32,
        0x050 =>
            /// `CurTrickNumTweaks` [O]
            pub cur_trick_num_tweaks: i32,
        0x054 =>
            /// `CurTrickNumUbers` [O]; [U] evUberGrindEnd
            pub cur_trick_num_ubers: i32,
        0x058 =>
            /// `CurTrickNumSuperUbers` [O]
            pub cur_trick_num_super_ubers: i32,
        0x05c =>
            /// `CurTrickIsUber` [O] (bool there)
            pub cur_trick_is_uber: i32,
        0x060 =>
            /// `CurTrickGrabList` [O] eTrickNameGrab[3]
            pub cur_trick_grab_list: [i32; 3],
        0x06c =>
            /// `CurTrickUberGrindHoldSec` [O]
            pub cur_trick_uber_grind_hold_sec: f32,
        0x070 =>
            /// `CurTrickUberGrind` [O] eTrickNameUberGrind; [U] evTakeoff clears it
            pub cur_trick_uber_grind: i32,
        0x074 =>
            /// `CurTrickNumUberGrinds` [O]; [U] evUberGrindEnd
            pub cur_trick_num_uber_grinds: i32,
        0x078 =>
            /// `CurTrickHandplantHoldSec` [O]; [U] evHandplantStart
            pub cur_trick_handplant_hold_sec: f32,
        0x07c =>
            /// `CurTrickHandplant` [O] eTrickNameHandplant; [U] evHandplantStart
            pub cur_trick_handplant: i32,
        0x080 =>
            /// `CurTrickNumHandplants` [O]; [U] evHandplantEnd
            pub cur_trick_num_handplants: i32,
        0x084 =>
            /// `CurTrickBonusPoints` [O]
            pub cur_trick_bonus_points: i32,
        0x088 =>
            /// `CurTrickBigAirBonusLevel` [O]
            pub cur_trick_big_air_bonus_level: i32,
        0x08c =>
            /// `CurTrickLongGrabBonusLevel` [O]
            pub cur_trick_long_grab_bonus_level: i32,
        0x090 =>
            /// `CurTrickLongPressBonusLevel` [O]
            pub cur_trick_long_press_bonus_level: i32,
        0x094 =>
            /// `CurTrickLongPlantBonusLevel` [O]
            pub cur_trick_long_plant_bonus_level: i32,
        0x098 =>
            /// `CurTrickLongRailBonusLevel` [O]
            pub cur_trick_long_rail_bonus_level: i32,
        0x09c =>
            /// `NumCombos` [O]; [U] resetComboChain
            pub num_combos: i32,
        0x0a0 =>
            /// `ComboPoints` [O]; [U] resetComboChain, losePoints
            pub combo_points: i32,
        0x0a4 =>
            /// `ComboResetDelay` [O]; [U] delayComboChainReset, cancelComboChainReset
            pub combo_reset_delay: f32,
        0x0a8 =>
            /// `TrickHistory` [O] (8 bytes each in retail)
            pub trick_history: [TrickNameDef; 10],
        0x0f8 =>
            /// `TrickHistoryPtr` [O]
            pub trick_history_ptr: i32,
        0x0fc =>
            /// `Totals` [O]
            pub totals: RiderStats,
        0x1a8 =>
            /// `CurAvgSpeedCPS` [O]
            pub cur_avg_speed_cps: f32,
        0x1ac =>
            /// `Rider` [O]; [R] ctor = 0, linkToRider stores the rider
            pub rider: u32,
        0x1b0 =>
            /// `HUDfx` [O]; [R] ctor = 0; linkToRider allocates 44 (0x9C each, "cHUDFX")
            pub hu_dfx: u32,
        0x1b4 =>
            /// `NumHUDfx` [O]; [R] ctor = 0, linkToRider = 44
            pub num_hu_dfx: i32,
        0x1b8 =>
            /// `ActiveFXListCache` [O]
            pub active_fx_list_cache: [u32; 2],
        0x1c0 =>
            /// `IsActiveFXListCacheInvalid` [O] (bool there)
            pub is_active_fx_list_cache_invalid: i32,
        0x1c4 =>
            /// `mPointsMultiplier` [O]; [R] ctor = 1.0; [U] evAddPoints, getCurTrickPoints
            pub points_multiplier: f32,
        0x1c8 =>
            /// `mPointsTotalInitial` [O]; [R] ctor = 0; [U] setInitialPointsTotal
            pub points_total_initial: i32,
    }
    partial: true
}

/// Read the `RiderMetrix` at `at`.
pub fn read_metrix<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&RiderMetrix) -> R) -> R {
    c.read_object::<RiderMetrix, R>(at, f)
}

/// Change the `RiderMetrix` at `at`.
pub fn with_metrix<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&mut RiderMetrix) -> R) -> R {
    c.with_view::<RiderMetrix, R>(at, f)
}

#[cfg(test)]
mod tests {
    #[test]
    fn layout() {
        super::RiderMetrix::check_layout();
        assert_eq!(super::RiderMetrix::SIZE, 0x1cc);
    }
}
