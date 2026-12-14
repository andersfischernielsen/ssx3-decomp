//! # ssx3-game-fe
//!
//! SSX 3's front end as typed native Rust (`docs/plans/single-loop.md`, the game areas). Each unit
//! lists its replacements in `TYPED` (address, register adapter, name); `ssx3-game` installs
//! them over the register-level bodies.

// The generated EE code.
#[cfg(feature = "ee-threads")]
extern crate ssx3_ee_threads as ssx3_ee;

#[cfg(test)]
pub use ssx3_game_base::difftest;
pub use ssx3_game_base::{abi, call, events, guest, ps2f};

use ssx3_ee_rt::funcs::GuestFn;

pub mod all_in_one_fe;
pub mod audio_lock_support;
pub mod audio_update_support;
pub mod feflowstate;
pub mod fereal_custom;
pub mod fereal_factory;
pub mod festateaudiooptions;
pub mod festatebonusmaterial;
pub mod festatecharequip;
pub mod festatecharsetup;
pub mod festatecredits;
pub mod festatedebug;
pub mod festateload;
pub mod festateriderbio;
pub mod festateriderbiodetail;
pub mod festateselectmp;
pub mod festatetransition;
pub mod input_contract_support;
pub mod input_tree_support;
pub mod input_visitor_support;
pub mod keyboard_support;
pub mod module_boundaries;
pub mod music_abi_closure;
pub mod music_list_support;
pub mod ovstatemission;
pub mod ovstaterewardslist;
pub mod popup_support;
pub mod preview_support;
pub mod profile_support;
pub mod request_line;
pub mod song_contract_support;
pub mod song_instance_support;
pub mod text_layout;
pub mod text_support;
pub mod ui_abi_closure;
pub mod ui_boundaries;
pub mod ui_runtime_support;
pub mod widget_support;

/// Every replacement of this crate: (address, function, name).
pub fn typed() -> Vec<(u32, GuestFn, &'static str)> {
    [
        all_in_one_fe::TYPED,
        audio_lock_support::TYPED,
        audio_update_support::TYPED,
        feflowstate::TYPED,
        fereal_custom::TYPED,
        fereal_factory::TYPED,
        festateaudiooptions::TYPED,
        festatebonusmaterial::TYPED,
        festatecharequip::TYPED,
        festatecharsetup::TYPED,
        festatecredits::TYPED,
        festatedebug::TYPED,
        festateload::TYPED,
        festateriderbio::TYPED,
        festateriderbiodetail::TYPED,
        festateselectmp::TYPED,
        festatetransition::TYPED,
        input_contract_support::TYPED,
        input_tree_support::TYPED,
        input_visitor_support::TYPED,
        keyboard_support::TYPED,
        module_boundaries::TYPED,
        music_abi_closure::TYPED,
        music_list_support::TYPED,
        ovstatemission::TYPED,
        ovstaterewardslist::TYPED,
        popup_support::TYPED,
        preview_support::TYPED,
        profile_support::TYPED,
        request_line::TYPED,
        song_contract_support::TYPED,
        song_instance_support::TYPED,
        text_layout::TYPED,
        text_support::TYPED,
        ui_abi_closure::TYPED,
        ui_boundaries::TYPED,
        ui_runtime_support::TYPED,
        widget_support::TYPED,
    ]
    .concat()
}
