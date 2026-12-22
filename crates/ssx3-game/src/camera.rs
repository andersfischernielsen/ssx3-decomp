//! Views of the chase camera's algorithm and controller, used by [`crate::chase`].
//! The replacements this module had are typed functions in `ssx3-game-camera`.

use crate::guest::Addr;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this package: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// `ChaseCameraAlgorithm` (0x390+ bytes).
#[derive(Clone, Copy, Debug)]
pub struct ChaseCameraAlgorithm(pub Addr);

impl ChaseCameraAlgorithm {
    /// Look-at point (vec4).
    pub fn look_at(self) -> Addr {
        self.0.off(0x20)
    }
    /// `RiderCameraTarget*` (`RiderCameraAlgorithm` and subclasses).
    pub fn target(self) -> Addr {
        self.0.off(0x30)
    }
}

/// `ChaseCamController` (0x44 bytes).
#[derive(Clone, Copy, Debug)]
pub struct ChaseCamController(pub Addr);

impl ChaseCamController {
    /// Algorithm id to restore after an override (i32).
    pub fn restore_algorithm(self) -> Addr {
        self.0.off(0x24)
    }
    /// Second copy of an algorithm id (i32, meaning unclear).
    pub fn algorithm_0x28(self) -> Addr {
        self.0.off(0x28)
    }
    /// Flags: bit 0 override active, bit 1 script camera, bit 2 spoke mode.
    pub fn flags(self) -> Addr {
        self.0.off(0x30)
    }
    /// Blend rate of the pending override (f32).
    pub fn override_blend_rate(self) -> Addr {
        self.0.off(0x34)
    }
    /// Spoke mode (i32).
    pub fn spoke_mode(self) -> Addr {
        self.0.off(0x3c)
    }
}
