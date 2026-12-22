//! Rider (`docs/investigation/structs/rider.md`).

use crate::guest::Addr;

/// A rider object (`RiderBase`; the fields used here sit in its first 0x200
/// bytes).
#[derive(Clone, Copy, Debug)]
pub struct Rider(pub Addr);

impl Rider {
    /// World position (x, y, z; w unused).
    pub fn position(self) -> Addr {
        self.0.off(0x110)
    }
    /// Orientation quaternion (x, y, z, w).
    pub fn rotation(self) -> Addr {
        self.0.off(0x120)
    }
    /// World matrix: three basis rows and the translation row.
    pub fn world_matrix(self) -> Addr {
        self.0.off(0x1a0)
    }
}
