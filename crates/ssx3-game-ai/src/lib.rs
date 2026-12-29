//! # ssx3-game-ai
//!
//! SSX 3's rider AI and physics as typed native Rust (`docs/plans/single-loop.md`, the game areas). Each unit
//! lists its replacements in `TYPED` (address, register adapter, name); `ssx3-game` installs
//! them over the register-level bodies.

#[cfg(test)]
pub use ssx3_game_base::difftest;
pub use ssx3_game_base::{abi, call, events, guest, ps2f};

use ssx3_ee_rt::funcs::GuestFn;

pub mod ai;
pub mod ai_10;
pub mod ai_11;
pub mod ai_12;
pub mod ai_13;
pub mod ai_14;
pub mod ai_15;
pub mod ai_16;
pub mod ai_17;
pub mod ai_18;
pub mod ai_19;
pub mod ai_2;
pub mod ai_20;
pub mod ai_21;
pub mod ai_3;
pub mod ai_4;
pub mod ai_5;
pub mod ai_6;
pub mod ai_7;
pub mod ai_8;
pub mod ai_9;
pub mod aianimeventmap;
pub mod airpredictor;
pub mod airpredictor_launch;
pub mod computer;
pub mod computer_10;
pub mod computer_11;
pub mod computer_12;
pub mod computer_13;
pub mod computer_2;
pub mod computer_3;
pub mod computer_4;
pub mod computer_5;
pub mod computer_6;
pub mod computer_7;
pub mod computer_8;
pub mod computer_9;
pub mod computer_think;
pub mod dangerman;
pub mod focus_update;
mod guest_calls;
pub mod handplantcontrol;
pub mod handplantcontrol_10;
pub mod handplantcontrol_11;
pub mod handplantcontrol_12;
pub mod handplantcontrol_13;
pub mod handplantcontrol_14;
pub mod handplantcontrol_15;
pub mod handplantcontrol_16;
pub mod handplantcontrol_2;
pub mod handplantcontrol_3;
pub mod handplantcontrol_4;
pub mod handplantcontrol_5;
pub mod handplantcontrol_6;
pub mod handplantcontrol_7;
pub mod handplantcontrol_8;
pub mod handplantcontrol_9;
pub mod hud_message_bits;
pub mod hud_number;
pub mod motion_steps;
pub mod race_state;
pub mod rider;
pub mod rider_10;
pub mod rider_11;
pub mod rider_12;
pub mod rider_13;
pub mod rider_14;
pub mod rider_15;
pub mod rider_16;
pub mod rider_17;
pub mod rider_18;
pub mod rider_19;
pub mod rider_2;
pub mod rider_20;
pub mod rider_21;
pub mod rider_22;
pub mod rider_23;
pub mod rider_24;
pub mod rider_25;
pub mod rider_26;
pub mod rider_27;
pub mod rider_28;
pub mod rider_29;
pub mod rider_3;
pub mod rider_4;
pub mod rider_5;
pub mod rider_6;
pub mod rider_7;
pub mod rider_8;
pub mod rider_9;
pub mod rider_accessors;
pub mod rider_frame;
pub mod rider_main_state;
pub mod rider_motion;
pub mod rider_orientation;
pub mod rider_roster;
pub mod rider_transitions;
pub mod ridermetrix;
pub mod ridermetrix_2;
pub mod ridermetrix_3;
pub mod ridermetrix_4;
pub mod ridermetrix_5;
pub mod ridermetrix_6;
pub mod ridermetrix_7;
pub mod static_state_update;
pub mod trick;
pub mod wipeoutmotion;
pub mod wipeoutmotion_2;
pub mod wipeoutmotion_3;
pub mod wipeoutmotion_4;

/// Every replacement of this crate: (address, function, name).
pub fn typed() -> Vec<(u32, GuestFn, &'static str)> {
    [
        ai::TYPED,
        ai_10::TYPED,
        ai_11::TYPED,
        ai_12::TYPED,
        ai_13::TYPED,
        ai_14::TYPED,
        ai_15::TYPED,
        ai_16::TYPED,
        ai_17::TYPED,
        ai_18::TYPED,
        ai_19::TYPED,
        ai_2::TYPED,
        ai_20::TYPED,
        ai_21::TYPED,
        ai_3::TYPED,
        ai_4::TYPED,
        ai_5::TYPED,
        ai_6::TYPED,
        ai_7::TYPED,
        ai_8::TYPED,
        ai_9::TYPED,
        aianimeventmap::TYPED,
        airpredictor::TYPED,
        airpredictor_launch::TYPED,
        computer::TYPED,
        computer_10::TYPED,
        computer_11::TYPED,
        computer_12::TYPED,
        computer_13::TYPED,
        computer_2::TYPED,
        computer_3::TYPED,
        computer_4::TYPED,
        computer_5::TYPED,
        computer_6::TYPED,
        computer_7::TYPED,
        computer_8::TYPED,
        computer_9::TYPED,
        computer_think::TYPED,
        dangerman::TYPED,
        focus_update::TYPED,
        handplantcontrol::TYPED,
        handplantcontrol_10::TYPED,
        handplantcontrol_11::TYPED,
        handplantcontrol_12::TYPED,
        handplantcontrol_13::TYPED,
        handplantcontrol_14::TYPED,
        handplantcontrol_15::TYPED,
        handplantcontrol_16::TYPED,
        handplantcontrol_2::TYPED,
        handplantcontrol_3::TYPED,
        handplantcontrol_4::TYPED,
        handplantcontrol_5::TYPED,
        handplantcontrol_6::TYPED,
        handplantcontrol_7::TYPED,
        handplantcontrol_8::TYPED,
        handplantcontrol_9::TYPED,
        hud_message_bits::TYPED,
        hud_number::TYPED,
        motion_steps::TYPED,
        rider::TYPED,
        rider_10::TYPED,
        rider_11::TYPED,
        rider_12::TYPED,
        rider_13::TYPED,
        rider_14::TYPED,
        rider_15::TYPED,
        rider_16::TYPED,
        rider_17::TYPED,
        rider_18::TYPED,
        rider_19::TYPED,
        rider_2::TYPED,
        rider_20::TYPED,
        rider_21::TYPED,
        rider_22::TYPED,
        rider_23::TYPED,
        rider_24::TYPED,
        rider_25::TYPED,
        rider_26::TYPED,
        rider_27::TYPED,
        rider_28::TYPED,
        rider_29::TYPED,
        rider_3::TYPED,
        rider_4::TYPED,
        rider_5::TYPED,
        rider_6::TYPED,
        rider_7::TYPED,
        rider_8::TYPED,
        rider_9::TYPED,
        rider_accessors::TYPED,
        rider_frame::TYPED,
        rider_roster::TYPED,
        rider_transitions::TYPED,
        rider_orientation::TYPED,
        ridermetrix::TYPED,
        ridermetrix_2::TYPED,
        ridermetrix_3::TYPED,
        ridermetrix_4::TYPED,
        ridermetrix_5::TYPED,
        ridermetrix_6::TYPED,
        ridermetrix_7::TYPED,
        static_state_update::TYPED,
        trick::TYPED,
        wipeoutmotion::TYPED,
        wipeoutmotion_2::TYPED,
        wipeoutmotion_3::TYPED,
        wipeoutmotion_4::TYPED,
        race_state::TYPED,
        rider_main_state::TYPED,
        rider_motion::TYPED,
    ]
    .concat()
}

ssx3_game_base::test_ports!();
