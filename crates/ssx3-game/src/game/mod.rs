//! The hand-written replacements, laid out like the matching C++
//! decompilation's `src/` tree (one module per `.cpp` unit;
//! `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

pub mod ai;
pub mod bx;
pub mod camera;
pub mod fe;
pub mod hashvalue;
pub mod lib;
pub mod main;
pub mod misc;
pub mod seg;
pub mod ui;

/// Every replacement in this directory.
pub fn overrides() -> Vec<(u32, GuestFn, &'static str)> {
    let mut v = Vec::new();
    v.extend(ai::overrides());
    v.extend(camera::overrides());
    v.extend(fe::overrides());
    v.extend(lib::overrides());
    v.extend(seg::overrides());
    v.extend(ui::overrides());
    v.extend_from_slice(hashvalue::OVERRIDES);
    v.extend_from_slice(misc::OVERRIDES);
    v
}
