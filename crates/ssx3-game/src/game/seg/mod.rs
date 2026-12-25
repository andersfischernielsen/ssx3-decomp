//! `src/seg/`.

use ssx3_ee_rt::funcs::GuestFn;

pub mod seg_1fbe38;
pub mod seg_325220;

/// Every replacement in this directory.
pub fn overrides() -> Vec<(u32, GuestFn, &'static str)> {
    let mut v = Vec::new();
    v.extend_from_slice(seg_1fbe38::OVERRIDES);
    v.extend_from_slice(seg_325220::OVERRIDES);
    v
}
