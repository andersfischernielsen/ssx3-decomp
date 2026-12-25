//! `src/lib/`.

use ssx3_ee_rt::funcs::GuestFn;

pub mod eafile;
pub mod libc;
pub mod mutex;
pub mod sifrpc;
pub mod sndlink;

/// Every replacement in this directory.
pub fn overrides() -> Vec<(u32, GuestFn, &'static str)> {
    let mut v = Vec::new();
    v.extend_from_slice(eafile::OVERRIDES);
    v.extend_from_slice(libc::OVERRIDES);
    v
}
