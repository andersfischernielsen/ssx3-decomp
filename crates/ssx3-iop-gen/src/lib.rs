//! The recompiled IOP sound modules: `generated/iop/modules/src/lib.rs` (made
//! by `recomp-ee` from your disc, not in git), copied in by `build.rs`; an
//! empty registry when it is missing.
#![allow(
    unused_mut,
    unused_variables,
    unreachable_code,
    unused_assignments,
    clippy::all
)]

include!(concat!(env!("OUT_DIR"), "/generated.rs"));
