//! # ssx3-game
//!
//! Hand-written, typed Rust for SSX 3 functions, replacing the statically
//! recompiled versions one at a time (phase 2 in `docs/plans/roadmap.md`;
//! design in `docs/investigation/phase2-overrides.md`).
//!
//! A replacement is an ordinary `fn(&mut Cpu)` with the same contract as the
//! generated function: arguments and results in the MIPS registers
//! ([`abi`]), guest memory through typed views ([`guest`]), PS2 float
//! semantics ([`ps2f`]), MMI ops ([`mmi`]), calls to other guest functions
//! ([`call`]), event checks in loops ([`events`]), and the same EE cycle cost, so that runs stay
//! byte-identical. [`install`] puts them into the generated crates' slots.

// The generated EE code.
#[cfg(feature = "ee-threads")]
extern crate ssx3_ee_threads as ssx3_ee;

use ssx3_ee_rt::funcs::GuestFn;

pub use ssx3_game_base::abi;
#[cfg(feature = "ai")]
pub mod ai;
#[cfg(feature = "anim")]
pub mod anim;
#[cfg(feature = "audio")]
pub mod audio;
pub use ssx3_game_base::call;
#[cfg(feature = "camera")]
pub mod camera;
/// Debug-only overrides behind environment switches.
pub mod capture;
/// `SSX3_EVENT`: boot straight into an event (a development aid).
pub mod career_guard;
#[cfg(feature = "chase")]
pub mod chase;
#[cfg(feature = "containers")]
pub mod containers;
pub mod debug;
#[cfg(test)]
pub use ssx3_game_base::difftest;
#[cfg(feature = "dispatch")]
pub mod dispatch;
pub mod event_boot;
pub use ssx3_game_base::events;
/// The replacements, laid out like the C++ source tree (`src/<dir>/<unit>`).
pub mod game;
pub use ssx3_game_base::guest;
#[cfg(feature = "math")]
pub mod math;
mod menu_flakes;
mod menu_layout;
mod native_fe;
pub use ssx3_game_base::mmi;
pub mod movie;
pub mod packetless;
pub use ssx3_game_base::ps2f;
#[cfg(feature = "render")]
pub mod render;
#[cfg(feature = "replay_script")]
pub mod replay_script;
pub mod rider;
#[cfg(feature = "rider_states")]
pub mod rider_states;
pub mod shadow;
#[cfg(feature = "skeleton")]
pub mod skeleton;
#[cfg(feature = "sound")]
pub mod sound;
#[cfg(feature = "state")]
pub mod state;
#[cfg(feature = "streaming")]
pub mod streaming;
#[cfg(feature = "ui")]
pub mod ui;
#[cfg(feature = "util")]
pub mod util;
#[cfg(feature = "world")]
pub mod world;
#[cfg(feature = "world_cache")]
pub mod world_cache;
// Phase 3: game files from the host (SSX3_NATIVE_FILES); uses `streaming`.
#[cfg(feature = "audio_system")]
pub mod audio_system;
#[cfg(feature = "graphics")]
pub mod graphics;
#[cfg(feature = "streaming")]
pub mod native_files;
#[cfg(feature = "oc643")]
pub mod oc643;
#[cfg(feature = "oc658")]
pub mod oc658;
pub mod plugin_host;
#[cfg(feature = "rider_logic")]
pub mod rider_logic;
#[cfg(feature = "snd_lib")]
pub mod snd_lib;
#[cfg(feature = "world_painter")]
pub mod world_painter;

/// The configurable tick rate.
pub mod tick;

/// Detail distance (terrain grids, rider LOD).

/// Replacements outside the work-package modules: (address, function, name).
const CORE: &[(u32, GuestFn, &str)] = &[(
    0x0011_e098,
    rider::build_world_matrix,
    "Rider_BuildWorldMatrix",
)];

/// Every installed replacement (core + enabled work packages). Each package
/// module exports its own `OVERRIDES`; all of them must be listed in
/// `overrides.txt`.
pub fn overrides() -> Vec<(u32, GuestFn, &'static str)> {
    let mut v: Vec<(u32, GuestFn, &'static str)> = CORE.to_vec();
    v.extend(game::overrides());
    #[cfg(feature = "oc658")]
    v.extend_from_slice(oc658::OVERRIDES);
    #[cfg(feature = "oc643")]
    v.extend_from_slice(oc643::OVERRIDES);
    v.extend_from_slice(movie::overrides());
    #[cfg(feature = "math")]
    v.extend_from_slice(math::OVERRIDES);
    #[cfg(feature = "anim")]
    v.extend_from_slice(anim::OVERRIDES);
    #[cfg(feature = "camera")]
    v.extend_from_slice(camera::OVERRIDES);
    #[cfg(feature = "render")]
    v.extend_from_slice(render::OVERRIDES);
    #[cfg(feature = "sound")]
    v.extend_from_slice(sound::OVERRIDES);
    #[cfg(feature = "state")]
    v.extend_from_slice(state::OVERRIDES);
    #[cfg(feature = "util")]
    v.extend_from_slice(util::OVERRIDES);
    #[cfg(feature = "dispatch")]
    v.extend_from_slice(dispatch::OVERRIDES);
    #[cfg(feature = "rider_states")]
    v.extend_from_slice(rider_states::OVERRIDES);
    #[cfg(feature = "skeleton")]
    v.extend_from_slice(skeleton::OVERRIDES);
    #[cfg(feature = "chase")]
    v.extend_from_slice(chase::OVERRIDES);
    #[cfg(feature = "ai")]
    v.extend_from_slice(ai::OVERRIDES);
    #[cfg(feature = "world")]
    v.extend_from_slice(world::OVERRIDES);
    #[cfg(feature = "ui")]
    v.extend_from_slice(ui::OVERRIDES);
    #[cfg(feature = "audio")]
    v.extend_from_slice(audio::OVERRIDES);
    #[cfg(feature = "containers")]
    v.extend_from_slice(containers::OVERRIDES);
    #[cfg(feature = "world_cache")]
    v.extend_from_slice(world_cache::OVERRIDES);
    #[cfg(feature = "replay_script")]
    v.extend_from_slice(replay_script::OVERRIDES);
    #[cfg(feature = "streaming")]
    v.extend_from_slice(streaming::OVERRIDES);
    #[cfg(feature = "graphics")]
    v.extend_from_slice(graphics::OVERRIDES);
    #[cfg(feature = "rider_logic")]
    v.extend_from_slice(rider_logic::OVERRIDES);
    #[cfg(feature = "world_painter")]
    v.extend_from_slice(world_painter::OVERRIDES);
    #[cfg(feature = "audio_system")]
    v.extend_from_slice(audio_system::OVERRIDES);
    #[cfg(feature = "snd_lib")]
    v.extend_from_slice(snd_lib::OVERRIDES);
    // The native system libraries last: they replace the register-level bodies above.
    v.extend(ssx3_game_sys::typed());
    // The typed game areas.
    let n_before_areas = v.len();
    v.extend(ssx3_game_path::typed());
    v.extend(ssx3_game_misc::typed());
    v.extend(ssx3_game_seg::typed());
    v.extend(ssx3_game_world::typed());
    v.extend(ssx3_game_bx::typed());
    v.extend(ssx3_game_ui::typed());
    v.extend(ssx3_game_visualfx::typed());
    v.extend(ssx3_game_worldpainter::typed());
    v.extend(ssx3_game_render::typed());
    v.extend(ssx3_game_main::typed());
    v.extend(ssx3_game_be::typed());
    v.extend(ssx3_game_object::typed());
    v.extend(ssx3_game_dirtysock::typed());
    v.extend(ssx3_game_sound::typed());
    v.extend(ssx3_game_fe::typed());
    v.extend(ssx3_game_intersect::typed());
    v.extend(ssx3_game_lib::typed());
    v.extend(ssx3_game_ai::typed());
    v.extend(ssx3_game_scripter::typed());
    v.extend(ssx3_game_camera::typed());
    v.extend(ssx3_game_replay::typed());
    v.extend(ssx3_game_util::typed());
    v.extend(ssx3_game_wscript::typed());
    v.extend(ssx3_game_movie::typed());
    v.extend(ssx3_game_animation::typed());
    v.extend(ssx3_game_input::typed());
    v.extend(ssx3_game_luno::typed());
    v.extend(ssx3_game_mem::typed());
    v.extend_from_slice(game::native_audit_ai_early::TYPED);
    v.extend_from_slice(game::native_audit_ai_rider::TYPED);
    v.extend_from_slice(game::native_audit_animation::TYPED);
    v.extend_from_slice(game::native_audit_core::TYPED);
    v.extend_from_slice(game::native_audit_extra_1::TYPED);
    v.extend_from_slice(game::native_audit_extra_3::TYPED);
    v.extend_from_slice(game::native_audit_extra_4::TYPED);
    v.extend_from_slice(game::native_audit_fx::TYPED);
    // Keep host menu-layout lifetime around the area's native renderer.
    let render = v[n_before_areas..]
        .iter_mut()
        .find(|entry| entry.0 == native_fe::UI_STATE_RENDER)
        .expect("native FE UIState_Render entry missing");
    render.1 = native_fe::ui_state_render;
    // Debug aid: `SSX3_SKIP_TYPED=lo-hi,..` (hex) leaves the typed replacements in those
    // address ranges out, so the register-level bodies installed above run instead.
    if let Ok(spec) = std::env::var("SSX3_SKIP_TYPED") {
        let ranges: Vec<(u32, u32)> = spec
            .split(',')
            .filter_map(|r| {
                let (a, b) = r.split_once('-')?;
                Some((
                    u32::from_str_radix(a, 16).ok()?,
                    u32::from_str_radix(b, 16).ok()?,
                ))
            })
            .collect();
        let keep = n_before_areas;
        let area = v.split_off(keep);
        v.extend(
            area.into_iter()
                .filter(|e| !ranges.iter().any(|&(a, b)| e.0 >= a && e.0 < b)),
        );
    }
    v
}

/// Per-child menu draw hook: maps the child's draws to its dynamic-layout part and
/// extends the path of a snowflake while the child renders.
fn menu_group_child(c: &mut ssx3_ee_rt::Cpu, node: u32, x: f32, y: f32) -> Box<dyn std::any::Any> {
    let part = menu_layout::part(c, node);
    let flake = menu_flakes::icon(c, node, (x, y));
    Box::new((part, flake))
}

/// Install the replacements (call once at boot, before guest code runs).
/// `SSX3_NO_OVERRIDES=1` keeps the generated bodies everywhere (A/B checks);
/// `SSX3_OVERRIDES=addr,addr` installs only the listed ones,
/// `SSX3_SKIP_OVERRIDES=addr,addr` all but the listed ones.
/// Returns how many were installed.
pub fn install() -> usize {
    if ssx3_core::config::var_os("SSX3_NO_OVERRIDES").is_some() {
        return 0;
    }
    let only: Option<Vec<u32>> = ssx3_core::config::var("SSX3_OVERRIDES").map(|s| {
        s.split(',')
            .filter_map(|a| u32::from_str_radix(a.trim().trim_start_matches("0x"), 16).ok())
            .collect()
    });
    // `SSX3_SKIP_OVERRIDES=addr,addr`: all but these (bisecting a wave).
    let skip: Vec<u32> = ssx3_core::config::var("SSX3_SKIP_OVERRIDES")
        .map(|s| {
            s.split(',')
                .filter_map(|a| u32::from_str_radix(a.trim().trim_start_matches("0x"), 16).ok())
                .collect()
        })
        .unwrap_or_default();
    let shadow = shadow::wanted();
    let mut n = 0;
    for (addr, f, name) in overrides() {
        if only.as_ref().is_some_and(|o| !o.contains(&addr)) || skip.contains(&addr) {
            continue;
        }
        // (`SSX3_SHADOW`: the replacement checked against the generated
        // body at run time, `shadow.rs`.)
        let f = match &shadow {
            Some(list) if list.as_ref().is_none_or(|l| l.contains(&addr)) => {
                shadow::wrap(addr, name, f).unwrap_or(f)
            }
            _ => f,
        };
        assert!(
            ssx3_ee::set_override(addr, f),
            "{name} ({addr:#x}) has no override slot: list it in crates/ssx3-game/overrides.txt and rerun recomp-ee"
        );
        n += 1;
    }
    ssx3_game_main::gameload::set_fade_cover(menu_layout::fade);
    ssx3_game_ui::uiengine::set_group_child_hook(menu_group_child);
    #[cfg(feature = "render")]
    ssx3_game_object::draw_packets::set_packet_link(render::record_link);
    n
}

#[cfg(test)]
mod tests {
    #[test]
    /// No function of the EE code is left to its generated body: every one that
    /// has an override slot (`generated/ee-symbols.tsv`) has a registered
    /// replacement in `overrides()`. The game runs on the hand-written code only.
    fn every_function_has_a_port() {
        let installed: std::collections::HashSet<u32> =
            super::overrides().into_iter().map(|(a, _, _)| a).collect();
        let mut missing = Vec::new();
        for line in include_str!("../../../generated/ee-symbols.tsv").lines() {
            let cols: Vec<&str> = line.split('\t').collect();
            if line.starts_with('#') || cols.len() < 5 || !cols[3].contains('o') {
                continue;
            }
            let addr = u32::from_str_radix(cols[1], 16).unwrap();
            if !installed.contains(&addr) {
                missing.push(format!("{addr:#x} {}", cols[4]));
            }
        }
        assert!(missing.is_empty(), "functions without a port: {missing:?}");
    }

    #[test]
    /// Every enabled replacement is listed in overrides.txt (the file may list
    /// more: packages not enabled in this build).
    fn overrides_txt_matches_table() {
        let txt: Vec<u32> = include_str!("../overrides.txt")
            .lines()
            .filter_map(|l| {
                let w = l.split('#').next()?.split_whitespace().next()?;
                u32::from_str_radix(w.trim_start_matches("0x"), 16).ok()
            })
            .collect();
        for (a, _, name) in super::overrides() {
            assert!(
                txt.contains(&a),
                "{name} ({a:#x}) is not listed in overrides.txt"
            );
        }
    }
}

#[cfg(test)]
mod rider_matrix_test {
    use crate::difftest::*;

    #[test]
    fn rider_build_world_matrix() {
        check(
            ssx3_ee::s00::f_0011e098__generated,
            crate::rider::build_world_matrix,
            300,
            &|c, seed| {
                let mut r = Rng(0x9e37_79b9_7f4a_7c15 ^ seed as u64);
                c.g[4][0] = DATA as u64;
                put_vec(
                    c,
                    DATA + 0x110,
                    [r.f32(1e5), r.f32(1e5), r.f32(1e5), r.f32(2.0)],
                );
                put_vec(
                    c,
                    DATA + 0x120,
                    [r.f32(1.0), r.f32(1.0), r.f32(1.0), r.f32(1.0)],
                );
                for reg in 1..32 {
                    let v = [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()];
                    c.bus.plat.set_vf(reg, v);
                }
            },
        );
    }
}
