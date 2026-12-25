//! `cAirPredictor`, the rider's flight simulation (0xb0 bytes, `Rider::air_predictor`): where the
//! rider will land, simulated ahead of it in 1/60 s steps.
//!
//! The declaration below is generated from the reference header (`tools/gen_guest_struct.py
//! tools/guest_specs/air_predictor.json`; regenerate it, do not edit it by hand). It is `partial`: it
//! owns its named fields only; the bytes the reference does not name (`unk_*`) stay guest.
//!
//! Accessors go through [`read_air_predictor`] and [`with_air_predictor`]: the typed object when one lives at the
//! address, else a value loaded from the block for that access (and written straight back).

use ssx3_ee_rt::Cpu;

ssx3_ee_rt::guest_struct! {
    /// `cAirPredictor` (0xb0 bytes): the rider's flight simulation (`Rider::air_predictor`).
    pub struct AirPredictor: 0xb0 {
        0x000 =>
            /// `GuessLandPosition` [O]; [U] simStep stores the hit point (sq); updateFlightPath stores t4vect_Origin
            pub guess_land_position: [f32; 4],
        0x010 =>
            /// `GuessLandVelocity` [O]; [R] reset: t4vect_Zero; [U] simStep (sq); handplantcontrol reads it
            pub guess_land_velocity: [f32; 4],
        0x020 =>
            /// `GuessLandNormal` [O]; [R] reset: t4vect_ZAxis; [U] simStep (sq); handplantcontrol aligns the rider to it
            pub guess_land_normal: [f32; 4],
        0x030 =>
            /// `GuessLandPatchRID` [O] tResourceID; [R] ctor and reset store -1; [U] simStep stores the hit patch
            pub guess_land_patch_rid: u32,
        0x034 =>
            /// `GuessLandPatchUV` [O] t2Vector; [R] reset copies 8 bytes from t2vect_Zero (sdl/sdr); [U] simStep
            pub guess_land_patch_uv: [f32; 2],
        0x040 =>
            /// `GuessApexPos` [O]; [U] simStep stores the sim position while the height keeps rising
            pub guess_apex_pos: [f32; 4],
        0x050 =>
            /// `CurSimPos` [O]; [U] initLaunch = launchPos; simStep steps it (&+0x50 to simOneTick, lq/sq, lwc1 .z)
            pub cur_sim_pos: [f32; 4],
        0x060 =>
            /// `CurSimVel` [O]; [U] initLaunch = launchVel; simStep steps it
            pub cur_sim_vel: [f32; 4],
        0x070 =>
            /// `PrevTickPos` [O]; [U] initLaunch = launchPos; updateFlightPath steps it in 1/60 s ticks
            pub prev_tick_pos: [f32; 4],
        0x080 =>
            /// `PrevTickVel` [O]; [U] initLaunch = launchVel; updateFlightPath steps it
            pub prev_tick_vel: [f32; 4],
        0x090 =>
            /// `GuessLandSurface` [O] eSurfaceType; [R] reset -1; [U] simStep stores the hit surface;
            pub guess_land_surface: i32,
        0x094 =>
            /// `SurfaceFlags` [O]; [U] simStep (sh)
            pub surface_flags: i16,
        0x098 =>
            /// `TotalAirTime` [O]; [R] reset 0; [U] simStep advances it, initLaunch = CurAirTime, land zeroes it;
            pub total_air_time: f32,
        0x09c =>
            /// `ApexTime` [O]; [R] reset 0; [U] simStep records the apex time; camera/camera.cpp reads
            pub apex_time: f32,
        0x0a0 =>
            /// `CurAirTime` [O]; [R] reset 0; [U] updateFlightPath advances it by dt
            pub cur_air_time: f32,
        0x0a4 =>
            /// `PrevTickTime` [O]; [R] reset 0; [U] updateFlightPath counts the 1/60 s ticks done
            pub prev_tick_time: f32,
        0x0a8 =>
            /// `TerminalVel` [O]; [U] startLaunchIntoAir stores its terminalVel argument; simStep / simOneTick read it
            pub terminal_vel: f32,
        0x0ac =>
            /// `SimState` [O] eSimState (0 simulating, 1 landed, 2 no landing yet, 3 gave up); [R] reset 0;
            pub sim_state: i32,
    }
    partial: true
}

/// Read the `AirPredictor` at `at`.
pub fn read_air_predictor<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&AirPredictor) -> R) -> R {
    c.read_object::<AirPredictor, R>(at, f)
}

/// Change the `AirPredictor` at `at`.
pub fn with_air_predictor<R>(c: &mut Cpu, at: u32, f: impl FnOnce(&mut AirPredictor) -> R) -> R {
    c.with_view::<AirPredictor, R>(at, f)
}

#[cfg(test)]
mod tests {
    #[test]
    fn layout() {
        super::AirPredictor::check_layout();
        assert_eq!(super::AirPredictor::SIZE, 0xb0);
    }
}
