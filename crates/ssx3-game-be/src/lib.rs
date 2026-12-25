//! # ssx3-game-be
//!
//! SSX 3's backend as typed native Rust (`docs/plans/single-loop.md`, the game areas). Each unit
//! lists its replacements in `TYPED` (address, register adapter, name); `ssx3-game` installs
//! them over the register-level bodies.

// The generated EE code.
#[cfg(feature = "ee-threads")]
extern crate ssx3_ee_threads as ssx3_ee;

#[cfg(test)]
pub use ssx3_game_base::difftest;
pub use ssx3_game_base::{abi, call, events, guest, ps2f};

use ssx3_ee_rt::funcs::GuestFn;

pub mod be;
pub mod bedbprofile;
pub mod bedbreward;
pub mod bedbreward_2;
pub mod bedbreward_3;
pub mod beintaggression;
pub mod beintbagt;
pub mod beintbagt_2;
pub mod beintcharacter;
pub mod beintecon;
pub mod beintecon_2;
pub mod beintecon_3;
pub mod beintmission;
pub mod beintmission_2;
pub mod beintnetwork;
pub mod beintnetwork_2;
pub mod beintnewrace;
pub mod beintnewrace_2;
pub mod beintoption;
pub mod beintplayer;
pub mod beintplayer_2;
pub mod beintplayer_3;
pub mod beintplayer_4;
pub mod beintreward;
pub mod beintreward_2;
pub mod beintreward_3;
pub mod beintreward_4;
pub mod beintreward_5;
pub mod beintreward_6;
pub mod beintsavefile;
pub mod beintscore;
pub mod beintscore_2;
pub mod beintstat;
pub mod belibrary;
pub mod belibrary_2;
pub mod belibrary_3;
pub mod belibrary_4;
pub mod belibrary_5;
pub mod belibrary_6;
pub mod beprepoststate;
pub mod bestate;
mod guest_calls;
pub mod player_queries;
pub mod player_slots;
pub mod rider_attributes;
pub mod singletons;

/// Every replacement of this crate: (address, function, name).
pub fn typed() -> Vec<(u32, GuestFn, &'static str)> {
    [
        be::TYPED,
        bedbprofile::TYPED,
        bedbreward::TYPED,
        bedbreward_2::TYPED,
        bedbreward_3::TYPED,
        beintaggression::TYPED,
        beintbagt::TYPED,
        beintbagt_2::TYPED,
        beintcharacter::TYPED,
        beintecon::TYPED,
        beintecon_2::TYPED,
        beintecon_3::TYPED,
        beintmission::TYPED,
        beintmission_2::TYPED,
        beintnetwork::TYPED,
        beintnetwork_2::TYPED,
        beintnewrace::TYPED,
        beintnewrace_2::TYPED,
        beintoption::TYPED,
        beintplayer::TYPED,
        beintplayer_2::TYPED,
        beintplayer_3::TYPED,
        beintplayer_4::TYPED,
        beintreward::TYPED,
        beintreward_2::TYPED,
        beintreward_3::TYPED,
        beintreward_4::TYPED,
        beintreward_5::TYPED,
        beintreward_6::TYPED,
        beintsavefile::TYPED,
        beintscore::TYPED,
        beintscore_2::TYPED,
        beintstat::TYPED,
        belibrary::TYPED,
        belibrary_2::TYPED,
        belibrary_3::TYPED,
        belibrary_4::TYPED,
        belibrary_5::TYPED,
        belibrary_6::TYPED,
        beprepoststate::TYPED,
        bestate::TYPED,
        player_queries::TYPED,
        player_slots::TYPED,
        rider_attributes::TYPED,
        singletons::TYPED,
    ]
    .concat()
}

ssx3_game_base::test_ports!();
