//! # ssx3-game-camera
//!
//! SSX 3's cameras (`src/camera`: chase, script and replay cameras, camera manager) as typed native Rust (`docs/plans/single-loop.md`, the game areas). Each unit
//! lists its replacements in `TYPED` (address, register adapter, name); `ssx3-game` installs
//! them over the register-level bodies.

// The generated EE code.
#[cfg(feature = "ee-threads")]
extern crate ssx3_ee_threads as ssx3_ee;

#[cfg(test)]
pub use ssx3_game_base::difftest;
pub use ssx3_game_base::{abi, call, events, guest, ps2f};

use ssx3_ee_rt::funcs::GuestFn;

pub mod camera;
pub mod camera_5;
pub mod camera_6;
pub mod camera_7;
pub mod camera_8;
pub mod camera_base;
pub mod camera_dispatch;
pub mod camera_fields;
pub mod camera_shake;
pub mod cameraalgolist;
pub mod cameraalgorithms;
pub mod cameracontroller;
pub mod chase_post;

pub mod cameratriggerfactory;
pub mod cameratriggerfactory_10;
pub mod cameratriggerfactory_11;
pub mod cameratriggerfactory_12;
pub mod cameratriggerfactory_13;
pub mod cameratriggerfactory_14;
pub mod cameratriggerfactory_15;
pub mod cameratriggerfactory_16;
pub mod cameratriggerfactory_17;
pub mod cameratriggerfactory_2;
pub mod cameratriggerfactory_3;
pub mod cameratriggerfactory_4;
pub mod cameratriggerfactory_5;
pub mod cameratriggerfactory_6;
pub mod cameratriggerfactory_7;
pub mod cameratriggerfactory_8;
pub mod cameratriggerfactory_9;
pub mod cameratriggerlist;
pub mod cameratriggerman;
pub mod cameratriggerman_2;
pub mod cameratriggerman_3;
pub mod cameratriggerman_4;
pub mod cameratriggerman_5;
pub mod cameratriggerman_6;
pub mod cameratriggerman_7;
pub mod cameratriggerman_8;
pub mod cameratriggervolumes;
pub mod chase_controller;
pub mod chase_distance;
pub mod chase_holds;
pub mod chase_transitions;
pub mod chase_view;
pub mod scriptcontroller;
pub mod scriptcontroller_2;
pub mod scriptcontroller_3;
pub mod scriptcontroller_4;
pub mod scriptcontroller_5;
pub mod triggeralgorithms;
pub mod wrap_angle;
/// Every replacement of this crate: (address, function, name).
pub fn typed() -> Vec<(u32, GuestFn, &'static str)> {
    [
        camera::TYPED,
        cameraalgolist::TYPED,
        cameraalgorithms::TYPED,
        cameracontroller::TYPED,
        camera_5::TYPED,
        camera_6::TYPED,
        camera_7::TYPED,
        camera_8::TYPED,
        camera_base::TYPED,
        camera_dispatch::TYPED,
        camera_fields::TYPED,
        camera_shake::TYPED,
        chase_post::TYPED,
        scriptcontroller::TYPED,
        scriptcontroller_2::TYPED,
        scriptcontroller_3::TYPED,
        scriptcontroller_4::TYPED,
        scriptcontroller_5::TYPED,
        cameratriggerfactory::TYPED,
        cameratriggerfactory_2::TYPED,
        cameratriggerfactory_3::TYPED,
        cameratriggerfactory_4::TYPED,
        cameratriggerfactory_5::TYPED,
        cameratriggerfactory_6::TYPED,
        cameratriggerfactory_7::TYPED,
        cameratriggerfactory_8::TYPED,
        cameratriggerfactory_9::TYPED,
        cameratriggerfactory_10::TYPED,
        cameratriggerfactory_11::TYPED,
        cameratriggerfactory_12::TYPED,
        cameratriggerfactory_13::TYPED,
        cameratriggerfactory_14::TYPED,
        cameratriggerfactory_15::TYPED,
        cameratriggerfactory_16::TYPED,
        cameratriggerfactory_17::TYPED,
        cameratriggerlist::TYPED,
        cameratriggerman::TYPED,
        cameratriggerman_2::TYPED,
        cameratriggerman_3::TYPED,
        cameratriggerman_4::TYPED,
        cameratriggerman_5::TYPED,
        cameratriggerman_6::TYPED,
        cameratriggerman_7::TYPED,
        cameratriggerman_8::TYPED,
        cameratriggervolumes::TYPED,
        triggeralgorithms::TYPED,
        chase_controller::TYPED,
        chase_distance::TYPED,
        chase_holds::TYPED,
        chase_transitions::TYPED,
        chase_view::TYPED,
        wrap_angle::TYPED,
    ]
    .concat()
}

ssx3_game_base::test_ports!();
