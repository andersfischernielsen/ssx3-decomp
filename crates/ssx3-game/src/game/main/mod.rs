//! `src/main/`.

use ssx3_ee_rt::funcs::GuestFn;

pub mod bootloadjob;
pub mod debugmenu;
pub mod gameload;
pub mod gameloadjob;

/// Every replacement in this directory.
pub fn overrides() -> Vec<(u32, GuestFn, &'static str)> {
    let mut v = Vec::new();
    v.extend_from_slice(debugmenu::OVERRIDES);
    v.extend_from_slice(gameload::OVERRIDES);
    v
}
