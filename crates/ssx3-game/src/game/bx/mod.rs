//! `src/bx/`.

use ssx3_ee_rt::funcs::GuestFn;

pub mod appmain;
pub mod appman;
pub mod bigfile;
pub mod blockman;
pub mod bxrandom;
pub mod bxstring;
pub mod bxstringctor;
pub mod cubicspline;
pub mod execman;
pub mod handlers;
pub mod loopjobs;
#[allow(unreachable_code, unused_assignments, unused_mut, unused_variables)]
pub mod mainjob;
pub mod memblockman;
pub mod ps2main;
pub mod seg_1ba100;

/// Every replacement in this directory.
pub fn overrides() -> Vec<(u32, GuestFn, &'static str)> {
    let mut v = Vec::new();
    v.extend_from_slice(appman::OVERRIDES);
    v.extend_from_slice(bigfile::OVERRIDES);
    v.extend_from_slice(blockman::OVERRIDES);
    v.extend_from_slice(bxrandom::OVERRIDES);
    v.extend_from_slice(bxstring::OVERRIDES);
    v.extend_from_slice(bxstringctor::OVERRIDES);
    v.extend_from_slice(cubicspline::OVERRIDES);
    v.extend_from_slice(execman::OVERRIDES);
    v.extend_from_slice(memblockman::OVERRIDES);
    v.extend_from_slice(ps2main::OVERRIDES);
    v.extend_from_slice(seg_1ba100::OVERRIDES);
    v
}
