//! # ssx3-game-base
//!
//! What every hand-written unit builds on: arguments and results in the MIPS registers
//! ([`abi`]), guest memory through typed views ([`guest`]), PS2 float semantics ([`ps2f`]),
//! MMI ops ([`mmi`]), calls to other guest functions ([`call`]), event checks in loops
//! ([`events`]), waits that let time pass ([`waits`]) and, for tests, the differential and
//! boundary oracles ([`difftest`], feature `difftest`). Split out of `ssx3-game` so the units
//! can live in several crates.

// The generated EE code.
#[cfg(feature = "ee-threads")]
extern crate ssx3_ee_threads as ssx3_ee;

pub mod abi;
pub mod anim;
pub mod anim_model;
pub mod audio;
pub mod bolt_file;
pub mod call;
pub mod camera_target;
#[cfg(feature = "difftest")]
pub mod difftest;

/// Install the game's slot table (`ssx3_game::install`, `difftest::install_ports`) in this test
/// binary before any test runs, so a test's own slot setup (stubs, gated fakes) always lands on
/// top of it. Put it in the crate root, with `ssx3-game` and `ctor` as dev-dependencies. Defined
/// outside `difftest` so the call compiles in builds without that feature (it expands to nothing
/// outside tests).
#[macro_export]
macro_rules! test_ports {
    () => {
        #[cfg(test)]
        #[ctor::ctor(unsafe)]
        fn register_game_ports() {
            $crate::difftest::set_ports(ssx3_game::install);
            $crate::difftest::install_ports();
        }
    };
}
pub mod emitter;
pub mod emitter_rings;
pub mod events;
pub mod fog;
pub mod font;
pub mod gamemode;
pub mod guest;
pub mod hud;
pub mod input;
pub mod inseq_state;
pub mod lens;
pub mod lighting;
pub mod mmi;
pub mod nash;
pub mod obj_node;
pub mod object_calls;
pub mod pathfinder;
#[cfg(feature = "ee-threads")]
pub mod ports;
pub mod profile_bolts;
pub mod ps2f;
pub mod qsort;
pub mod race;
pub mod replay;
pub mod scratch;
pub mod script_engine;
pub mod section_cache;
pub mod splash;
pub mod spr;
pub mod tick;
pub mod ui;
pub mod vbase;
pub mod vfx_man;
pub mod view_man;
pub mod waits;
pub mod wake;
pub mod world;
pub mod world_painter;
pub mod world_tables;
pub mod wscript_state;
