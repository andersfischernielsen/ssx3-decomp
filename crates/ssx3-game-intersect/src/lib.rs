//! # ssx3-game-intersect
//!
//! SSX 3's intersection tests and sphere trees as typed native Rust (`docs/plans/single-loop.md`, the game areas). Each unit
//! lists its replacements in `TYPED` (address, register adapter, name); `ssx3-game` installs
//! them over the register-level bodies.

// The generated EE code.
#[cfg(feature = "ee-threads")]
extern crate ssx3_ee_threads as ssx3_ee;

#[cfg(test)]
pub use ssx3_game_base::difftest;
pub use ssx3_game_base::{abi, call, events, guest, ps2f};

use ssx3_ee_rt::funcs::GuestFn;

pub mod aifwddiff;
pub mod aifwddiff_2;
pub mod aifwddiff_3;
pub mod anim_object_state;
pub mod mod_state;
pub mod object_actions;
pub mod object_base;
pub mod object_bounds;
pub mod object_call_helpers;
pub mod object_collision;
pub mod object_deletion;
pub mod object_effect_stream;
pub mod object_events;
pub mod object_frame_evaluation;
pub mod object_items;
pub mod object_leaves;
pub mod object_lifetimes;
pub mod object_loading;
pub mod object_matrices;
pub mod object_matrix_product;
pub mod object_modifier_cleanup;
pub mod object_process;
pub mod object_signals;
pub mod object_spline_segment;
pub mod object_transform_access;
pub mod riderspheretree;
pub mod riderspheretree_10;
pub mod riderspheretree_11;
pub mod riderspheretree_12;
pub mod riderspheretree_2;
pub mod riderspheretree_3;
pub mod riderspheretree_4;
pub mod riderspheretree_5;
pub mod riderspheretree_6;
pub mod riderspheretree_7;
pub mod riderspheretree_8;
pub mod riderspheretree_9;
pub mod sphere_tree;
pub mod uv_scroll;
pub mod transform_modifiers;
pub mod worldsphtree;
pub mod worldsphtree_10;
pub mod worldsphtree_11;
pub mod worldsphtree_12;
pub mod worldsphtree_13;
pub mod worldsphtree_14;
pub mod worldsphtree_15;
pub mod worldsphtree_16;
pub mod worldsphtree_17;
pub mod worldsphtree_18;
pub mod worldsphtree_19;
pub mod worldsphtree_2;
pub mod worldsphtree_20;
pub mod worldsphtree_21;
pub mod worldsphtree_22;
pub mod worldsphtree_23;
pub mod worldsphtree_24;
pub mod worldsphtree_25;
pub mod worldsphtree_3;
pub mod worldsphtree_4;
pub mod worldsphtree_5;
pub mod worldsphtree_6;
pub mod worldsphtree_7;
pub mod worldsphtree_8;
pub mod worldsphtree_9;

/// Every replacement of this crate: (address, function, name).
pub fn typed() -> Vec<(u32, GuestFn, &'static str)> {
    [
        aifwddiff::TYPED,
        aifwddiff_2::TYPED,
        aifwddiff_3::TYPED,
        anim_object_state::TYPED,
        object_actions::TYPED,
        object_base::TYPED,
        object_bounds::TYPED,
        object_call_helpers::TYPED,
        object_collision::TYPED,
        object_deletion::TYPED,
        object_effect_stream::TYPED,
        object_events::TYPED,
        object_frame_evaluation::TYPED,
        object_items::TYPED,
        object_leaves::TYPED,
        object_lifetimes::TYPED,
        object_loading::TYPED,
        object_matrices::TYPED,
        object_matrix_product::TYPED,
        object_modifier_cleanup::TYPED,
        object_process::TYPED,
        object_signals::TYPED,
        object_spline_segment::TYPED,
        object_transform_access::TYPED,
        riderspheretree::TYPED,
        riderspheretree_10::TYPED,
        riderspheretree_11::TYPED,
        riderspheretree_12::TYPED,
        riderspheretree_2::TYPED,
        riderspheretree_3::TYPED,
        riderspheretree_4::TYPED,
        riderspheretree_5::TYPED,
        riderspheretree_6::TYPED,
        riderspheretree_7::TYPED,
        riderspheretree_8::TYPED,
        riderspheretree_9::TYPED,
        sphere_tree::TYPED,
        worldsphtree::TYPED,
        worldsphtree_10::TYPED,
        worldsphtree_11::TYPED,
        worldsphtree_12::TYPED,
        worldsphtree_13::TYPED,
        worldsphtree_14::TYPED,
        worldsphtree_15::TYPED,
        worldsphtree_16::TYPED,
        worldsphtree_17::TYPED,
        worldsphtree_18::TYPED,
        worldsphtree_19::TYPED,
        worldsphtree_2::TYPED,
        worldsphtree_20::TYPED,
        worldsphtree_21::TYPED,
        worldsphtree_22::TYPED,
        worldsphtree_23::TYPED,
        worldsphtree_24::TYPED,
        worldsphtree_25::TYPED,
        worldsphtree_3::TYPED,
        worldsphtree_4::TYPED,
        worldsphtree_5::TYPED,
        worldsphtree_6::TYPED,
        worldsphtree_7::TYPED,
        worldsphtree_8::TYPED,
        worldsphtree_9::TYPED,
    ]
    .concat()
}

ssx3_game_base::test_ports!();
