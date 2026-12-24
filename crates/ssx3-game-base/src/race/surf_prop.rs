//! `cSurfPropCache`, the rider's surface settings (0xd10 bytes, `Rider::surf_prop_cache`): one
//! `tSurfData` row per surface type.
//!
//! The declaration below is generated from the reference header (`tools/gen_guest_struct.py
//! tools/guest_specs/surf_prop.json`; regenerate it, do not edit it by hand). It is `partial`: it
//! owns its named fields only; the bytes the reference does not name (`unk_*`) stay guest.
//!
//! Accessors go through [`read_surf_prop`] and [`with_surf_prop`]: the typed object when one lives at the
//! address, else a value loaded from the block for that access (and written straight back).

use ssx3_ee_rt::Cpu;

ssx3_ee_rt::guest_record! {
    /// `tSurfData`.
    pub struct SurfData: 0xb0 {
        0x000 =>
            /// `Gravity` [O]
            pub gravity: f32,
        0x004 =>
            /// `TerminalVelocity` [O]
            pub terminal_velocity: f32,
        0x008 =>
            /// `Dig` [O]
            pub dig: f32,
        0x00c =>
            /// `MaxLeanAngle` [O]
            pub max_lean_angle: f32,
        0x010 =>
            /// `AirHeight` [O]
            pub air_height: f32,
        0x014 =>
            /// `PowderDepth1G` [O]
            pub powder_depth1_g: f32,
        0x018 =>
            /// `PowderDepth3G` [O]
            pub powder_depth3_g: f32,
        0x01c =>
            /// `PowderDamping` [O]
            pub powder_damping: f32,
        0x020 =>
            /// `AutoBoostSpeed` [O]
            pub auto_boost_speed: f32,
        0x024 =>
            /// `AutoBoostFactor` [O]
            pub auto_boost_factor: f32,
        0x028 =>
            /// `SlopeFactorHeadMult` [O]
            pub slope_factor_head_mult: f32,
        0x02c =>
            /// `BackTurnHeadMult` [O]
            pub back_turn_head_mult: f32,
        0x030 =>
            /// `TurnKickFlare` [O]
            pub turn_kick_flare: f32,
        0x034 =>
            /// `TurnHeadAdjustRate` [O]
            pub turn_head_adjust_rate: f32,
        0x038 =>
            /// `TurnAdjustRate` [O]
            pub turn_adjust_rate: f32,
        0x03c =>
            /// `LandingHardness` [O]
            pub landing_hardness: f32,
        0x040 =>
            /// `MaxLandingPenetrationVel` [O]
            pub max_landing_penetration_vel: f32,
        0x044 =>
            /// `IsResetSurface` [O] bool
            pub is_reset_surface: i32,
        0x048 =>
            /// `WakeAlpha` [O]
            pub wake_alpha: f32,
        0x04c =>
            /// `WakeSpeed` [O]
            pub wake_speed: f32,
        0x050 =>
            /// `CloudySprayActive` [O]
            pub cloudy_spray_active: i32,
        0x054 =>
            /// `CloudySprayMaxHeight` [O]
            pub cloudy_spray_max_height: f32,
        0x058 =>
            /// `ParticleSnowTrailActive` [O]
            pub particle_snow_trail_active: i32,
        0x05c =>
            /// `SnowBuildupAmount` [O]
            pub snow_buildup_amount: f32,
        0x060 =>
            /// `ImpactActive` [O]
            pub impact_active: i32,
        0x064 =>
            /// `ImpactLarge` [O]
            pub impact_large: i32,
        0x068 =>
            /// `ImpactMultiplier` [O]
            pub impact_multiplier: f32,
        0x06c =>
            /// `RockSprayChance` [O]
            pub rock_spray_chance: f32,
        0x070 =>
            /// `SmallChunkySprayChanceScale` [O]
            pub small_chunky_spray_chance_scale: f32,
        0x074 =>
            /// `LargeChunkySprayChanceScale` [O]
            pub large_chunky_spray_chance_scale: f32,
        0x078 =>
            /// `ChunksUseWakeVelocity` [O]
            pub chunks_use_wake_velocity: i32,
        0x07c =>
            /// `MinChunkWakeVelocityMult` [O]
            pub min_chunk_wake_velocity_mult: f32,
        0x080 =>
            /// `MaxChunkWakeVelocityMult` [O]
            pub max_chunk_wake_velocity_mult: f32,
        0x084 =>
            /// `HasVeryTightTurnWake` [O]
            pub has_very_tight_turn_wake: i32,
        0x088 =>
            /// `GrindingParticles` [O]
            pub grinding_particles: i32,
        0x08c =>
            /// `GrindingSparks` [O]
            pub grinding_sparks: i32,
        0x090 =>
            /// `SlipFriction` [O] t2Vector SlipFriction[4] (float[2] each, like fe/heartbeat.h, until a
            pub slip_friction: [[f32; 2]; 4],
    }
}

ssx3_ee_rt::guest_struct! {
    /// `cSurfPropCache` (0xd10 bytes): the rider's surface settings, one row per surface type (`Rider::surf_prop_cache`).
    pub struct SurfPropCache: 0xd10 {
        0x000 =>
            /// `SurfData` [O]; [P] getSurfData's "type < eST_Num"; [R] 19 rows of 0xB0; [U] indexed by
            pub surf_data: [SurfData; 19],
    }
    partial: true
}

/// Read the `SurfPropCache` at `at`.
pub fn read_surf_prop<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&SurfPropCache) -> R) -> R {
    c.read_object::<SurfPropCache, R>(at, f)
}

/// Change the `SurfPropCache` at `at`.
pub fn with_surf_prop<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&mut SurfPropCache) -> R) -> R {
    c.with_view::<SurfPropCache, R>(at, f)
}

#[cfg(test)]
mod tests {
    #[test]
    fn layout() {
        super::SurfPropCache::check_layout();
        assert_eq!(super::SurfPropCache::SIZE, 0xd10);
    }
}
