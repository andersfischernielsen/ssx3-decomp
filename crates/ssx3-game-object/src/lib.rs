//! # ssx3-game-object
//!
//! SSX 3's object system as typed native Rust (`docs/plans/single-loop.md`, the game areas). Each
//! unit lists its replacements in `TYPED` (address, register adapter, name); `ssx3-game` installs
//! them over the register-level bodies.

// The generated EE code.
#[cfg(feature = "ee-threads")]
extern crate ssx3_ee_threads as ssx3_ee;

#[cfg(test)]
pub use ssx3_game_base::difftest;
pub use ssx3_game_base::{abi, call, events, guest, ps2f};

use ssx3_ee_rt::funcs::GuestFn;

pub mod animnode;
pub mod bucketman;
pub mod deadfadenode;
pub mod debouncenode;
pub mod debouncenode_2;
pub mod debouncenode_3;
pub mod debouncenode_4;
pub mod draw_packets;
pub mod effectlink;
pub mod effectlink_2;
pub mod flagset;
pub mod flagset_2;
pub mod flagset_3;
pub mod flagset_4;
pub mod flagset_5;
mod flagstate;
pub mod flexbridgenode;
pub mod flexbridgenode_2;
pub mod flexbridgenode_3;
pub mod flexrailnode;
pub mod flexrailnode_2;
pub mod flexrailnode_3;
pub mod flexrailnode_4;
pub mod floatingnode;
pub mod floatingnode_2;
pub mod instance_links;
pub mod instanceman;
pub mod instanceman_2;
pub mod instanceman_3;
pub mod instancenode;
pub mod modifier_passes;
pub mod modifierblock;
pub mod movenode;
pub mod movenode_2;
pub mod movenode_3;
pub mod movenode_4;
pub mod multiparticle;
pub mod multiparticle_2;
mod multiparticle_state;
pub mod objnode;
pub mod process_passes;
pub mod railmodifier;
pub mod railmodifier_10;
pub mod railmodifier_11;
pub mod railmodifier_12;
pub mod railmodifier_13;
pub mod railmodifier_14;
pub mod railmodifier_15;
pub mod railmodifier_16;
pub mod railmodifier_2;
pub mod railmodifier_3;
pub mod railmodifier_4;
pub mod railmodifier_5;
pub mod railmodifier_6;
pub mod railmodifier_7;
pub mod railmodifier_8;
pub mod railmodifier_9;
pub mod spline3d;
pub mod splinemodifier;
pub mod splinemodifier_2;
pub mod splinemodifier_3;
pub mod splinemodifier_4;
pub mod spring;
pub mod vram_heap;

/// Every replacement of this crate: (address, function, name).
pub fn typed() -> Vec<(u32, GuestFn, &'static str)> {
    [
        animnode::TYPED,
        bucketman::TYPED,
        deadfadenode::TYPED,
        debouncenode::TYPED,
        debouncenode_2::TYPED,
        debouncenode_3::TYPED,
        debouncenode_4::TYPED,
        draw_packets::TYPED,
        effectlink::TYPED,
        effectlink_2::TYPED,
        flagset::TYPED,
        flagset_2::TYPED,
        flagset_3::TYPED,
        flagset_4::TYPED,
        flagset_5::TYPED,
        flexbridgenode::TYPED,
        flexbridgenode_2::TYPED,
        flexbridgenode_3::TYPED,
        flexrailnode::TYPED,
        flexrailnode_2::TYPED,
        flexrailnode_3::TYPED,
        flexrailnode_4::TYPED,
        floatingnode::TYPED,
        floatingnode_2::TYPED,
        instance_links::TYPED,
        instanceman::TYPED,
        instanceman_2::TYPED,
        instanceman_3::TYPED,
        instancenode::TYPED,
        modifier_passes::TYPED,
        modifierblock::TYPED,
        movenode::TYPED,
        movenode_2::TYPED,
        movenode_3::TYPED,
        movenode_4::TYPED,
        multiparticle::TYPED,
        multiparticle_2::TYPED,
        objnode::TYPED,
        process_passes::TYPED,
        railmodifier::TYPED,
        railmodifier_2::TYPED,
        railmodifier_3::TYPED,
        railmodifier_4::TYPED,
        railmodifier_5::TYPED,
        railmodifier_6::TYPED,
        railmodifier_7::TYPED,
        railmodifier_8::TYPED,
        railmodifier_9::TYPED,
        railmodifier_10::TYPED,
        railmodifier_11::TYPED,
        railmodifier_12::TYPED,
        railmodifier_13::TYPED,
        railmodifier_14::TYPED,
        railmodifier_15::TYPED,
        railmodifier_16::TYPED,
        spline3d::TYPED,
        splinemodifier::TYPED,
        splinemodifier_2::TYPED,
        splinemodifier_3::TYPED,
        splinemodifier_4::TYPED,
        spring::TYPED,
        vram_heap::TYPED,
    ]
    .concat()
}

ssx3_game_base::test_ports!();
