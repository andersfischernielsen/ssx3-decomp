//! The race objects as typed state (`docs/plans/typed-state.md`): the game module, the AI race
//! manager and the cameras are Rust structs kept by the machine ([`ssx3_ee_rt::Cpu::object`]),
//! their guest blocks only handles until a view writes them back (the RAM dump, a free, a test
//! run, the renderer's snapshot).
//!
//! Every crate reaches them here, so the types live below the area crates. Offsets are the old
//! guest layout (`docs/investigation/structs/`, C++ `cGame`, `cAI`, `cCamera`); a range another
//! typed object owns (an embedded sub-object with its own methods) is a `skip` range.

pub mod ai;
pub mod air_predictor;
pub mod attached_emitter_fx;
pub mod be_race;
pub mod camera;
pub mod focus_man;
pub mod fwd_diff;
pub mod game_module;
pub mod hints;
pub mod hudfx;
pub mod metrix;
pub mod nash;
pub mod occlusion_man;
pub mod overlap_list;
pub mod paths;
pub mod rider;
pub mod rider_handler;
pub mod rider_owner;
pub mod sphere_tree;
pub mod surf_prop;

pub use ai::{Ai, ai_table_word};
pub use air_predictor::{AirPredictor, read_air_predictor, with_air_predictor};
pub use attached_emitter_fx::{AttachedEmitterFx, read_attached_fx, with_attached_fx};
pub use be_race::BERace;
pub use camera::{
    AlgorithmBase, CameraBase, ChaseAlgorithm, GameCamera, algorithm_base, camera_base,
    read_algorithm_base, read_camera_base, read_chase, with_chase,
};
pub use focus_man::{FocusMan, read_focus_man, with_focus_man};
pub use fwd_diff::{
    FwdDiff, FwdDiffCache, FwdInfo, read_fwd_diff, read_fwd_diff_cache, with_fwd_diff,
    with_fwd_diff_cache,
};
pub use game_module::GameModule;
pub use hints::{IntHint, PathIntersectInfo, read_hint, read_path_info, with_hint, with_path_info};
pub use hudfx::{HudFx, read_hud_fx, with_hud_fx};
pub use metrix::{RiderMetrix, TrickNameDef, read_metrix, with_metrix};
pub use occlusion_man::{CurtainInView, OcclusionMan};
pub use overlap_list::{NOT_GATHERED, OverlapKind, OverlapList, overlaps, set_overlaps};
pub use paths::{
    AiPath, Path, PathCore, TrackPath, path_vcall, read_ai_path, read_path, read_track_path,
    with_ai_path, with_path, with_track_path,
};
pub use rider::{Rider, lend_rider, read_rider, with_rider};
pub use sphere_tree::{RiderSphereTree, read_sphere_tree, with_sphere_tree};
pub use surf_prop::{SurfData, SurfPropCache, read_surf_prop, with_surf_prop};
