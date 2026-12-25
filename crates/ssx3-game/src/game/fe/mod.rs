//! `src/fe/`.

use ssx3_ee_rt::funcs::GuestFn;

pub mod debugfe;
pub mod lui_patch;
pub mod ovstatereplay;
pub mod pluginmenu;
pub mod pluginpic;

/// Every replacement in this directory.
pub fn overrides() -> Vec<(u32, GuestFn, &'static str)> {
    let mut v = Vec::new();
    v.extend_from_slice(debugfe::OVERRIDES);
    v.extend_from_slice(ovstatereplay::OVERRIDES);
    v
}
