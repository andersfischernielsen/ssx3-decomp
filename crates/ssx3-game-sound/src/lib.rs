//! # ssx3-game-sound
//!
//! SSX 3's sound system, bank manager/monitor, audio and stream states as typed native Rust
//! (`docs/plans/single-loop.md`, the game areas). Each unit lists its replacements in `TYPED`
//! (address, register adapter, name); `ssx3-game` installs them over the register-level bodies.

// The generated EE code.
#[cfg(feature = "ee-threads")]
extern crate ssx3_ee_threads as ssx3_ee;

#[cfg(test)]
pub use ssx3_game_base::difftest;
pub use ssx3_game_base::{abi, call, events, guest, ps2f};

use ssx3_ee_rt::funcs::GuestFn;

pub mod asyncsys;
pub mod asyncsys_2;
pub mod audio_config;
#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod audio_fakes;
pub mod audio_update;
pub mod bank_instance;
pub mod bank_timers;
pub mod bankmanager;
pub mod bankmanager_2;
pub mod bankmanager_3;
pub mod bankmanager_4;
pub mod bankmanager_5;
pub mod bankmanager_6;
pub mod bankmanager_7;
pub mod bankmonitor;
pub mod bankmonitor_10;
pub mod bankmonitor_11;
pub mod bankmonitor_12;
pub mod bankmonitor_13;
pub mod bankmonitor_14;
pub mod bankmonitor_15;
pub mod bankmonitor_16;
pub mod bankmonitor_17;
pub mod bankmonitor_18;
pub mod bankmonitor_19;
pub mod bankmonitor_2;
pub mod bankmonitor_20;
pub mod bankmonitor_3;
pub mod bankmonitor_4;
pub mod bankmonitor_5;
pub mod bankmonitor_6;
pub mod bankmonitor_7;
pub mod bankmonitor_8;
pub mod bankmonitor_9;
pub mod board_loops;
#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod config_fakes;
pub mod crowd_config;
#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod driver_fakes;
mod guest_call;
pub mod ini_parser;
pub mod music_config;
pub mod output_mode;
pub mod path_events;
#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod path_fakes;
pub mod path_platform;
pub mod ps2soundman;
pub mod song_tempo;
pub mod sound_state;
pub mod soundsys;
pub mod soundsys_10;
pub mod soundsys_11;
pub mod soundsys_12;
pub mod soundsys_13;
pub mod soundsys_14;
pub mod soundsys_15;
pub mod soundsys_16;
pub mod soundsys_17;
pub mod soundsys_18;
pub mod soundsys_19;
pub mod soundsys_2;
pub mod soundsys_20;
pub mod soundsys_21;
pub mod soundsys_22;
pub mod soundsys_23;
pub mod soundsys_24;
pub mod soundsys_25;
pub mod soundsys_26;
pub mod soundsys_27;
pub mod soundsys_28;
pub mod soundsys_29;
pub mod soundsys_3;
pub mod soundsys_30;
pub mod soundsys_31;
pub mod soundsys_32;
pub mod soundsys_33;
pub mod soundsys_34;
pub mod soundsys_35;
pub mod soundsys_36;
pub mod soundsys_37;
pub mod soundsys_4;
pub mod soundsys_5;
pub mod soundsys_6;
pub mod soundsys_7;
pub mod soundsys_8;
pub mod soundsys_9;
pub mod speech_config;
pub mod ssxaudio;
pub mod ssxaudio_2;
pub mod ssxaudio_3;
pub mod ssxaudio_4;
pub mod ssxaudio_5;
pub mod ssxaudio_6;
pub mod ssxaudio_7;
pub mod streamsys;
pub mod streamsys_2;
pub mod streamsys_3;
pub mod streamsys_4;
pub mod worldtriggermanager;
pub mod worldtriggermanager_2;
pub mod worldtriggermanager_3;
pub mod worldtriggermanager_4;
pub mod worldtriggermanager_5;
pub mod worldtriggermanager_6;
pub mod worldtriggermanager_7;
pub mod worldtriggermanager_8;

/// Every replacement of this crate: (address, function, name).
pub fn typed() -> Vec<(u32, GuestFn, &'static str)> {
    [
        asyncsys::TYPED,
        asyncsys_2::TYPED,
        audio_config::TYPED,
        audio_update::TYPED,
        bank_instance::TYPED,
        bank_timers::TYPED,
        bankmanager::TYPED,
        bankmanager_2::TYPED,
        bankmanager_3::TYPED,
        bankmanager_4::TYPED,
        bankmanager_5::TYPED,
        bankmanager_6::TYPED,
        bankmanager_7::TYPED,
        bankmonitor::TYPED,
        bankmonitor_2::TYPED,
        bankmonitor_3::TYPED,
        bankmonitor_4::TYPED,
        bankmonitor_5::TYPED,
        bankmonitor_6::TYPED,
        bankmonitor_7::TYPED,
        bankmonitor_8::TYPED,
        bankmonitor_9::TYPED,
        bankmonitor_10::TYPED,
        bankmonitor_11::TYPED,
        bankmonitor_12::TYPED,
        bankmonitor_13::TYPED,
        bankmonitor_14::TYPED,
        bankmonitor_15::TYPED,
        bankmonitor_16::TYPED,
        bankmonitor_17::TYPED,
        bankmonitor_18::TYPED,
        bankmonitor_19::TYPED,
        bankmonitor_20::TYPED,
        board_loops::TYPED,
        crowd_config::TYPED,
        ini_parser::TYPED,
        music_config::TYPED,
        output_mode::TYPED,
        speech_config::TYPED,
        path_events::TYPED,
        path_platform::TYPED,
        ps2soundman::TYPED,
        song_tempo::TYPED,
        soundsys::TYPED,
        soundsys_2::TYPED,
        soundsys_3::TYPED,
        soundsys_4::TYPED,
        soundsys_5::TYPED,
        soundsys_6::TYPED,
        soundsys_7::TYPED,
        soundsys_8::TYPED,
        soundsys_9::TYPED,
        soundsys_10::TYPED,
        soundsys_11::TYPED,
        soundsys_12::TYPED,
        soundsys_13::TYPED,
        soundsys_14::TYPED,
        soundsys_15::TYPED,
        soundsys_16::TYPED,
        soundsys_17::TYPED,
        soundsys_18::TYPED,
        soundsys_19::TYPED,
        soundsys_20::TYPED,
        soundsys_21::TYPED,
        soundsys_22::TYPED,
        soundsys_23::TYPED,
        soundsys_24::TYPED,
        soundsys_25::TYPED,
        soundsys_26::TYPED,
        soundsys_27::TYPED,
        soundsys_28::TYPED,
        soundsys_29::TYPED,
        soundsys_30::TYPED,
        soundsys_31::TYPED,
        soundsys_32::TYPED,
        soundsys_33::TYPED,
        soundsys_34::TYPED,
        soundsys_35::TYPED,
        soundsys_36::TYPED,
        soundsys_37::TYPED,
        ssxaudio::TYPED,
        ssxaudio_2::TYPED,
        ssxaudio_3::TYPED,
        ssxaudio_4::TYPED,
        ssxaudio_5::TYPED,
        ssxaudio_6::TYPED,
        ssxaudio_7::TYPED,
        streamsys::TYPED,
        streamsys_2::TYPED,
        streamsys_3::TYPED,
        streamsys_4::TYPED,
        worldtriggermanager::TYPED,
        worldtriggermanager_2::TYPED,
        worldtriggermanager_3::TYPED,
        worldtriggermanager_4::TYPED,
        worldtriggermanager_5::TYPED,
        worldtriggermanager_6::TYPED,
        worldtriggermanager_7::TYPED,
        worldtriggermanager_8::TYPED,
    ]
    .concat()
}
