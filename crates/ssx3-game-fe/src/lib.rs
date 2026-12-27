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
pub use ssx3_game_base::{abi, call, events, guest, ps2f, waits};

use ssx3_ee_rt::funcs::GuestFn;

/// Install one virtual method and its signed receiver adjustment in a fixture.
#[cfg(test)]
fn slot(c: &mut ssx3_ee_rt::Cpu, table: u32, slot: u32, target: u32, delta: i16) {
    c.bus.write16(table + slot, delta as u16);
    c.bus.write32(table + slot + 4, target);
}

pub mod all_in_one_fe;
pub mod audio_lock_support;
pub mod audio_update_support;
pub mod backend_interface_support;
#[cfg(test)]
pub mod event_names;
pub mod feasyncfile;
pub mod feasyncfile_2;
pub mod feasyncfile_3;
pub mod feasyncfile_4;
pub mod feasyncfile_5;
pub mod feasyncfile_6;
pub mod feasyncfile_7;
pub mod feasyncfile_8;
pub mod feflowstate;
pub mod fepopups;
pub mod fepopups_2;
pub mod fepopups_3;
pub mod fepopups_4;
pub mod fepopups_5;
pub mod fepopups_6;
pub mod fepopups_7;
pub mod fepopups_8;
pub mod fereal;
pub mod fereal_custom;
pub mod fereal_factory;
pub mod festateaudiooptions;
pub mod festatebigradio;
pub mod festatebonusmaterial;
pub mod festatecharequip;
pub mod festatecharselect;
pub mod festatecharsetup;
pub mod festatecredits;
pub mod festatedebug;
pub mod festatelegal;
pub mod festateload;
pub mod festateloadhint;
pub mod festateloadscreen;
pub mod festatelodge;
pub mod festateprofile;
pub mod festateriderbio;
pub mod festateriderbiodetail;
pub mod festateruleselect;
pub mod festates;
pub mod festates_2;
pub mod festates_3;
pub mod festates_4;
pub mod festates_5;
pub mod festates_6;
pub mod festates_7;
pub mod festates_8;
pub mod festateselectmp;
pub mod festatesmisc;
pub mod festatesmisc_2;
pub mod festatesmisc_3;
pub mod festatesmisc_4;
pub mod festatesmisc_5;
pub mod festatesmisc_6;
pub mod festatesmisc_7;
pub mod festatesmisc_8;
pub mod festatesskip;
pub mod festatesskip_2;
pub mod festatesskip_3;
pub mod festatesskip_4;
pub mod festatesskip_5;
pub mod festatesskip_6;
pub mod festatesskip_7;
pub mod festatesskip_8;
pub mod festatesskip_9;
pub mod festatestore;
pub mod festatetransition;
pub mod festatetrophyroom;
pub mod hud_elements;
pub mod hud_render;
pub mod hud_render_after;
pub mod hud_render_combos;
pub mod hud_render_meters;
pub mod hud_render_misc;
pub mod hud_render_sprites;
pub mod input_contract_support;
pub mod input_tree_support;
pub mod input_visitor_support;
pub mod keyboard_support;
pub mod menu_asset_support;
pub mod menu_audio_control_support;
pub mod menu_audio_lifetime_support;
pub mod menu_audio_support;
pub mod menu_input_async_support;
pub mod menu_io_control_support;
pub mod menu_lifetime_control_support;
pub mod menu_movie_support;
pub mod menu_network_support;
pub mod menu_preview_fx_support;
#[cfg(test)]
pub mod menu_preview_support;
pub mod menu_ui_dispatch_support;
pub mod menu_ui_support;
pub mod messagecenter;
pub mod module_boundaries;
pub mod music_abi_closure;
pub mod music_list_support;
pub mod ovstateenterlodge;
pub mod ovstatemission;
pub mod ovstaterewardslist;
pub mod ovstates;
pub mod ovtemplatepausemenu;
pub mod popup_support;
pub mod preview_support;
pub mod profile_support;
pub mod request_line;
pub mod solid_quad_support;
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
        backend_interface_support::TYPED,
        feasyncfile::TYPED,
        feasyncfile_2::TYPED,
        feasyncfile_3::TYPED,
        feasyncfile_4::TYPED,
        feasyncfile_5::TYPED,
        feasyncfile_6::TYPED,
        feasyncfile_7::TYPED,
        feasyncfile_8::TYPED,
        fepopups::TYPED,
        fepopups_2::TYPED,
        fepopups_3::TYPED,
        fepopups_4::TYPED,
        fepopups_5::TYPED,
        fepopups_6::TYPED,
        fepopups_7::TYPED,
        fepopups_8::TYPED,
        feflowstate::TYPED,
        fereal::TYPED,
        fereal_custom::TYPED,
        fereal_factory::TYPED,
        festateaudiooptions::TYPED,
        festatebigradio::TYPED,
        festatebonusmaterial::TYPED,
        festatecharequip::TYPED,
        festatecharselect::TYPED,
        festatecharsetup::TYPED,
        festatecredits::TYPED,
        festatedebug::TYPED,
        festatelegal::TYPED,
        festateload::TYPED,
        festateloadhint::TYPED,
        festateloadscreen::TYPED,
        festatelodge::TYPED,
        festateprofile::TYPED,
        festateriderbio::TYPED,
        festateriderbiodetail::TYPED,
        festateruleselect::TYPED,
        festateselectmp::TYPED,
        festatestore::TYPED,
        festates::TYPED,
        festates_2::TYPED,
        festates_3::TYPED,
        festates_4::TYPED,
        festates_5::TYPED,
        festates_6::TYPED,
        festates_7::TYPED,
        festates_8::TYPED,
        festatesmisc::TYPED,
        festatesmisc_2::TYPED,
        festatesmisc_3::TYPED,
        festatesmisc_4::TYPED,
        festatesmisc_5::TYPED,
        festatesmisc_6::TYPED,
        festatesmisc_7::TYPED,
        festatesmisc_8::TYPED,
        festatesskip::TYPED,
        festatesskip_2::TYPED,
        festatesskip_3::TYPED,
        festatesskip_4::TYPED,
        festatesskip_5::TYPED,
        festatesskip_6::TYPED,
        festatesskip_7::TYPED,
        festatesskip_8::TYPED,
        festatesskip_9::TYPED,
        festatetransition::TYPED,
        festatetrophyroom::TYPED,
        hud_elements::TYPED,
        hud_render::TYPED,
        input_contract_support::TYPED,
        input_tree_support::TYPED,
        input_visitor_support::TYPED,
        keyboard_support::TYPED,
        menu_asset_support::TYPED,
        menu_audio_control_support::TYPED,
        menu_audio_lifetime_support::TYPED,
        menu_audio_support::TYPED,
        menu_input_async_support::TYPED,
        menu_io_control_support::TYPED,
        menu_lifetime_control_support::TYPED,
        menu_movie_support::TYPED,
        menu_network_support::TYPED,
        menu_preview_fx_support::TYPED,
        menu_ui_dispatch_support::TYPED,
        menu_ui_support::TYPED,
        messagecenter::TYPED,
        module_boundaries::TYPED,
        music_abi_closure::TYPED,
        music_list_support::TYPED,
        ovstateenterlodge::TYPED,
        ovstatemission::TYPED,
        ovstaterewardslist::TYPED,
        ovstates::TYPED,
        ovtemplatepausemenu::TYPED,
        popup_support::TYPED,
        preview_support::TYPED,
        profile_support::TYPED,
        request_line::TYPED,
        song_contract_support::TYPED,
        song_instance_support::TYPED,
        solid_quad_support::TYPED,
        text_layout::TYPED,
        text_support::TYPED,
        ui_abi_closure::TYPED,
        ui_boundaries::TYPED,
        ui_runtime_support::TYPED,
        widget_support::TYPED,
    ]
    .concat()
}

ssx3_game_base::test_ports!();
