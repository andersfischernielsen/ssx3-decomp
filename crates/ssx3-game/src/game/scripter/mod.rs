//! `src/scripter/`.

use ssx3_ee_rt::funcs::GuestFn;

pub mod scanimmgr;
pub mod scsndmgr;
pub mod ssxscriptengine;

/// Every replacement in this directory.
pub fn overrides() -> Vec<(u32, GuestFn, &'static str)> {
    let mut v = Vec::new();
    v.extend_from_slice(scanimmgr::OVERRIDES);
    v.extend_from_slice(scsndmgr::OVERRIDES);
    v.extend_from_slice(ssxscriptengine::OVERRIDES);
    v
}
