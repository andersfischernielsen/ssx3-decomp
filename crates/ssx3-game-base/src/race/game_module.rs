//! `cGame`, the game module (0x22c bytes, allocation "GameModule", `App+0x84`): the subsystem
//! pointers, the stream/pause words and the game-flow state machine
//! (`target/gate/native/n46/fields-GameModule.md`).
//!
//! The 16 embedded game-flow state objects (`0xb0..0x1fc`) are objects of their own: their
//! methods get `this` = `module + offset`, and `mPrevState`/`mCurrentState`/the preloading state
//! (`+0x1fc`/`+0x200`/`+0x204`) hold those addresses. They stay outside this struct (a skip range)
//! until they are typed themselves. The `AppModule` base (`+0` vtable, `+4` fade timer, `+8` exit
//! request) stays guest too: virtual calls load their targets through the vtable, and the base
//! methods (`AppModule_UpdateFade`, `_RenderFade`, `_TryExit`, the base ctor) serve every app
//! module, the untyped front-end ones as well.
//!
//! The renderer reads the module (`ssx3_render::world_casters`: the Nash and World pointers for
//! the shadow casters) from its frame snapshot, so the view is written back before each one.

ssx3_ee_rt::guest_struct! {
    /// The game module.
    pub struct GameModule: 0x22c {
        0x00c => pub ai: u32,
        0x010 => pub world: u32,
        0x014 => pub sky_box: u32,
        0x018 => pub fog_man: u32,
        0x01c => pub lens_fx_man: u32,
        0x020 => pub nash: u32,
        0x024 => pub debug_font: u32,
        0x028 => pub replay: u32,
        0x02c => pub fx_loader: u32,
        0x030 => pub wscript_man: u32,
        0x034 => pub playback_man: u32,
        0x038 => pub crowd_man_2d: u32,
        0x03c => pub crowd_man_3d: u32,
        0x040 => pub multi_particle_man: u32,
        0x044 => pub surf_prop_cache: u32,
        0x048 => pub ui_engine: u32,
        0x04c => pub world_sound: u32,
        0x050 => pub ai_visual_effects_man: u32,
        0x054 => pub visual_effects_man: u32,
        0x058 => pub stats_man: u32,
        0x05c => pub transition_man: [u32; 2],
        0x064 => pub cut_scene_transition_man: u32,
        0x068 => pub splash_manager: [u32; 2],
        0x070 => pub flag_manager: u32,
        0x074 => pub snow_fall: u32,
        0x078 => pub section_man: u32,
        0x07c => pub input_sync: u32,
        0x080 => pub pause_state: i32,
        0x084 => pub view_man: u32,
        0x088 => pub instance_man: u32,
        0x08c => pub occlusion_man: u32,
        0x090 => pub world_light_man: u32,
        0x094 => pub load_indicator: u32,
        0x098 => pub stream_pause: u32,
        0x09c => pub stream_paused: i32,
        0x0a0 => pub flush_streamer: i32,
        0x0a4 => pub menu_sys: u32,
        0x0a8 => pub track_big_file: u32,
        0x0ac => pub update_tick: i32,
        0x1fc => pub prev_state: u32,
        0x200 => pub current_state: u32,
        0x204 => pub preloading_state: u32,
        0x208 => pub pending_preload_state_id: i32,
        0x20c => pub preload_state_id: i32,
        0x210 => pub pending_state_id: i32,
        0x214 => pub current_state_id: i32,
        0x218 => pub prev_state_id: i32,
        0x21c => pub pending_state_startup: i32,
        0x220 => pub box_texture_id: i32,
        0x224 => pub controller_unplugged: i32,
        0x228 => pub pause_owner: i32,
    }
    skip [(0x0, 0xc), (0xb0, 0x14c)]
    snapshot: true
}

impl GameModule {
    /// The first embedded game-flow state object.
    pub const STATES: u32 = 0xb0;
    /// One past the last state object.
    pub const STATES_END: u32 = 0x1fc;

    /// Sets [`GameModule::world`] of the module at `module`, in guest RAM too. Plugins find a course
    /// from here (the word at `module + 0x10`), and they look before the load's first frame.
    pub fn set_world(c: &mut ssx3_ee_rt::Cpu, module: u32, world: u32) {
        c.object::<GameModule>(module).world = world;
        c.sync_object(module);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn layout() {
        super::GameModule::check_layout();
        assert_eq!(super::GameModule::SIZE, 0x22c);
    }
}
