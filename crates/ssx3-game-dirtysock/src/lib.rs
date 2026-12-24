//! # ssx3-game-dirtysock
//!
//! SSX 3's network stack as typed native Rust (`docs/plans/single-loop.md`, the game areas). Each
//! unit lists its replacements in `TYPED` (address, register adapter, name); `ssx3-game` installs
//! them over the register-level bodies.

// The generated EE code.
#[cfg(feature = "ee-threads")]
extern crate ssx3_ee_threads as ssx3_ee;

#[cfg(test)]
pub use ssx3_game_base::difftest;
pub use ssx3_game_base::{abi, call, events, guest, ps2f, waits};

use ssx3_ee_rt::funcs::GuestFn;

#[cfg(all(test, feature = "ee-reference"))]
mod buddy_fakes;
pub mod buddyapi;
pub mod buddyapi_2;
pub mod buddyapi_3;
pub mod buddyapi_4;
pub mod buddyapi_5;
pub mod buddyapi_6;
pub mod buddyapi_7;
pub mod dnasauth;
pub mod gamecomm;
pub mod gamecomm_2;
pub mod gamecomm_3;
pub mod gamecomm_4;
#[cfg(all(test, feature = "ee-reference"))]
mod lobby_fakes;
pub mod lobbyapi;
pub mod lobbyapi_2;
pub mod lobbyapi_3;
pub mod lobbyapi_4;
pub mod lobbyapi_5;
pub mod lobbyapi_6;
pub mod lobbyutil;
pub mod lobbyutil_2;
pub mod lobbyutil_3;
pub mod lobbyutil_4;
pub mod lobbyutil_5;
pub mod lobbyutil_6;
#[cfg(all(test, feature = "ee-reference"))]
mod login_card;
#[cfg(all(test, feature = "ee-reference"))]
mod login_fakes;
#[cfg(all(test, feature = "ee-reference"))]
mod net_fakes;
#[cfg(all(test, feature = "ee-reference"))]
mod row_fakes;
pub mod slogin;
pub mod slogin_10;
pub mod slogin_2;
pub mod slogin_3;
pub mod slogin_4;
pub mod slogin_5;
pub mod slogin_6;
pub mod slogin_7;
pub mod slogin_8;
pub mod slogin_9;
pub mod tags;
pub mod tags_2;
pub mod tags_3;
pub mod tags_4;
pub mod tagsunk;
pub mod tagsunk_10;
pub mod tagsunk_11;
pub mod tagsunk_12;
pub mod tagsunk_13;
pub mod tagsunk_14;
pub mod tagsunk_15;
pub mod tagsunk_16;
pub mod tagsunk_17;
pub mod tagsunk_18;
pub mod tagsunk_19;
pub mod tagsunk_2;
pub mod tagsunk_20;
pub mod tagsunk_21;
pub mod tagsunk_22;
pub mod tagsunk_23;
pub mod tagsunk_24;
pub mod tagsunk_3;
pub mod tagsunk_4;
pub mod tagsunk_5;
pub mod tagsunk_6;
pub mod tagsunk_7;
pub mod tagsunk_8;
pub mod tagsunk_9;

/// Every replacement of this crate: (address, function, name).
pub fn typed() -> Vec<(u32, GuestFn, &'static str)> {
    [
        buddyapi::TYPED,
        buddyapi_2::TYPED,
        buddyapi_3::TYPED,
        buddyapi_4::TYPED,
        buddyapi_5::TYPED,
        buddyapi_6::TYPED,
        buddyapi_7::TYPED,
        dnasauth::TYPED,
        gamecomm::TYPED,
        gamecomm_2::TYPED,
        gamecomm_3::TYPED,
        gamecomm_4::TYPED,
        lobbyapi::TYPED,
        lobbyapi_2::TYPED,
        lobbyapi_3::TYPED,
        lobbyapi_4::TYPED,
        lobbyapi_5::TYPED,
        lobbyapi_6::TYPED,
        lobbyutil::TYPED,
        lobbyutil_2::TYPED,
        lobbyutil_3::TYPED,
        lobbyutil_4::TYPED,
        lobbyutil_5::TYPED,
        lobbyutil_6::TYPED,
        slogin::TYPED,
        slogin_10::TYPED,
        slogin_2::TYPED,
        slogin_3::TYPED,
        slogin_4::TYPED,
        slogin_5::TYPED,
        slogin_6::TYPED,
        slogin_7::TYPED,
        slogin_8::TYPED,
        slogin_9::TYPED,
        tags::TYPED,
        tags_2::TYPED,
        tags_3::TYPED,
        tags_4::TYPED,
        tagsunk::TYPED,
        tagsunk_10::TYPED,
        tagsunk_11::TYPED,
        tagsunk_12::TYPED,
        tagsunk_13::TYPED,
        tagsunk_14::TYPED,
        tagsunk_15::TYPED,
        tagsunk_16::TYPED,
        tagsunk_17::TYPED,
        tagsunk_18::TYPED,
        tagsunk_19::TYPED,
        tagsunk_2::TYPED,
        tagsunk_20::TYPED,
        tagsunk_21::TYPED,
        tagsunk_22::TYPED,
        tagsunk_23::TYPED,
        tagsunk_24::TYPED,
        tagsunk_3::TYPED,
        tagsunk_4::TYPED,
        tagsunk_5::TYPED,
        tagsunk_6::TYPED,
        tagsunk_7::TYPED,
        tagsunk_8::TYPED,
        tagsunk_9::TYPED,
    ]
    .concat()
}
