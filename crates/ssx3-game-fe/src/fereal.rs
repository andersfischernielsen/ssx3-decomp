//! Front-end module lifecycle and menu callbacks.

use crate::abi;
use crate::call::{Flow, Unwound};
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::A0;
use ssx3_ee_rt::cpu::reg::{GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::anim::{read_database, with_database};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::input::read_input;
use ssx3_game_base::scratch::lend;

#[cfg(test)]
macro_rules! unary_value_adapter {
    ($adapter:ident, $body:ident) => {
        fn $adapter(c: &mut Cpu) {
            let this = abi::arg64(c, 0);
            let ra = c.g[RA][0];
            if let Ok(result) = $body(c, this) {
                c.g[V0][0] = result;
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

mod module {
    pub const VTABLE: u32 = 0;
    pub const PAD_MASK: u32 = 8;
    pub const CUSTOM: u32 = 0xb5ab0;
    pub const SOUND: u32 = 0xb5abc;
    pub const BOOT_PLAYER: u32 = 0xb5ad4;
    pub const BOOT_SKIPPABLE: u32 = 0xb5ad8;
    pub const BOOT_FINISHED: u32 = 0xb5adc;
    pub const PREVIEWS: u32 = 0xb0;
    pub const FILE_CACHE: u32 = 0x1a70;
    pub const UI: u32 = 0x0c;
    pub const CAMERA: u32 = 0x10;
    pub const CAMERA_VTABLE: u32 = 0xa0;
    pub const HAS_INPUT: u32 = 8;
}

const MODULE_VTABLE: u32 = 0x0046_d7c0;
const HASH: u32 = 0x0031_7670;
const EXIT_EVENT: u32 = 0x0045_fff8;
const CUSTOM_STATE: u32 = 0x10;
const STATE_VTABLE: u32 = 8;
const START_FADE_SLOT: u32 = 0xc0;
const SOUND_DTOR: u32 = 0x0026_39b0;
const CUSTOM_DTOR: u32 = 0x0026_3678;
const BASE_MODULE_DTOR: u32 = 0x0019_57d0;
const BASE_TRY_EXIT: u32 = 0x0023_1cf0;
const MOVIE_DTOR: u32 = 0x0025_3418;
const FREE_FLOW: u32 = 0x001a_06b0;
const UNLOAD_ANIM: u32 = 0x001a_2bc0;
const UNLOAD_PREVIEWS: u32 = 0x001a_04c8;
const CACHE_SHUTDOWN: u32 = 0x0019_cf40;
const RELEASE_FE_RESOURCES: u32 = 0x0038_adb0;
const FE_RESOURCES: u32 = 0x0050_47f8;
const GET_AUDIO: u32 = 0x0028_b180;
const AUDIO_PURGE: u32 = 0x0028_6200;
const GRAPHICS_VTABLE: u32 = 0x10d8;
const WAIT_IDLE_SLOT: u32 = 0x98;
const APP_FE: u32 = 0x7c;
const APP_UI: u32 = 0x80;
const APP_GP: i32 = -0x848;
const GRAPHICS_GP: i32 = -0x854;
const MOVIE_FLAGS_GP: i32 = -0x1724;
const FLOW_GP: i32 = 0x1d90;
const BANKS_GP: i32 = 0xd08;
const ANIM_MAP_GP: i32 = 0xd8c;
const UNREGISTER_BANK: u32 = 0x0031_4fe8;
const FREE_CHANNEL_CACHES: u32 = 0x0031_1110;
const DATA_SOURCE_DTOR: u32 = 0x0031_12c8;
const SOUND_BASE_CTOR: u32 = 0x0039_e288;
const FE_SOUND_VTABLE: u32 = 0x0046_9348;
const OV_SOUND_VTABLE: u32 = 0x0046_9318;
const SOUND_ACTIVE: u32 = 4;
const CUSTOM_BASE_VTABLE: u32 = 0x0046_dd28;
const CUSTOM_VTABLE_FIELD: u32 = 4;
const DELETE: u32 = 0x0031_7e50;
const BASE_MODULE_CTOR: u32 = 0x0019_56f8;
const CUSTOM_MEMBER_CTOR: u32 = 0x0026_3660;
const SOUND_MEMBER_CTOR: u32 = 0x0026_3998;
const RESTART_GP: i32 = -0x1738;
const GET_BACKEND: u32 = 0x0014_dc80;
const RESET_INTERFACE: u32 = 0x0014_de28;
const MEMSET: u32 = 0x003e_6448;
const SAVED_MENU: u32 = 0x0053_08b8;
const SET_BE_STATE: u32 = 0x0014_de68;
const RESET_GRAPHICS: u32 = 0x0036_9ff8;
const MUSIC_GAIN_FOCUS: u32 = 0x0019_5e58;
const APP_MUSIC: u32 = 0x8c;
const MENU_COUNTER_GP: i32 = 0x1234;
const MENU_MODE_GP: i32 = 0x14e8;
const MENU_REQUEST_GP: i32 = 0x12d8;
const SET_CLEAR_COLOR_SLOT: u32 = 0x78;
const FLOW_INIT: u32 = 0x001a_0648;
const LOAD_START_STATE_SLOT: u32 = 0x40;
const ALLOCATE: u32 = 0x0031_7d70;
const BACKGROUND_NAME: u32 = 0x0046_1358;
const BACKGROUND_VTABLE: u32 = 0x0046_bc58;
const STATE_INIT_SLOT: u32 = 0x20;
const UI_STACK: u32 = 0x18;
const PUSH_EXPLICIT: u32 = 0x0039_f238;
const PUSH_STATE: u32 = 0x0039_f400;
const START_STATE_GP: i32 = -0x172c;
const IN_LODGE_GP: i32 = -0x1718;
const TITLE_NAME: u32 = 0x0045_e290;
const TITLE_CTOR: u32 = 0x0019_4738;
const LODGE_NAME: u32 = 0x0046_1188;
const LODGE_CTOR: u32 = 0x001f_3700;
const ONLINE_NAME: u32 = 0x0046_1370;
const ONLINE_CTOR: u32 = 0x001d_5038;
const WORLD_GP: i32 = -0x204;
const RENDERER_GP: i32 = -0x238;
const WORLD_RENDER_SCENE: u32 = 0x6c;
const SET_RENDER_SCENE: u32 = 0x0025_5cc8;
const PARTICLES_GP: i32 = 0x304;
const PARTICLES_CLEAR: u32 = 0x0026_6e88;
const PARTICLES_RESET: u32 = 0x0026_6df8;
const EFFECTS_GP: i32 = -0xc8;
const ENABLE_EFFECTS: u32 = 0x0025_b6d8;
const APP_BACKEND: u32 = 0x78;
const GET_INTERFACE: u32 = 0x0014_dd58;
const RESET_ONLINE: u32 = 0x0014_eca0;
const PLAY_UI_SOUND: u32 = 0x0029_4f78;
const UI_STATE_CTOR: u32 = 0x0039_e2a0;
const SELECT_MULTI_VTABLE: u32 = 0x0046_9248;
const STATE_CODE: u32 = 0x0c;
const BASE_UPDATE: u32 = 0x0023_1d18;
const MOVIE_CTOR: u32 = 0x0025_33c8;
const MOVIE_NAME: u32 = 0x0046_1320;
const AUDIO_SUSPEND: u32 = 0x002b_3a70;
const AUDIO_RESUME: u32 = 0x002b_3a98;
const AUDIO_MUSIC: u32 = 0x118;
const MOVIE_CURRENT_GP: i32 = -0x1720;
const MOVIE_INTRO_NAME_GP: i32 = -0x1710;
const MOVIE_ALT_NAME_GP: i32 = -0x170c;
const MOVIE_BUFFERS: u32 = 0x0044_1248;
const VIDEO_SETTINGS: u32 = 0x0053_5610;
const SURROUND_ENABLED: u32 = 0x0028_9de0;
const MOVIE_PLAY: u32 = 0x0025_3860;
const MOVIE_UPDATE: u32 = 0x0025_3938;
const INPUT_PRESSED: u32 = 0x0032_0c48;
const APP_INPUTS: u32 = 0xb0;
const APP_HAS_INPUT: u32 = 4;
const APP_ASYNC: u32 = 0x11c;
const UI_UPDATE: u32 = 0x0039_8038;
const CAMERA_UPDATE_SLOT: u32 = 0x18;
const CACHE_UPDATE: u32 = 0x0019_d250;
const UPDATE_PREVIEWS: u32 = 0x001a_0608;
const UPDATE_ASYNC: u32 = 0x001a_39f0;
const UPDATE_CUSTOM: u32 = 0x0026_3828;
const UPDATE_SOUND: u32 = 0x0026_3cf0;
const UPDATE_EFFECTS: u32 = 0x0025_ac50;
const FE_ACTIVE_GP: i32 = -0x704;
const CHAR_ARCHIVE: u32 = 0x0046_1330;
const CHAR_SOURCE_NAME: u32 = 0x0046_1348;
const CHAR_SOURCE_GP: i32 = -0x1730;
const DATA_SOURCE_CTOR: u32 = 0x0031_1250;
const REGISTER_BANK: u32 = 0x0031_4f30;
const RESOLVE_ANIMS: u32 = 0x0031_50b0;

pub fn boot_movies_update(c: &mut Cpu, this: u64) -> Flow {
    if c.lw(at(this, module::BOOT_PLAYER)) != 0 {
        c.sw(at(this, module::BOOT_SKIPPABLE), 1);
    }
    if c.lw(at(this, module::BOOT_FINISHED)) != 0 {
        return Ok(());
    }
    call(c, BASE_UPDATE, &[this])?;
    if c.lw(at(this, module::BOOT_PLAYER)) == 0 && c.lw(global(c, MOVIE_FLAGS_GP)) != 0 {
        let allocation = call(c, ALLOCATE, &[0x44, MOVIE_NAME as u64, 0x100, 0])?;
        let player = call(c, MOVIE_CTOR, &[allocation])?;
        c.sw(at(this, module::BOOT_PLAYER), player);
        let audio = call(c, GET_AUDIO, &[])?;
        call(c, AUDIO_SUSPEND, &[sx(at(audio, AUDIO_MUSIC))])?;
        let mut params = ssx3_game_mem::memstd::vid_engine_player_default_open_params();
        let flags = c.lw(global(c, MOVIE_FLAGS_GP));
        c.sw(at(this, module::BOOT_SKIPPABLE), 0);
        if flags & 1 != 0 {
            params.words[0] = c.lw(MOVIE_BUFFERS) as u32;
            c.sw(global(c, MOVIE_FLAGS_GP), flags & !1);
            c.sw(global(c, MOVIE_CURRENT_GP), 1);
        } else if flags & 2 != 0 {
            params.words[0] = c.lw(MOVIE_BUFFERS + 4) as u32;
            c.sw(global(c, MOVIE_FLAGS_GP), flags & !2);
            c.sw(global(c, MOVIE_CURRENT_GP), 2);
        } else if flags & 4 != 0 {
            let backend = call(c, GET_BACKEND, &[])?;
            call(c, GET_INTERFACE, &[backend, 4])?;
            let settings = c.lw(VIDEO_SETTINGS);
            let surround = if settings >> 22 & 7 == 0 {
                let audio = call(c, GET_AUDIO, &[])?;
                call(c, SURROUND_ENABLED, &[audio])? != 0
            } else {
                false
            };
            let (buffer, name) = if surround {
                (MOVIE_BUFFERS + 8, MOVIE_INTRO_NAME_GP)
            } else {
                (MOVIE_BUFFERS + 12, MOVIE_ALT_NAME_GP)
            };
            params.words[1] = c.lw(global(c, name)) as u32;
            params.words[0] = c.lw(buffer) as u32;
            let flags = c.lw(global(c, MOVIE_FLAGS_GP));
            c.sw(global(c, MOVIE_FLAGS_GP), flags & !4);
            c.sw(global(c, MOVIE_CURRENT_GP), 4);
            c.sw(at(this, module::BOOT_SKIPPABLE), 1);
        }
        params.words[2] = 1;
        let player = c.lw(at(this, module::BOOT_PLAYER)) as u32;
        ssx3_game_mem::memstd::vid_engine_player_open_value(c, player, params)?;
        let player = c.lw(at(this, module::BOOT_PLAYER));
        call(c, MOVIE_PLAY, &[player])?;
    }
    let player = c.lw(at(this, module::BOOT_PLAYER));
    if player != 0 {
        let mut done = c.lw(player as u32) != 0;
        if !done {
            call(c, MOVIE_UPDATE, &[player])?;
            if c.lw(at(this, module::BOOT_SKIPPABLE)) != 0 {
                for index in 0..2 {
                    let app = c.lw(global(c, APP_GP));
                    let input = c.lw(at(app, APP_INPUTS + index * 4));
                    let device = read_input(c, input as u32, |i| i.pad);
                    // The pad is typed state: its block can still say no buttons.
                    if device != 0
                        && ssx3_game_input::pad::read(c, device, |pad| pad.count != 0)
                        && (call(c, INPUT_PRESSED, &[input, 0x70])? != 0
                            || call(c, INPUT_PRESSED, &[input, 0x7a])? != 0)
                    {
                        done = true;
                        break;
                    }
                }
            }
        }
        if done {
            let player = c.lw(at(this, module::BOOT_PLAYER));
            if player != 0 {
                call(c, MOVIE_DTOR, &[player, 3])?;
            }
            let flags = c.lw(global(c, MOVIE_FLAGS_GP));
            c.sw(at(this, module::BOOT_FINISHED), 1);
            c.sw(at(this, module::BOOT_SKIPPABLE), 0);
            c.sw(at(this, module::BOOT_PLAYER), 0);
            if flags == 0 {
                let audio = call(c, GET_AUDIO, &[])?;
                call(c, AUDIO_RESUME, &[sx(at(audio, AUDIO_MUSIC))])?;
            }
        }
        return Ok(());
    }
    let app = c.lw(global(c, APP_GP));
    if c.lw(at(app, APP_HAS_INPUT)) == 0 {
        let ui = c.lw(at(this, module::UI));
        call(c, UI_UPDATE, &[ui])?;
    } else {
        c.sw(at(this, module::HAS_INPUT), 1);
    }
    let table = c.lw(at(this, module::CAMERA_VTABLE)) as u32;
    let delta = c.lh(table.wrapping_add(CAMERA_UPDATE_SLOT)) as u32;
    let target = c.lw(table.wrapping_add(CAMERA_UPDATE_SLOT + 4)) as u32;
    call(
        c,
        target,
        &[sx(at(this, module::CAMERA).wrapping_add(delta))],
    )?;
    call(c, CACHE_UPDATE, &[sx(at(this, module::FILE_CACHE))])?;
    call(c, UPDATE_PREVIEWS, &[sx(at(this, module::PREVIEWS))])?;
    let app = c.lw(global(c, APP_GP));
    let manager = c.lw(at(app, APP_ASYNC));
    if manager != 0 {
        call(c, UPDATE_ASYNC, &[manager])?;
    }
    if c.lw(global(c, FE_ACTIVE_GP)) != 0 {
        call(c, UPDATE_CUSTOM, &[sx(at(this, module::CUSTOM))])?;
        call(c, UPDATE_SOUND, &[sx(at(this, module::SOUND))])?;
        let effects = c.lw(global(c, EFFECTS_GP));
        if effects != 0 {
            call(c, UPDATE_EFFECTS, &[effects])?;
        }
    }
    Ok(())
}

pub fn fe_module_load_anim_data_2(c: &mut Cpu) -> Flow {
    let mounted = ssx3_game_sys::eafile::ea_file_mount_big_value(c, CHAR_ARCHIVE, 0, 100)?;
    let allocation = call(c, ALLOCATE, &[0x18, CHAR_SOURCE_NAME as u64, 0, 0])?;
    let file = c.lw(global(c, CHAR_SOURCE_GP));
    let source = call(c, DATA_SOURCE_CTOR, &[allocation, file])?;
    let banks = c.lw(global(c, BANKS_GP));
    let map = c.lw(global(c, ANIM_MAP_GP));
    with_database(c, banks as u32, |d| d.data_sources[0] = source as u32);
    call(c, REGISTER_BANK, &[map, 0, source])?;
    let map = c.lw(global(c, ANIM_MAP_GP));
    call(c, RESOLVE_ANIMS, &[map])?;
    ssx3_game_sys::eafile::ea_file_unmount_big(c, mounted.handle, 100)?;
    Ok(())
}

fn at(this: u64, field: u32) -> u32 {
    (this as u32).wrapping_add(field)
}

fn global(c: &Cpu, offset: i32) -> u32 {
    abi::r32(c, GP).wrapping_add(offset as u32)
}

fn call(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    Ok(icall(
        c,
        target,
        &Args::whole_zeroed(&arguments[..arguments.len().min(4)], 4),
    )?
    .v0)
}

pub fn feuicustom_v03(c: &mut Cpu, this: u64, event: u64) -> Result<u64, Unwound> {
    if call(c, HASH, &[EXIT_EVENT as u64])? != event {
        return Ok(0);
    }
    let state = c.lw(at(this, CUSTOM_STATE));
    if state != 0 {
        let table = c.lw(at(state, STATE_VTABLE)) as u32;
        let delta = c.lh(table.wrapping_add(START_FADE_SLOT)) as u32;
        let target = c.lw(table.wrapping_add(START_FADE_SLOT + 4)) as u32;
        let adjusted = sx((state as u32).wrapping_add(delta));
        call(c, target, &[adjusted, 1, 0])?;
    }
    Ok(1)
}

fn feuicustom_v03_a(c: &mut Cpu) {
    let (this, event) = (abi::arg64(c, 0), abi::arg64(c, 2));
    let ra = c.g[RA][0];
    if let Ok(result) = feuicustom_v03(c, this, event) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub fn fe_module_set_player_pad_mask(c: &mut Cpu, this: u32, player: i8, mask: u8) {
    let player = player as i32 as u32;
    c.sb(
        this.wrapping_add(player).wrapping_add(module::PAD_MASK),
        mask as u64,
    );
}

fn fe_module_set_player_pad_mask_a(c: &mut Cpu) {
    let (this, player, mask) = (abi::arg(c, 0), abi::arg(c, 1) as i8, abi::arg(c, 2) as u8);
    fe_module_set_player_pad_mask(c, this, player, mask);
    abi::ret(c);
}

pub fn fe_module_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    c.sw(at(this, module::VTABLE), MODULE_VTABLE as u64);
    call(c, SOUND_DTOR, &[sx(at(this, module::SOUND)), 2])?;
    call(c, CUSTOM_DTOR, &[sx(at(this, module::CUSTOM)), 2])?;
    call(c, BASE_MODULE_DTOR, &[this, flags])?;
    Ok(())
}

// Hold 0x001a1d50: fe_module_dtor omits unproved a2/a3 at the base
// destructor (0x001957d0). Boundary prototype: tests::fe_module_dtor_boundary.
#[cfg(test)]
fn fe_module_dtor_a(c: &mut Cpu) {
    let (this, flags) = (abi::arg64(c, 0), abi::arg64(c, 1));
    let ra = c.g[RA][0];
    if fe_module_dtor(c, this, flags).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub fn femodule_try_exit(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    if call(c, BASE_TRY_EXIT, &[this])? == 0 {
        return Ok(0);
    }
    let player = c.lw(at(this, module::BOOT_PLAYER));
    if player != 0 {
        call(c, MOVIE_DTOR, &[player, 3])?;
        c.sw(at(this, module::BOOT_PLAYER), 0);
    }
    c.sw(at(this, module::BOOT_SKIPPABLE), 0);
    c.sw(global(c, MOVIE_FLAGS_GP), 0);
    c.sw(at(this, module::BOOT_FINISHED), 0);
    let flow = sx(global(c, FLOW_GP));
    call(c, FREE_FLOW, &[flow])?;
    Ok(1)
}

pub fn fe_module_unload(c: &mut Cpu, this: u64) -> Flow {
    let graphics = c.lw(global(c, GRAPHICS_GP));
    let table = c.lw(at(graphics, GRAPHICS_VTABLE)) as u32;
    let delta = c.lh(table.wrapping_add(WAIT_IDLE_SLOT)) as u32;
    let target = c.lw(table.wrapping_add(WAIT_IDLE_SLOT + 4)) as u32;
    call(c, target, &[sx((graphics as u32).wrapping_add(delta))])?;
    call(c, UNLOAD_ANIM, &[this])?;
    call(c, UNLOAD_PREVIEWS, &[sx(at(this, module::PREVIEWS))])?;
    call(c, CACHE_SHUTDOWN, &[sx(at(this, module::FILE_CACHE))])?;
    call(c, RELEASE_FE_RESOURCES, &[FE_RESOURCES as u64])?;
    let app = c.lw(global(c, APP_GP));
    c.sw(at(app, APP_UI), 0);
    c.sw(at(app, APP_FE), 0);
    let audio = call(c, GET_AUDIO, &[])?;
    call(c, AUDIO_PURGE, &[audio])?;
    Ok(())
}

pub fn femodule_unload_anim_data(c: &mut Cpu) -> Flow {
    let banks = c.lw(global(c, BANKS_GP));
    // The bank pointer as `lw` loads it (sign-extended).
    let bank = read_database(c, banks as u32, |d| d.data_sources[0]) as i32 as i64 as u64;
    if bank != 0 {
        let map = c.lw(global(c, ANIM_MAP_GP));
        call(c, UNREGISTER_BANK, &[map, bank])?;
        let banks = c.lw(global(c, BANKS_GP));
        with_database(c, banks as u32, |d| d.data_sources[0] = 0);
        call(c, FREE_CHANNEL_CACHES, &[banks])?;
        call(c, DATA_SOURCE_DTOR, &[bank, 3])?;
    }
    Ok(())
}

fn sound_ctor(c: &mut Cpu, this: u64, table: u32) -> Result<u64, Unwound> {
    call(c, SOUND_BASE_CTOR, &[this])?;
    c.sw(at(this, SOUND_ACTIVE), 0);
    c.sw(this as u32, table as u64);
    Ok(this)
}

pub fn feui_sound_ctor(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    sound_ctor(c, this, FE_SOUND_VTABLE)
}

pub fn ovui_sound_ctor(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    sound_ctor(c, this, OV_SOUND_VTABLE)
}

macro_rules! unary_void_adapter {
    ($adapter:ident, $body:ident) => {
        #[cfg(test)]
        fn $adapter(c: &mut Cpu) {
            let this = abi::arg64(c, 0);
            let ra = c.g[RA][0];
            if $body(c, this).is_ok() {
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

// Hold 0x001a2128: femodule_try_exit omits unproved a2/a3 at the movie
// destructor (0x00253418). Boundary prototype: tests::femodule_try_exit_boundary.
#[cfg(test)]
unary_value_adapter!(femodule_try_exit_a, femodule_try_exit);
// Hold 0x001a2190: fe_module_unload omits the unproved CacheShutdown
// (0x0019cf40).a3 and PreviewUnload (0x0019eba0).a3 via 0x001a04c8.
// Boundary prototype: tests::fe_module_unload_boundary.
unary_void_adapter!(fe_module_unload_a, fe_module_unload);
fn feui_sound_ctor_a(c: &mut Cpu) {
    adapt(c, feui_sound_ctor_a_entry)
}

fn feui_sound_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(feui_sound_ctor(c, this)?))
}

fn ovui_sound_ctor_a(c: &mut Cpu) {
    adapt(c, ovui_sound_ctor_a_entry)
}

fn ovui_sound_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ovui_sound_ctor(c, this)?))
}

// Hold 0x001a2bc0: femodule_unload_anim_data omits unproved a1 at
// FreeChanCaches (0x00311110); its compatibility lane is not yet a closed
// consumer contract. Boundary prototype: tests::femodule_unload_anim_data_boundary.
#[cfg(test)]
fn femodule_unload_anim_data_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if femodule_unload_anim_data(c).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub fn feui_custom_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    c.sw(at(this, CUSTOM_VTABLE_FIELD), CUSTOM_BASE_VTABLE as u64);
    if flags & 1 != 0 {
        call(c, DELETE, &[this])?;
    }
    Ok(())
}

fn feui_custom_dtor_a(c: &mut Cpu) {
    let (this, flags) = (abi::arg64(c, 0), abi::arg64(c, 1));
    let ra = c.g[RA][0];
    if feui_custom_dtor(c, this, flags).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub fn fe_module_ctor(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    call(c, BASE_MODULE_CTOR, &[this])?;
    c.sw(at(this, module::VTABLE), MODULE_VTABLE as u64);
    call(c, CUSTOM_MEMBER_CTOR, &[sx(at(this, module::CUSTOM))])?;
    call(c, SOUND_MEMBER_CTOR, &[sx(at(this, module::SOUND))])?;
    c.sw(at(this, module::BOOT_FINISHED), 0);
    c.sw(at(this, module::BOOT_PLAYER), 0);
    c.sw(at(this, module::BOOT_SKIPPABLE), 0);
    Ok(this)
}

// Only this external SetClearColor call needs a pointer to a temporary RGB
// triple. The caller's locals remain Rust values, not a historical guest frame.
fn set_clear_color(c: &mut Cpu, graphics: u64, rgb: [u32; 3]) -> Flow {
    let table = c.lw(at(graphics, GRAPHICS_VTABLE)) as u32;
    let delta = c.lh(table.wrapping_add(SET_CLEAR_COLOR_SLOT)) as u32;
    let target = c.lw(table.wrapping_add(SET_CLEAR_COLOR_SLOT + 4)) as u32;
    lend(c, 16, |c, buffer| {
        for (i, value) in rgb.into_iter().enumerate() {
            c.sw(buffer.wrapping_add(i as u32 * 4), value as u64);
        }
        call(
            c,
            target,
            &[sx((graphics as u32).wrapping_add(delta)), sx(buffer)],
        )
    })?;
    Ok(())
}

pub fn fe_module_enter(c: &mut Cpu, this: u64) -> Flow {
    if c.lw(global(c, RESTART_GP)) != 0 {
        for index in 0..3 {
            let backend = call(c, GET_BACKEND, &[])?;
            call(c, RESET_INTERFACE, &[backend, index])?;
        }
        call(c, MEMSET, &[SAVED_MENU as u64, 0, 0x20])?;
        c.sw(global(c, RESTART_GP), 0);
    }
    c.sw(at(this, module::BOOT_FINISHED), 0);
    c.sw(at(this, module::BOOT_SKIPPABLE), 0);
    call(c, SET_BE_STATE, &[0])?;
    let graphics = c.lw(global(c, GRAPHICS_GP));
    call(c, RESET_GRAPHICS, &[graphics])?;
    let app = c.lw(global(c, APP_GP));
    let music = c.lw(at(app, APP_MUSIC));
    call(c, MUSIC_GAIN_FOCUS, &[music])?;
    for offset in [MENU_COUNTER_GP, MENU_MODE_GP, MENU_REQUEST_GP] {
        c.sw(global(c, offset), 0);
    }
    let graphics = c.lw(global(c, GRAPHICS_GP));
    set_clear_color(c, graphics, [0; 3])?;
    let flow = sx(global(c, FLOW_GP));
    call(c, FLOW_INIT, &[flow, 0x56])?;
    let table = c.lw(at(this, module::VTABLE)) as u32;
    let delta = c.lh(table.wrapping_add(LOAD_START_STATE_SLOT)) as u32;
    let target = c.lw(table.wrapping_add(LOAD_START_STATE_SLOT + 4)) as u32;
    call(c, target, &[sx((this as u32).wrapping_add(delta))])?;
    Ok(())
}

fn fe_module_ctor_a(c: &mut Cpu) {
    adapt(c, fe_module_ctor_a_entry)
}

fn fe_module_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(fe_module_ctor(c, this)?))
}

// Hold 0x001a1dc0: fe_module_enter omits unproved a3 at ResetProfile
// (0x0014de28) and SetPhase (0x0014de68).
// Boundary prototype: tests::fe_module_enter_boundary.
unary_void_adapter!(fe_module_enter_a, fe_module_enter);
// 0x001a27a0: the update continuations (UIEngine_Update 0x398038, FEAsyncManager_Update 0x1a39f0,
// Net_UpdateConnect 0x263828, Net_UpdateGameSetup 0x263cf0, FEModule_UpdateRiderPreviews 0x1a0608
// with its per-preview 0x19f138, LobbyMan_Update 0x25ac50) are all typed and read only `this`
// (a0): their adapters take `arg64(c, 0)` alone, so the stale a1..a3 lanes the old body left are
// dead and `call` zeroing them changes nothing observable (a2/a3 of 0x398038 and 0x1a39f0 are
// also closed in docs/porting/main-dropped-args.tsv). Boundary: tests::boot_movies_update_boundary.
fn boot_movies_update_a(c: &mut Cpu) {
    adapt(c, boot_movies_update_a_entry)
}

fn boot_movies_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    boot_movies_update(c, this)?;
    Ok(Out::VOID)
}

fn fe_module_load_anim_data_2_a(c: &mut Cpu) {
    adapt(c, fe_module_load_anim_data_2_a_entry)
}

fn fe_module_load_anim_data_2_a_entry(c: &mut Cpu, _: &Args) -> Done {
    fe_module_load_anim_data_2(c)?;
    Ok(Out::VOID)
}

fn push_initial_state(c: &mut Cpu, this: u64, size: u64, name: u32, constructor: u32) -> Flow {
    let allocation = call(c, ALLOCATE, &[size, name as u64, 0, 0])?;
    let owner = c.lw(at(this, module::UI));
    let state = call(c, constructor, &[allocation, owner])?;
    let owner = c.lw(at(this, module::UI));
    call(c, PUSH_STATE, &[sx(at(owner, UI_STACK)), state])?;
    Ok(())
}

pub fn cfe_real_fe_load_start_state(c: &mut Cpu, this: u64) -> Flow {
    let background = call(c, ALLOCATE, &[0x48, BACKGROUND_NAME as u64, 0, 0])?;
    let owner = c.lw(at(this, module::UI));
    crate::festatetransition::background_ctor(c, background, owner)?;
    let delta = c.lh(BACKGROUND_VTABLE + STATE_INIT_SLOT) as u32;
    let target = c.lw(BACKGROUND_VTABLE + STATE_INIT_SLOT + 4) as u32;
    call(c, target, &[sx((background as u32).wrapping_add(delta))])?;
    let owner = c.lw(at(this, module::UI));
    call(c, PUSH_EXPLICIT, &[sx(at(owner, UI_STACK)), background])?;
    let start = c.lw(global(c, START_STATE_GP));
    match start {
        0 => {
            c.sw(global(c, IN_LODGE_GP), 0);
            push_initial_state(c, this, 0x4c, TITLE_NAME, TITLE_CTOR)?;
        }
        0x27 => {
            c.sw(global(c, IN_LODGE_GP), 1);
            push_initial_state(c, this, 0x58, LODGE_NAME, LODGE_CTOR)?;
            c.sw(global(c, START_STATE_GP), 0);
        }
        0x34 => {
            c.sw(global(c, IN_LODGE_GP), 0);
            push_initial_state(c, this, 0x6d4, ONLINE_NAME, ONLINE_CTOR)?;
            let world = c.lw(global(c, WORLD_GP));
            let renderer = c.lw(global(c, RENDERER_GP));
            let scene = c.lw(at(world, WORLD_RENDER_SCENE));
            call(c, SET_RENDER_SCENE, &[renderer, scene])?;
            let particles = c.lw(global(c, PARTICLES_GP));
            call(c, PARTICLES_CLEAR, &[particles])?;
            let particles = c.lw(global(c, PARTICLES_GP));
            call(c, PARTICLES_RESET, &[particles])?;
            let effects = c.lw(global(c, EFFECTS_GP));
            call(c, ENABLE_EFFECTS, &[effects, 1])?;
            let app = c.lw(global(c, APP_GP));
            let backend = c.lw(at(app, APP_BACKEND));
            let online = call(c, GET_INTERFACE, &[backend, 7])?;
            call(c, RESET_ONLINE, &[online, 0])?;
            for index in 1..3 {
                let backend = call(c, GET_BACKEND, &[])?;
                call(c, RESET_INTERFACE, &[backend, index])?;
            }
            c.sw(global(c, START_STATE_GP), 0);
        }
        _ => {}
    }
    Ok(())
}

// Hold 0x001a2c40: cfe_real_fe_load_start_state's online path omits unproved
// CommClose (0x00255cc8).a2/a3 and ResetProfile (0x0014de28).a3.
// Boundary prototype: tests::cfe_real_fe_load_start_state_boundary.
unary_void_adapter!(cfe_real_fe_load_start_state_a, cfe_real_fe_load_start_state);

fn ui_sound(c: &mut Cpu, selection: u32, sounds: [u64; 6]) -> Flow {
    let Some(&sound) = selection
        .checked_sub(1)
        .and_then(|i| sounds.get(i as usize))
    else {
        return Ok(());
    };
    let audio = call(c, GET_AUDIO, &[])?;
    call(c, PLAY_UI_SOUND, &[audio, sound])?;
    Ok(())
}

pub fn ovui_sound_v02(c: &mut Cpu, selection: u32) -> Flow {
    ui_sound(c, selection, [11, 12, 10, 13, 9, 9])
}

pub fn fe_ui_sound_v02(c: &mut Cpu, selection: u32) -> Flow {
    ui_sound(c, selection, [2, 3, 1, 4, 0, 0])
}

fn ovui_sound_v02_a(c: &mut Cpu) {
    adapt(c, ovui_sound_v02_a_entry)
}

fn ovui_sound_v02_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let selection = a.w(1);
    ovui_sound_v02(c, selection)?;
    Ok(Out::VOID)
}

fn fe_ui_sound_v02_a(c: &mut Cpu) {
    adapt(c, fe_ui_sound_v02_a_entry)
}

fn fe_ui_sound_v02_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let selection = a.w(1);
    fe_ui_sound_v02(c, selection)?;
    Ok(Out::VOID)
}

pub fn fe_screen_sel_multi_ctor(c: &mut Cpu, this: u64, owner: u64) -> Result<u64, Unwound> {
    call(c, UI_STATE_CTOR, &[this, owner])?;
    c.sw(at(this, STATE_CODE), 0x16);
    c.sw(at(this, STATE_VTABLE), SELECT_MULTI_VTABLE as u64);
    Ok(this)
}

fn fe_screen_sel_multi_ctor_a(c: &mut Cpu) {
    let (this, owner) = (abi::arg64(c, 0), abi::arg64(c, 1));
    let ra = c.g[RA][0];
    if let Ok(result) = fe_screen_sel_multi_ctor(c, this, owner) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub fn feui_custom_v02_001dcca8(c: &mut Cpu) {
    abi::ret(c);
}

/// FEUISound_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_feui_sound_ctor_a(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001a2e20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(feui_sound_ctor_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let this = ssx3_ee_rt::cpu::sx(x0);
        let ra = c.g[RA][0];
        if let Ok(result) = feui_sound_ctor(c, this) {
            c.g[V0][0] = result;
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// OVUISound_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ovui_sound_ctor_a(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001a2f38;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(ovui_sound_ctor_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let this = ssx3_ee_rt::cpu::sx(x0);
        let ra = c.g[RA][0];
        if let Ok(result) = ovui_sound_ctor(c, this) {
            c.g[V0][0] = result;
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// FEModule_LoadAnimData called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_fe_module_load_anim_data_2_a(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001a2b00;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(fe_module_load_anim_data_2_a)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        if fe_module_load_anim_data_2(c).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x001a_07c8, feuicustom_v03_a, "FEUICustom_v03"),
    (
        0x001a_1cb8,
        fe_module_set_player_pad_mask_a,
        "FEModule_SetPlayerPadMask",
    ),
    (0x001a_2e20, feui_sound_ctor_a, "FEUISound_ctor"),
    (0x001a_2f38, ovui_sound_ctor_a, "OVUISound_ctor"),
    (0x001d_cc78, feui_custom_dtor_a, "FEUICustom_dtor"),
    (0x001a_1ce8, fe_module_ctor_a, "FEModule_ctor"),
    (0x001a_2f70, ovui_sound_v02_a, "OVUISound_v02"),
    (0x001a_2e58, fe_ui_sound_v02_a, "FEUISound_v02"),
    (
        0x001a_3050,
        fe_screen_sel_multi_ctor_a,
        "FEScreenSelMulti_ctor",
    ),
    (0x001d_cca8, feui_custom_v02_001dcca8, "FEUICustom_v02"),
    (
        0x001a_2b00,
        fe_module_load_anim_data_2_a,
        "FEModule_LoadAnimData",
    ),
    (0x001a_27a0, boot_movies_update_a, "ssx_BootMoviesUpdate"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{self, DATA};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3};

    const GATE: u32 = DATA + 0x3f140;
    const MAGIC: u32 = 0x6e13_0005;
    const BASE: u32 = DATA + 0x280000;
    const THIS: u32 = BASE + 0x1000;
    const STATE: u32 = BASE + 0x1800;
    const OTHER_STATE: u32 = BASE + 0x1c00;
    const TABLE: u32 = BASE + 0x2000;
    const COUNT: u32 = BASE;
    const UNWIND: u32 = BASE + 4;
    const ANSWER: u32 = BASE + 8;
    const MUTATE: u32 = BASE + 16;
    const RESULT: u32 = BASE + 24;
    const JOURNAL: u32 = BASE + 0x4000;
    const RETURN_PC: u32 = 0xfeed_1305;
    const TRANSITION_VTABLE: u32 = 0x0046_bb88;
    const START_FADE: u32 = 0x0019_46a8;
    const EXIT_THIS: u32 = THIS - module::BOOT_PLAYER;
    const APP: u32 = BASE + 0x3000;
    const OTHER_APP: u32 = BASE + 0x3400;
    const GRAPHICS: u32 = BASE + 0x8000;
    const BANKS: u32 = BASE + 0xb000;
    const OTHER_BANKS: u32 = BASE + 0xb100;
    const BANK: u32 = BASE + 0xb200;
    const GRAPHICS_REAL_TABLE: u32 = 0x0049_3260;
    const WAIT_IDLE: u32 = 0x0036_9c28;
    const SET_CLEAR_COLOR: u32 = 0x0038_9098;
    const LOAD_START_STATE: u32 = 0x001a_2c40;
    const ENTRY_WORD: u32 = BASE + 32;
    const ALLOCATION: u32 = BASE + 40;
    const SECOND_ALLOCATION: u32 = BASE + 48;
    const CONSTRUCTOR_RESULT: u32 = BASE + 56;
    const START_AFTER_PUSH: u32 = BASE + 64;
    const BACKGROUND: u32 = BASE + 0xc000;
    const NEW_STATE: u32 = BASE + 0xc800;
    const WORLD: u32 = BASE + 0xd000;
    const PARTICLES: u32 = BASE + 0xd400;
    const OTHER_PARTICLES: u32 = BASE + 0xd800;
    const BACKGROUND_INIT: u32 = 0x0019_4528;
    const EXTRA_JOURNAL: u32 = BASE + 0x10000;
    const MOUNT_REQUEST: u32 = BASE + 68;
    const MOUNT_STATUS: u32 = BASE + 72;
    const MOUNT_HANDLE: u32 = BASE + 76;
    const UNMOUNT_REQUEST: u32 = BASE + 80;
    const REQUEST_PHASE: u32 = BASE + 84;
    const SOURCE_RESULT: u32 = BASE + 88;
    const BOOT_THIS: u32 = BASE + 96;
    const INPUT_HIT: u32 = BASE + 100;
    const SURROUND: u32 = BASE + 104;
    const PLAYER_AFTER_UPDATE: u32 = BASE + 112;
    const SKIP_AFTER_UPDATE: u32 = BASE + 116;
    const FLAGS_AFTER_DELETE: u32 = BASE + 120;
    const FLAGS_AFTER_SUSPEND: u32 = BASE + 124;
    const FLAGS_AFTER_INTERFACE: u32 = BASE + 128;
    const PLAYBACK_AFTER_OPEN: u32 = BASE + 132;
    const MOVIE: u32 = BASE + 0xe000;
    const OTHER_MOVIE: u32 = BASE + 0xe100;
    const INPUT: u32 = BASE + 0xe200;
    const OTHER_INPUT: u32 = BASE + 0xe300;
    const DEVICE: u32 = BASE + 0xe400;
    const OTHER_DEVICE: u32 = BASE + 0xe500;
    const MOVIE_FILE: u32 = BASE + 0xf000;
    const OTHER_MOVIE_FILE: u32 = BASE + 0xf040;
    const MOVIE_BUFFER: u32 = BASE + 0xf100;
    const OTHER_MOVIE_BUFFER: u32 = BASE + 0xf200;
    const DECODER: u32 = BASE + 0xf300;
    const DECODER_ALLOCATED: u32 = BASE + 0xf400;
    const MOVIE_INIT_PARAMS: u32 = 0x0025_3390;
    const MOVIE_OPEN: u32 = 0x0025_34a8;
    const MOVIE_CLOSE: u32 = 0x0025_35f8;
    const MOVIE_ALLOCATOR: u32 = 0x0025_3ad0;
    const OPEN_FILE: u32 = 0x003a_de08;
    const OPEN_MEMORY: u32 = 0x003a_ddc0;
    const MOVIE_ALLOCATORS: u32 = 0x0050_9430;
    const MOUNT_BIG: u32 = 0x003d_ed50;
    const UNMOUNT_BIG: u32 = 0x003d_edc0;
    const QUEUE_MOUNT: u32 = 0x003d_dac0;
    const QUEUE_UNMOUNT: u32 = 0x003d_dc30;
    const WAIT_REQUEST: u32 = 0x003d_d1d8;
    const GET_REQUEST_STATUS: u32 = 0x003d_ce90;
    const RELEASE_REQUEST: u32 = 0x003d_d310;
    const FE_CAMERA_VTABLE: u32 = 0x0046_d8d8;
    const CAMERA_UPDATE: u32 = 0x0016_8060;

    /// The game's own vtable entry the old body's path may dispatch through (this adjustment 0,
    /// the target the typed code documents): the synthetic image has hash words there.
    fn vtable_entry(c: &mut Cpu, table: u32, slot: u32, target: u32) {
        c.bus.write16(table + slot, 0);
        c.bus.write32(table + slot + 4, target);
    }

    fn fake(c: &mut Cpu, target: u32, arguments: usize) {
        let n = c.bus.read32(COUNT);
        assert!(n < 128, "unbounded FE module fixture");
        c.bus.write32(COUNT, n + 1);
        let record = JOURNAL + n * 0x80;
        c.bus.write32(record, target);
        let values = [A0, A1, A2, A3, T0, T1, T2, T3].map(|reg| c.g[reg][0]);
        for (i, &value) in values.iter().take(arguments.min(4)).enumerate() {
            let value = if target == SET_CLEAR_COLOR && i == 1 {
                0
            } else {
                value
            };
            c.bus.write64(record + 8 + i as u32 * 8, value);
        }
        for (i, &value) in values.iter().take(arguments).enumerate() {
            if target != SET_CLEAR_COLOR {
                c.bus
                    .write64(EXTRA_JOURNAL + n * 0x40 + i as u32 * 8, value);
            }
        }
        let table = c.bus.read32(THIS + module::VTABLE);
        c.bus.write32(record + 0x30, table);
        for (i, address) in [
            THIS,
            THIS + 4,
            THIS + 8,
            global(c, MOVIE_FLAGS_GP),
            APP + APP_FE,
            APP + APP_UI,
            OTHER_APP + APP_FE,
            OTHER_APP + APP_UI,
            BANKS,
            OTHER_BANKS,
        ]
        .into_iter()
        .enumerate()
        {
            let value = c.bus.read32(address);
            c.bus.write32(record + 0x34 + 4 * i as u32, value);
        }
        for (i, address) in [
            THIS + module::UI,
            BACKGROUND + STATE_VTABLE,
            global(c, START_STATE_GP),
            global(c, IN_LODGE_GP),
        ]
        .into_iter()
        .enumerate()
        {
            let value = c.bus.read32(address);
            c.bus.write32(record + 0x60 + 4 * i as u32, value);
        }
        let custom_table = c.bus.read32(THIS + CUSTOM_VTABLE_FIELD);
        c.bus.write32(record + 0x70, custom_table);
        let module_this = if c.bus.read32(ENTRY_WORD) == 0x001a_1ce8 {
            EXIT_THIS
        } else {
            THIS
        };
        let module_table = c.bus.read32(module_this + module::VTABLE);
        c.bus.write32(record + 0x74, module_table);
        // Keep consumed arguments in a separate full-width RAM journal; the
        // generic oracle must not turn unused volatile lanes into parameters.
        for reg in A0 + arguments.min(4)..=A3 {
            c.g[reg][0] = 0;
        }
        fakes::fake_call(c, target);
        if target == SET_CLEAR_COLOR {
            for i in 0..3 {
                let value = c.bus.read32((values[1] as u32).wrapping_add(i * 4));
                c.bus.write32(record + 0x60 + i * 4, value);
            }
        }
        if target == HASH {
            c.g[V0][0] = c.bus.read64(ANSWER);
            if c.bus.read32(MUTATE) != 0 {
                c.bus.write32(THIS + CUSTOM_STATE, OTHER_STATE);
            }
        }
        if target == BASE_TRY_EXIT {
            c.g[V0][0] = c.bus.read64(ANSWER);
            if c.bus.read32(MUTATE) != 0 {
                c.bus.write32(THIS, OTHER_STATE);
            }
        }
        if target == RELEASE_FE_RESOURCES && c.bus.read32(MUTATE) != 0 {
            c.bus.write32(global(c, APP_GP), OTHER_APP);
        }
        if target == UNREGISTER_BANK && c.bus.read32(MUTATE) != 0 {
            c.bus.write32(global(c, BANKS_GP), OTHER_BANKS);
        }
        if target == GET_AUDIO {
            c.g[V0][0] = c.bus.read64(ANSWER);
        }
        if target == GET_BACKEND {
            c.g[V0][0] = c.bus.read64(ANSWER);
        }
        if target == MUSIC_GAIN_FOCUS && c.bus.read32(MUTATE) != 0 {
            c.bus.write32(global(c, GRAPHICS_GP), GRAPHICS);
            c.bus.write32(THIS, TABLE);
        }
        if target == FLOW_INIT && c.bus.read32(MUTATE) != 0 {
            c.bus.write16(TABLE + LOAD_START_STATE_SLOT, 0xffe0);
        }
        if target == ALLOCATE {
            let background = values[1] == BACKGROUND_NAME as u64;
            c.g[V0][0] = c.bus.read64(if background {
                ALLOCATION
            } else {
                SECOND_ALLOCATION
            });
            if c.bus.read32(MUTATE) != 0 {
                c.bus.write32(THIS + module::UI, STATE);
            }
        }
        if target == UI_STATE_CTOR && c.bus.read32(MUTATE) != 0 {
            c.bus.write32(THIS + module::UI, OTHER_STATE);
            if c.bus.read32(ENTRY_WORD) == 0x001a_3050 {
                c.bus.write32(THIS + STATE_VTABLE, 0xdead_beef);
            }
        }
        if target == BACKGROUND_INIT && c.bus.read32(MUTATE) != 0 {
            c.bus.write32(THIS + module::UI, STATE);
        }
        if target == PUSH_EXPLICIT && c.bus.read32(MUTATE) != 0 {
            let start = c.bus.read32(START_AFTER_PUSH);
            c.bus.write32(global(c, START_STATE_GP), start);
        }
        if matches!(target, TITLE_CTOR | LODGE_CTOR | ONLINE_CTOR) {
            c.g[V0][0] = c.bus.read64(CONSTRUCTOR_RESULT);
            if c.bus.read32(MUTATE) != 0 {
                c.bus.write32(THIS + module::UI, OTHER_STATE);
            }
        }
        if target == PARTICLES_CLEAR && c.bus.read32(MUTATE) != 0 {
            c.bus.write32(global(c, PARTICLES_GP), OTHER_PARTICLES);
        }
        if target == GET_INTERFACE {
            c.g[V0][0] = c.bus.read64(ANSWER);
        }
        if c.bus.read32(ENTRY_WORD) == 0x001a_1ce8
            && matches!(
                target,
                BASE_MODULE_CTOR | CUSTOM_MEMBER_CTOR | SOUND_MEMBER_CTOR
            )
        {
            for i in 0..3 {
                c.bus.write32(THIS + 4 * i, 0xcafe_0000 | n << 4 | i);
            }
        }
        if target == SOUND_BASE_CTOR && c.bus.read32(MUTATE) != 0 {
            c.bus.write32(THIS, 0xdead_beef);
            c.bus.write32(THIS + SOUND_ACTIVE, 0x8765_4321);
        }
        match c.bus.read32(ENTRY_WORD) {
            0x001a_27a0 => boot_call(c, target, &values),
            0x001a_2b00 => load_anim_call(c, target),
            _ => {}
        }
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix(target as u64 ^ (n as u64) << 32 ^ i as u64);
        }
        for i in 12..16 {
            c.f[i] = fakes::mix(target as u64 ^ (n as u64) << 32 ^ i as u64) as u32;
        }
        if n == c.bus.read32(UNWIND) {
            c.pc = 0xdead_1305;
        }
    }

    macro_rules! fake_callees {
        ($($name:ident $previous:ident $shard:ident $slot:ident $old:ident
            $target:expr, $arguments:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    fake(c, $target, $arguments);
                }
            )*
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                arm_composed();
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    fake_callees! {
        hash PREV_HASH s10 OVERRIDE_00317670 f_00317670__generated HASH, 1;
        start_fade PREV_START_FADE s02 OVERRIDE_001946A8 f_001946a8__generated START_FADE, 2;
        sound_dtor PREV_SOUND_DTOR s07 OVERRIDE_002639B0 f_002639b0__generated SOUND_DTOR, 2;
        custom_dtor PREV_CUSTOM_DTOR s07 OVERRIDE_00263678 f_00263678__generated CUSTOM_DTOR, 2;
        base_dtor PREV_BASE_DTOR s02 OVERRIDE_001957D0 f_001957d0__generated BASE_MODULE_DTOR, 2;
        base_try_exit PREV_TRY_EXIT s06 OVERRIDE_00231CF0 f_00231cf0__generated BASE_TRY_EXIT, 1;
        movie_dtor PREV_MOVIE_DTOR s06 OVERRIDE_00253418 f_00253418__generated MOVIE_DTOR, 2;
        free_flow PREV_FREE_FLOW s03 OVERRIDE_001A06B0 f_001a06b0__generated FREE_FLOW, 1;
        wait_idle PREV_WAIT_IDLE s12 OVERRIDE_00369C28 f_00369c28__generated WAIT_IDLE, 1;
        unload_anim PREV_UNLOAD_ANIM s03 OVERRIDE_001A2BC0 f_001a2bc0__generated UNLOAD_ANIM, 1;
        unload_previews PREV_UNLOAD_PREVIEWS s03 OVERRIDE_001A04C8 f_001a04c8__generated UNLOAD_PREVIEWS, 1;
        cache_shutdown PREV_CACHE_SHUTDOWN s03 OVERRIDE_0019CF40 f_0019cf40__generated CACHE_SHUTDOWN, 1;
        release_resources PREV_RELEASE s12 OVERRIDE_0038ADB0 f_0038adb0__generated RELEASE_FE_RESOURCES, 1;
        get_audio PREV_GET_AUDIO s07 OVERRIDE_0028B180 f_0028b180__generated GET_AUDIO, 0;
        audio_purge PREV_AUDIO_PURGE s07 OVERRIDE_00286200 f_00286200__generated AUDIO_PURGE, 1;
        unregister_bank PREV_UNREGISTER s10 OVERRIDE_00314FE8 f_00314fe8__generated UNREGISTER_BANK, 2;
        free_caches PREV_FREE_CACHES s10 OVERRIDE_00311110 f_00311110__generated FREE_CHANNEL_CACHES, 1;
        data_dtor PREV_DATA_DTOR s10 OVERRIDE_003112C8 f_003112c8__generated DATA_SOURCE_DTOR, 2;
        sound_base_ctor PREV_SOUND_BASE s13 OVERRIDE_0039E288 f_0039e288__generated SOUND_BASE_CTOR, 1;
        delete PREV_DELETE s10 OVERRIDE_00317E50 f_00317e50__generated DELETE, 1;
        base_ctor PREV_BASE_CTOR s02 OVERRIDE_001956F8 f_001956f8__generated BASE_MODULE_CTOR, 1;
        custom_member_ctor PREV_CUSTOM_CTOR s07 OVERRIDE_00263660 f_00263660__generated CUSTOM_MEMBER_CTOR, 1;
        sound_member_ctor PREV_SOUND_CTOR s07 OVERRIDE_00263998 f_00263998__generated SOUND_MEMBER_CTOR, 1;
        get_backend PREV_GET_BACKEND s01 OVERRIDE_0014DC80 f_0014dc80__generated GET_BACKEND, 0;
        reset_interface PREV_RESET_INTERFACE s01 OVERRIDE_0014DE28 f_0014de28__generated RESET_INTERFACE, 2;
        memset PREV_MEMSET s14 OVERRIDE_003E6448 f_003e6448__generated MEMSET, 3;
        set_be_state PREV_BE_STATE s01 OVERRIDE_0014DE68 f_0014de68__generated SET_BE_STATE, 1;
        reset_graphics PREV_RESET_GRAPHICS s12 OVERRIDE_00369FF8 f_00369ff8__generated RESET_GRAPHICS, 1;
        music_focus PREV_MUSIC_FOCUS s02 OVERRIDE_00195E58 f_00195e58__generated MUSIC_GAIN_FOCUS, 1;
        clear_color PREV_CLEAR_COLOR s12 OVERRIDE_00389098 f_00389098__generated SET_CLEAR_COLOR, 2;
        flow_init PREV_FLOW_INIT s03 OVERRIDE_001A0648 f_001a0648__generated FLOW_INIT, 2;
        load_start_state PREV_LOAD_START s03 OVERRIDE_001A2C40 f_001a2c40__generated LOAD_START_STATE, 1;
        allocate PREV_ALLOCATE s10 OVERRIDE_00317D70 f_00317d70__generated ALLOCATE, 4;
        ui_state_ctor PREV_UI_CTOR s13 OVERRIDE_0039E2A0 f_0039e2a0__generated UI_STATE_CTOR, 2;
        background_init PREV_BACKGROUND_INIT s02 OVERRIDE_00194528 f_00194528__generated BACKGROUND_INIT, 1;
        push_explicit PREV_PUSH_EXPLICIT s13 OVERRIDE_0039F238 f_0039f238__generated PUSH_EXPLICIT, 2;
        push_state PREV_PUSH_STATE s13 OVERRIDE_0039F400 f_0039f400__generated PUSH_STATE, 2;
        title_ctor PREV_TITLE_CTOR s02 OVERRIDE_00194738 f_00194738__generated TITLE_CTOR, 2;
        lodge_ctor PREV_LODGE_CTOR s04 OVERRIDE_001F3700 f_001f3700__generated LODGE_CTOR, 2;
        online_ctor PREV_ONLINE_CTOR s04 OVERRIDE_001D5038 f_001d5038__generated ONLINE_CTOR, 2;
        set_scene PREV_SET_SCENE s06 OVERRIDE_00255CC8 f_00255cc8__generated SET_RENDER_SCENE, 2;
        particles_clear PREV_PARTICLES_CLEAR s07 OVERRIDE_00266E88 f_00266e88__generated PARTICLES_CLEAR, 1;
        particles_reset PREV_PARTICLES_RESET s07 OVERRIDE_00266DF8 f_00266df8__generated PARTICLES_RESET, 1;
        enable_effects PREV_ENABLE_EFFECTS s06 OVERRIDE_0025B6D8 f_0025b6d8__generated ENABLE_EFFECTS, 2;
        get_interface PREV_INTERFACE s01 OVERRIDE_0014DD58 f_0014dd58__generated GET_INTERFACE, 2;
        reset_online PREV_RESET_ONLINE s01 OVERRIDE_0014ECA0 f_0014eca0__generated RESET_ONLINE, 2;
        play_sound PREV_PLAY_SOUND s08 OVERRIDE_00294F78 f_00294f78__generated PLAY_UI_SOUND, 2;
        base_update PREV_BASE_UPDATE s06 OVERRIDE_00231D18 f_00231d18__generated BASE_UPDATE, 1;
        movie_ctor PREV_MOVIE_CTOR s06 OVERRIDE_002533C8 f_002533c8__generated MOVIE_CTOR, 1;
        suspend_audio PREV_SUSPEND_AUDIO s08 OVERRIDE_002B3A70 f_002b3a70__generated AUDIO_SUSPEND, 1;
        resume_audio PREV_RESUME_AUDIO s08 OVERRIDE_002B3A98 f_002b3a98__generated AUDIO_RESUME, 1;
        surround_enabled PREV_SURROUND s07 OVERRIDE_00289DE0 f_00289de0__generated SURROUND_ENABLED, 1;
        movie_play PREV_MOVIE_PLAY s06 OVERRIDE_00253860 f_00253860__generated MOVIE_PLAY, 1;
        movie_update PREV_MOVIE_UPDATE s06 OVERRIDE_00253938 f_00253938__generated MOVIE_UPDATE, 1;
        input_pressed PREV_INPUT_PRESSED s10 OVERRIDE_00320C48 f_00320c48__generated INPUT_PRESSED, 2;
        ui_update PREV_UI_UPDATE s13 OVERRIDE_00398038 f_00398038__generated UI_UPDATE, 1;
        camera_update PREV_CAMERA_UPDATE s02 OVERRIDE_00168060 f_00168060__generated CAMERA_UPDATE, 1;
        cache_update PREV_CACHE_UPDATE s03 OVERRIDE_0019D250 f_0019d250__generated CACHE_UPDATE, 1;
        update_previews PREV_UPDATE_PREVIEWS s03 OVERRIDE_001A0608 f_001a0608__generated UPDATE_PREVIEWS, 1;
        update_async PREV_UPDATE_ASYNC s03 OVERRIDE_001A39F0 f_001a39f0__generated UPDATE_ASYNC, 1;
        update_custom PREV_UPDATE_CUSTOM s07 OVERRIDE_00263828 f_00263828__generated UPDATE_CUSTOM, 1;
        update_sound PREV_UPDATE_SOUND s07 OVERRIDE_00263CF0 f_00263cf0__generated UPDATE_SOUND, 1;
        update_effects PREV_UPDATE_EFFECTS s06 OVERRIDE_0025AC50 f_0025ac50__generated UPDATE_EFFECTS, 1;
        source_ctor PREV_SOURCE_CTOR s10 OVERRIDE_00311250 f_00311250__generated DATA_SOURCE_CTOR, 2;
        register_bank PREV_REGISTER_BANK s10 OVERRIDE_00314F30 f_00314f30__generated REGISTER_BANK, 3;
        resolve_anims PREV_RESOLVE_ANIMS s10 OVERRIDE_003150B0 f_003150b0__generated RESOLVE_ANIMS, 1;
        queue_mount PREV_QUEUE_MOUNT s14 OVERRIDE_003DDAC0 f_003ddac0__generated QUEUE_MOUNT, 4;
        queue_unmount PREV_QUEUE_UNMOUNT s14 OVERRIDE_003DDC30 f_003ddc30__generated QUEUE_UNMOUNT, 3;
        wait_request PREV_WAIT_REQUEST s14 OVERRIDE_003DD1D8 f_003dd1d8__generated WAIT_REQUEST, 1;
        get_request_status PREV_REQUEST_STATUS s14 OVERRIDE_003DCE90 f_003dce90__generated GET_REQUEST_STATUS, 1;
        release_request PREV_RELEASE_REQUEST s14 OVERRIDE_003DD310 f_003dd310__generated RELEASE_REQUEST, 1;
        close_movie PREV_CLOSE_MOVIE s06 OVERRIDE_002535F8 f_002535f8__generated MOVIE_CLOSE, 1;
        movie_allocator PREV_MOVIE_ALLOCATOR s06 OVERRIDE_00253AD0 f_00253ad0__generated MOVIE_ALLOCATOR, 5;
        open_file PREV_OPEN_FILE s13 OVERRIDE_003ADE08 f_003ade08__generated OPEN_FILE, 7;
        open_memory PREV_OPEN_MEMORY s13 OVERRIDE_003ADDC0 f_003addc0__generated OPEN_MEMORY, 5;
    }

    fn boot_call(c: &mut Cpu, target: u32, values: &[u64; 8]) {
        let this = c.bus.read32(BOOT_THIS);
        match target {
            MOVIE_CTOR => c.g[V0][0] = c.bus.read64(CONSTRUCTOR_RESULT),
            AUDIO_SUSPEND => {
                let flags = c.bus.read32(FLAGS_AFTER_SUSPEND);
                c.bus.write32(global(c, MOVIE_FLAGS_GP), flags);
            }
            GET_INTERFACE => {
                let flags = c.bus.read32(FLAGS_AFTER_INTERFACE);
                c.bus.write32(global(c, MOVIE_FLAGS_GP), flags);
            }
            SURROUND_ENABLED => c.g[V0][0] = c.bus.read64(SURROUND),
            MOVIE_CLOSE => c.bus.write32(values[0] as u32, 0),
            MOVIE_ALLOCATOR => {
                c.g[V0][0] = sx(DECODER_ALLOCATED);
                if c.bus.read32(MUTATE) != 0 {
                    c.bus.write32(MOVIE + 0x14, OTHER_MOVIE_BUFFER);
                    c.bus.write32(MOVIE + 0x18, OTHER_MOVIE_FILE);
                    c.bus.write32(MOVIE + 0x1c, 0);
                    c.bus.write32(MOVIE + 0x24, 1);
                }
            }
            OPEN_FILE | OPEN_MEMORY => c.g[V0][0] = sx(DECODER),
            MOVIE_PLAY => {
                let player = c.bus.read32(PLAYBACK_AFTER_OPEN);
                c.bus.write32(this + module::BOOT_PLAYER, player);
            }
            MOVIE_UPDATE => {
                let player = c.bus.read32(PLAYER_AFTER_UPDATE);
                let skip = c.bus.read32(SKIP_AFTER_UPDATE);
                c.bus.write32(this + module::BOOT_PLAYER, player);
                c.bus.write32(this + module::BOOT_SKIPPABLE, skip);
                c.bus.write32(MOVIE, 1);
            }
            INPUT_PRESSED => {
                let button = if values[1] == 0x70 { 1 } else { 2 };
                let controller = if values[0] as u32 == INPUT { 0 } else { 2 };
                let hit = c.bus.read32(INPUT_HIT) == button + controller;
                c.g[V0][0] = if hit { 1 << 40 } else { 0 };
                if c.bus.read32(MUTATE) != 0 {
                    c.bus.write32(global(c, APP_GP), OTHER_APP);
                }
            }
            MOVIE_DTOR => {
                let flags = c.bus.read32(FLAGS_AFTER_DELETE);
                c.bus.write32(global(c, MOVIE_FLAGS_GP), flags);
            }
            CACHE_UPDATE if c.bus.read32(MUTATE) != 0 => {
                c.bus.write32(global(c, APP_GP), OTHER_APP);
            }
            UPDATE_SOUND if c.bus.read32(MUTATE) != 0 => {
                c.bus.write32(global(c, EFFECTS_GP), OTHER_PARTICLES);
            }
            _ => {}
        }
    }

    fn load_anim_call(c: &mut Cpu, target: u32) {
        match target {
            QUEUE_MOUNT => {
                c.bus.write32(REQUEST_PHASE, 1);
                c.g[V0][0] = sx(c.bus.read32(MOUNT_REQUEST));
            }
            QUEUE_UNMOUNT => {
                c.bus.write32(REQUEST_PHASE, 2);
                c.g[V0][0] = sx(c.bus.read32(UNMOUNT_REQUEST));
            }
            GET_REQUEST_STATUS => c.g[V0][0] = sx(c.bus.read32(MOUNT_STATUS)),
            RELEASE_REQUEST => {
                c.g[V0][0] = if c.bus.read32(REQUEST_PHASE) == 1 {
                    sx(c.bus.read32(MOUNT_HANDLE))
                } else {
                    1
                };
            }
            ALLOCATE if c.bus.read32(MUTATE) != 0 => {
                c.bus.write32(global(c, CHAR_SOURCE_GP), OTHER_MOVIE_FILE);
            }
            DATA_SOURCE_CTOR => {
                c.g[V0][0] = c.bus.read64(SOURCE_RESULT);
                if c.bus.read32(MUTATE) != 0 {
                    c.bus.write32(global(c, BANKS_GP), OTHER_BANKS);
                    c.bus.write32(global(c, ANIM_MAP_GP), OTHER_STATE);
                }
            }
            REGISTER_BANK if c.bus.read32(MUTATE) != 0 => {
                c.bus.write32(global(c, ANIM_MAP_GP), STATE);
            }
            _ => {}
        }
    }

    macro_rules! composed_callees {
        ($($name:ident $previous:ident $shard:ident $slot:ident $old:ident
            $body:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    let ra = c.g[RA][0];
                    let result: Result<Option<u32>, Unwound> = ($body)(c);
                    if let Ok(value) = result {
                        if let Some(value) = value {
                            c.g[V0][0] = sx(value);
                        }
                        c.g[RA][0] = ra;
                        abi::ret(c);
                    }
                }
            )*
            fn arm_composed() {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
            }
        }
    }

    composed_callees! {
        compose_movie_init PREV_COMPOSE_MOVIE_INIT s06 OVERRIDE_00253390 f_00253390__generated
            |c: &mut Cpu| {
                let params = c.g[A0][0] as u32;
                ssx3_game_mem::memstd::vid_engine_player_init_open_params(c, params);
                Ok(None)
            };
        compose_movie_open PREV_COMPOSE_MOVIE_OPEN s06 OVERRIDE_002534A8 f_002534a8__generated
            |c: &mut Cpu| {
                let [this, params, a2, a3] = [A0, A1, A2, A3].map(|reg| c.g[reg][0] as u32);
                ssx3_game_mem::memstd::vid_engine_player_open(c, this, params, a2, a3).map(Some)
            };
        compose_mount PREV_COMPOSE_MOUNT s14 OVERRIDE_003DED50 f_003ded50__generated
            |c: &mut Cpu| {
                let [name, flags, priority, out] = [A0, A1, A2, A3].map(|reg| c.g[reg][0] as u32);
                ssx3_game_sys::eafile::ea_file_mount_big(c, name, flags, priority, out).map(Some)
            };
        compose_unmount PREV_COMPOSE_UNMOUNT s14 OVERRIDE_003DEDC0 f_003dedc0__generated
            |c: &mut Cpu| {
                let handle = c.g[A0][0] as u32;
                let priority = c.g[A1][0] as u32;
                ssx3_game_sys::eafile::ea_file_unmount_big(c, handle, priority).map(Some)
            };
    }

    fn value_internal_calls(_: &mut Cpu, record: &[u64; 7]) -> fakes::Map {
        match record[0] as u32 {
            MOVIE_INIT_PARAMS | MOVIE_OPEN | MOUNT_BIG | UNMOUNT_BIG => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        difftest::elf_image(c);
        let mut rng = fakes::machine(c, seed, 0x6e13_0005_0000_0000 ^ entry as u64, 0);
        arm(c);
        c.pc = entry;
        c.g[RA][0] = RETURN_PC as u64;
        for address in [THIS, STATE, OTHER_STATE, TABLE] {
            for offset in 0..0x200 {
                c.bus.write8(address + offset, rng.next_u32() as u8);
            }
        }
        c.bus.write32(COUNT, 0);
        c.bus.write32(UNWIND, u32::MAX);
        c.bus.write64(ANSWER, 0x1234_5678_aabb_ccdd);
        c.bus.write32(MUTATE, 0);
        c.bus.write32(ENTRY_WORD, entry);
        c.g[A0][0] = THIS as u64;
        c.g[A1][0] = 0xa123_4567_7654_3210;
        c.g[A2][0] = 0x1234_5678_aabb_ccdd;
        c.g[A3][0] = 0x8765_4321_1234_5678;
    }

    fn capture(c: &mut Cpu) {
        if c.pc == RETURN_PC {
            c.bus.write64(RESULT, c.g[V0][0]);
        }
    }

    macro_rules! returned_pair {
        ($new:ident, $adapter:ident) => {
            fn $new(c: &mut Cpu) {
                $adapter(c);
                capture(c);
            }
        };
    }

    returned_pair!(new_event, feuicustom_v03_a);

    // Wide equality, same-low-word inequality, null state, live state replacement,
    // signed vtable adjustments and unwinds at the hash and fade calls.
    #[test]
    fn feuicustom_v03_boundary() {
        fakes::boundary(new_event, 48, &|c, seed| {
            setup(c, seed, 0x001a_07c8);
            vtable_entry(c, TRANSITION_VTABLE, START_FADE_SLOT, START_FADE);
            let case = seed / 4 % 6;
            c.bus
                .write32(THIS + CUSTOM_STATE, if case == 2 { 0 } else { STATE });
            for state in [STATE, OTHER_STATE] {
                c.bus.write32(state + STATE_VTABLE, TABLE);
            }
            c.bus.write16(
                TABLE + START_FADE_SLOT,
                if case % 2 == 0 { 0xfff0 } else { 0x20 },
            );
            c.bus.write32(TABLE + START_FADE_SLOT + 4, START_FADE);
            if case == 0 {
                c.g[A2][0] ^= 1;
            } else if case == 1 {
                c.g[A2][0] ^= 1 << 40;
            }
            c.bus.write32(MUTATE, (case == 3) as u32);
            c.bus.write32(
                UNWIND,
                match seed % 4 {
                    0 => 0,
                    1 => 1,
                    _ => u32::MAX,
                },
            );
        });
    }

    // Signed-byte player indices (including negative and wrapping inputs), and
    // truncation of the stored mask, with no manufactured return value.
    #[test]
    fn fe_module_set_player_pad_mask_boundary() {
        fakes::boundary_mapped(
            fe_module_set_player_pad_mask_a,
            32,
            &|c, seed| {
                setup(c, seed, 0x001a_1cb8);
                c.g[A1][0] =
                    [0, 1, 0x7f, 0x80, 0xff, 0x1234_0180, u64::MAX, 0x100][seed as usize % 8];
                c.g[A2][0] = fakes::mix(seed as u64);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Full-width destructor flags and this values, vtable-before-callback
    // ordering, and unwinding independently from each of the three destructors.
    #[test]
    fn fe_module_dtor_boundary() {
        fakes::boundary(fe_module_dtor_a, 24, &|c, seed| {
            setup(c, seed, 0x001a_1d50);
            c.g[A0][0] |= (seed as u64 % 3) << 40;
            c.g[A1][0] = [0, 2, 3, 0x1234_5678_0000_0003][seed as usize % 4];
            c.bus.write32(
                UNWIND,
                match seed % 4 {
                    0 => u32::MAX,
                    n => n - 1,
                },
            );
        });
    }

    returned_pair!(new_try_exit, femodule_try_exit_a);

    // Denied (zero) and allowed (including high-only true) exits, absent/live/
    // callback-replaced movie handles, cleanup ordering, and every unwind site.
    #[test]
    fn femodule_try_exit_boundary() {
        fakes::boundary(new_try_exit, 48, &|c, seed| {
            setup(c, seed, 0x001a_2128);
            c.g[A0][0] = EXIT_THIS as u64 | (seed as u64 % 3) << 40;
            c.bus
                .write64(ANSWER, [0, 1, 1 << 40][seed as usize / 4 % 3]);
            c.bus
                .write32(THIS, if seed / 12 % 2 == 0 { 0 } else { STATE });
            c.bus.write32(MUTATE, seed / 24 % 2);
            c.bus.write32(global(c, MOVIE_FLAGS_GP), 7);
            c.bus.write32(
                UNWIND,
                match seed % 4 {
                    0 => u32::MAX,
                    n => n - 1,
                },
            );
        });
    }

    // Actual graphics WaitForRenderIdle slot, signed this deltas, live app
    // replacement before stores, a wide audio handle, and all seven unwinds.
    #[test]
    fn fe_module_unload_boundary() {
        fakes::boundary(fe_module_unload_a, 32, &|c, seed| {
            setup(c, seed, 0x001a_2190);
            vtable_entry(c, GRAPHICS_REAL_TABLE, WAIT_IDLE_SLOT, WAIT_IDLE);
            c.bus.write32(global(c, GRAPHICS_GP), GRAPHICS);
            c.bus.write32(GRAPHICS + GRAPHICS_VTABLE, TABLE);
            c.bus.write16(
                TABLE + WAIT_IDLE_SLOT,
                if seed % 2 == 0 { 0xffe0 } else { 0x20 },
            );
            c.bus.write32(TABLE + WAIT_IDLE_SLOT + 4, WAIT_IDLE);
            c.bus.write32(global(c, APP_GP), APP);
            for app in [APP, OTHER_APP] {
                c.bus.write32(app + APP_FE, STATE);
                c.bus.write32(app + APP_UI, OTHER_STATE);
            }
            c.bus.write32(MUTATE, seed / 8 % 2);
            c.bus.write64(ANSWER, 0x1234_5678_0000_0000 | STATE as u64);
            c.bus.write32(
                UNWIND,
                match seed % 8 {
                    0 => u32::MAX,
                    n => n - 1,
                },
            );
        });
    }

    // Empty and populated bank table, callback-repointed table before clearing/
    // cache release, preserved original bank, and every destructor unwind.
    #[test]
    fn femodule_unload_anim_data_boundary() {
        fakes::boundary(femodule_unload_anim_data_a, 32, &|c, seed| {
            setup(c, seed, 0x001a_2bc0);
            c.bus.write32(global(c, BANKS_GP), BANKS);
            c.bus.write32(global(c, ANIM_MAP_GP), OTHER_STATE);
            c.bus
                .write32(BANKS, if seed / 4 % 4 == 0 { 0 } else { BANK });
            c.bus.write32(OTHER_BANKS, STATE);
            c.bus.write32(MUTATE, seed / 8 % 2);
            c.bus.write32(
                UNWIND,
                match seed % 4 {
                    0 => u32::MAX,
                    n => n - 1,
                },
            );
        });
    }

    returned_pair!(new_fe_sound_ctor, feui_sound_ctor_a);
    returned_pair!(new_ov_sound_ctor, ovui_sound_ctor_a);

    fn sound_ctor_setup(c: &mut Cpu, seed: u32, entry: u32) {
        setup(c, seed, entry);
        c.g[A0][0] |= (seed as u64 % 3) << 40;
        c.bus.write32(MUTATE, seed / 4 % 2);
        c.bus
            .write32(UNWIND, if seed % 2 == 0 { 0 } else { u32::MAX });
    }

    // Full-width returned this, post-base-construction vtable/active stores,
    // and no derived stores after the base constructor unwinds.
    #[test]
    fn feui_sound_ctor_boundary() {
        fakes::boundary(new_fe_sound_ctor, 16, &|c, seed| {
            sound_ctor_setup(c, seed, 0x001a_2e20);
        });
    }

    #[test]
    fn ovui_sound_ctor_boundary() {
        fakes::boundary(new_ov_sound_ctor, 16, &|c, seed| {
            sound_ctor_setup(c, seed, 0x001a_2f38);
        });
    }

    // Both flag-bit paths, unrelated high bits, wide this, vtable-before-delete
    // ordering and delete unwinding. The destructor has no value result.
    #[test]
    fn feui_custom_dtor_boundary() {
        fakes::boundary(feui_custom_dtor_a, 24, &|c, seed| {
            setup(c, seed, 0x001d_cc78);
            c.g[A0][0] |= (seed as u64 % 3) << 40;
            c.g[A1][0] = [0, 1, 2, 3, 1 << 40, (1 << 40) | 1][seed as usize % 6];
            c.bus
                .write32(UNWIND, if seed / 6 % 2 == 0 { 0 } else { u32::MAX });
        });
    }

    returned_pair!(new_module_ctor, fe_module_ctor_a);

    // All constructor stages, full-width this result, derived stores after the
    // base call, and no subsequent initialization after any callee unwinds.
    #[test]
    fn fe_module_ctor_boundary() {
        fakes::boundary(new_module_ctor, 24, &|c, seed| {
            setup(c, seed, 0x001a_1ce8);
            c.g[A0][0] = EXIT_THIS as u64 | (seed as u64 % 3) << 40;
            c.bus.write32(
                UNWIND,
                match seed % 4 {
                    0 => u32::MAX,
                    n => n - 1,
                },
            );
        });
    }

    // Restart and ordinary entry, all 3 reset interfaces, genuine zero RGB
    // bridge, live module-vtable reload after flow init, signed adjustments,
    // and each of the 13 possible unwind positions.
    #[test]
    fn fe_module_enter_boundary() {
        fakes::boundary(fe_module_enter_a, 56, &|c, seed| {
            setup(c, seed, 0x001a_1dc0);
            vtable_entry(
                c,
                GRAPHICS_REAL_TABLE,
                SET_CLEAR_COLOR_SLOT,
                SET_CLEAR_COLOR,
            );
            vtable_entry(c, MODULE_VTABLE, LOAD_START_STATE_SLOT, LOAD_START_STATE);
            c.bus.write32(global(c, RESTART_GP), seed / 14 % 2);
            c.bus.write32(global(c, GRAPHICS_GP), GRAPHICS);
            c.bus.write32(global(c, APP_GP), APP);
            c.bus.write32(APP + APP_MUSIC, STATE);
            c.bus.write32(GRAPHICS + GRAPHICS_VTABLE, TABLE);
            c.bus.write32(THIS, TABLE);
            c.bus.write16(
                TABLE + SET_CLEAR_COLOR_SLOT,
                if seed % 2 == 0 { 0xffe0 } else { 0x20 },
            );
            c.bus
                .write32(TABLE + SET_CLEAR_COLOR_SLOT + 4, SET_CLEAR_COLOR);
            c.bus.write16(TABLE + LOAD_START_STATE_SLOT, 0x10);
            c.bus
                .write32(TABLE + LOAD_START_STATE_SLOT + 4, LOAD_START_STATE);
            c.bus.write32(MUTATE, seed / 28 % 2);
            c.bus.write32(
                UNWIND,
                match seed % 14 {
                    0 => u32::MAX,
                    n => n - 1,
                },
            );
        });
    }

    // Title/lodge/online and ignored negative/other/large ids; callback-changed
    // requested state and owners; wide allocation/constructor handles; signed
    // background adjustment; each call of the full 17-call online path unwinds.
    #[test]
    fn cfe_real_fe_load_start_state_boundary() {
        fakes::boundary(cfe_real_fe_load_start_state_a, 216, &|c, seed| {
            setup(c, seed, 0x001a_2c40);
            vtable_entry(c, BACKGROUND_VTABLE, STATE_INIT_SLOT, BACKGROUND_INIT);
            let starts = [0, 0x27, 0x34, 1, u32::MAX, 53];
            let start = starts[seed as usize / 18 % starts.len()];
            let mutate = seed / 108 % 2;
            c.bus.write32(
                global(c, START_STATE_GP),
                if mutate != 0 { 53 } else { start },
            );
            c.bus.write32(START_AFTER_PUSH, start);
            c.bus.write32(global(c, IN_LODGE_GP), 0x1234);
            c.bus.write32(THIS + module::UI, STATE);
            c.bus
                .write64(ALLOCATION, 0x1234_5678_0000_0000 | BACKGROUND as u64);
            c.bus
                .write64(SECOND_ALLOCATION, 0x9876_5432_0000_0000 | NEW_STATE as u64);
            c.bus.write64(
                CONSTRUCTOR_RESULT,
                [0, 1 << 40, 0x2345_6789_0000_0000 | NEW_STATE as u64][seed as usize % 3],
            );
            c.bus.write16(
                BACKGROUND_VTABLE + STATE_INIT_SLOT,
                if seed % 2 == 0 { 0xfff0 } else { 0x10 },
            );
            c.bus.write32(global(c, WORLD_GP), WORLD);
            c.bus.write32(global(c, RENDERER_GP), STATE);
            c.bus.write32(WORLD + WORLD_RENDER_SCENE, OTHER_STATE);
            c.bus.write32(global(c, PARTICLES_GP), PARTICLES);
            c.bus.write32(global(c, EFFECTS_GP), OTHER_STATE);
            c.bus.write32(global(c, APP_GP), APP);
            c.bus.write32(APP + APP_BACKEND, STATE);
            c.bus.write32(MUTATE, mutate);
            c.bus.write32(
                UNWIND,
                match seed % 18 {
                    0 => u32::MAX,
                    n => n - 1,
                },
            );
        });
    }

    fn sound_setup(c: &mut Cpu, seed: u32, entry: u32) {
        setup(c, seed, entry);
        let selection = [0, 1, 2, 3, 4, 5, 6, 7, u32::MAX, 0x8000_0001][seed as usize / 3 % 10];
        c.g[A1][0] = (seed as u64 / 30 % 2) << 40 | selection as u64;
        c.bus.write64(ANSWER, 0x1234_5678_0000_0000 | STATE as u64);
        c.bus.write32(
            UNWIND,
            match seed % 3 {
                0 => u32::MAX,
                n => n - 1,
            },
        );
    }

    // Every actual jump-table case, both range exits, truncated high words,
    // full-width audio handles and both call-unwind continuations.
    #[test]
    fn ovui_sound_v02_boundary() {
        fakes::boundary(ovui_sound_v02_a, 60, &|c, seed| {
            sound_setup(c, seed, 0x001a_2f70);
        });
    }

    #[test]
    fn fe_ui_sound_v02_boundary() {
        fakes::boundary(fe_ui_sound_v02_a, 60, &|c, seed| {
            sound_setup(c, seed, 0x001a_2e58);
        });
    }

    returned_pair!(new_select_multi, fe_screen_sel_multi_ctor_a);

    // Full-width this/owner, derived code/vtable stores after construction,
    // callback-mutated fields and base-constructor unwinding.
    #[test]
    fn fe_screen_sel_multi_ctor_boundary() {
        fakes::boundary(new_select_multi, 16, &|c, seed| {
            setup(c, seed, 0x001a_3050);
            c.g[A0][0] |= (seed as u64 % 3) << 40;
            c.bus.write32(MUTATE, seed / 4 % 2);
            c.bus
                .write32(UNWIND, if seed % 2 == 0 { 0 } else { u32::MAX });
        });
    }

    // The notification method deliberately has no observable effect or result.
    #[test]
    fn feui_custom_v02_boundary() {
        fakes::boundary_mapped(
            feui_custom_v02_001dcca8,
            8,
            &|c, seed| setup(c, seed, 0x001d_cca8),
            fakes::kernel_map,
            &[],
        );
    }

    fn setup_boot(c: &mut Cpu, seed: u32, case: u32, unwind: u32) {
        setup(c, seed, 0x001a_27a0);
        let no_movie = (2..=5).contains(&case);
        let this = if no_movie { THIS } else { EXIT_THIS };
        let existing = case == 1 || (20..=32).contains(&case);
        let flags = match case {
            6 | 18 => 1,
            7 | 21 | 31 => 2,
            8 => 3,
            9..=11 | 16 | 17 | 19 | 33 => 4,
            12 => 5,
            13 => 6,
            14 => 8,
            15 => 0x8000_0000,
            _ => 0,
        };
        let mutate = case % 2;
        c.g[A0][0] = this as u64 | (seed as u64 % 3) << 40;
        c.bus.write32(BOOT_THIS, this);
        c.bus.write32(UNWIND, unwind);
        c.bus.write32(MUTATE, mutate);
        c.bus.write32(global(c, MOVIE_FLAGS_GP), flags);
        c.bus.write32(global(c, MOVIE_CURRENT_GP), 0x32);
        c.bus.write32(global(c, APP_GP), APP);
        c.bus
            .write32(global(c, FE_ACTIVE_GP), (case == 3 || case == 4) as u32);
        c.bus
            .write32(global(c, EFFECTS_GP), if case == 3 { PARTICLES } else { 0 });
        c.bus.write32(
            global(c, MOVIE_INTRO_NAME_GP),
            if case == 17 { 0 } else { MOVIE_FILE },
        );
        c.bus
            .write32(global(c, MOVIE_ALT_NAME_GP), OTHER_MOVIE_FILE);
        c.bus
            .write32(VIDEO_SETTINGS, if case == 11 { 3 << 22 } else { 0 });
        c.bus
            .write64(SURROUND, if case == 10 { 0 } else { 1 << 40 });
        c.bus
            .write32(FLAGS_AFTER_SUSPEND, if case == 18 { 4 } else { flags });
        c.bus.write32(
            FLAGS_AFTER_INTERFACE,
            if case == 19 {
                0x8000_000d
            } else if case == 18 {
                4
            } else {
                flags
            },
        );
        c.bus.write32(
            FLAGS_AFTER_DELETE,
            if case == 21 || case == 32 { 2 } else { 0 },
        );
        c.bus.write32(
            PLAYER_AFTER_UPDATE,
            match case {
                29 => OTHER_MOVIE,
                30 => 0,
                _ => MOVIE,
            },
        );
        c.bus.write32(
            SKIP_AFTER_UPDATE,
            (case != 22 && (case >= 23 || matches!(case, 9..=11 | 16..=19))) as u32,
        );
        c.bus.write32(
            INPUT_HIT,
            match case {
                25 | 30 => 1,
                26 => 2,
                27 => 3,
                9 | 28 | 29 => 4,
                _ => 0,
            },
        );
        c.bus.write32(
            PLAYBACK_AFTER_OPEN,
            if case == 33 { OTHER_MOVIE } else { MOVIE },
        );
        c.bus.write64(ANSWER, 0x1234_5678_0000_0000 | WORLD as u64);
        c.bus
            .write64(SECOND_ALLOCATION, 0xabcd_ef12_0000_0000 | MOVIE as u64);
        c.bus
            .write64(CONSTRUCTOR_RESULT, 0x9876_5432_0000_0000 | MOVIE as u64);
        for object in [MOVIE, OTHER_MOVIE] {
            for offset in 0..0x60 {
                c.bus
                    .write8(object + offset, (seed.wrapping_add(offset * 11)) as u8);
            }
        }
        c.bus
            .write32(MOVIE, matches!(case, 20 | 21 | 31 | 32) as u32);
        c.bus.write32(OTHER_MOVIE, 1);
        for (index, address) in (0..4).zip((0..4).map(|i| MOVIE_BUFFERS + i * 4)) {
            c.bus.write32(address, MOVIE_BUFFER + index * 0x10);
        }
        c.bus.write8(MOVIE_FILE, if case == 16 { 0 } else { b'p' });
        c.bus.write8(MOVIE_FILE + 1, 0);
        c.bus.write8(OTHER_MOVIE_FILE, b'a');
        c.bus.write8(OTHER_MOVIE_FILE + 1, 0);
        c.bus.write32(MOVIE_ALLOCATORS, MOVIE_ALLOCATOR);
        c.bus.write32(MOVIE_ALLOCATORS + 8, 0x8000_0400);
        for app in [APP, OTHER_APP] {
            c.bus
                .write32(app + APP_HAS_INPUT, (case == 3 || case == 5) as u32);
            c.bus.write32(app + APP_INPUTS, INPUT);
            c.bus.write32(app + APP_INPUTS + 4, OTHER_INPUT);
            c.bus.write32(
                app + APP_ASYNC,
                if (case == 3 || case == 4) && (mutate == 0 || app == OTHER_APP) {
                    PARTICLES
                } else {
                    0
                },
            );
        }
        if mutate != 0 && case != 23 {
            c.bus.write32(APP + APP_INPUTS + 4, INPUT);
        }
        c.bus.write32(INPUT, if case == 23 { 0 } else { DEVICE });
        c.bus.write32(OTHER_INPUT, OTHER_DEVICE);
        c.bus.write32(DEVICE, 1);
        c.bus.write32(OTHER_DEVICE, (case != 23) as u32);
        // A third of the cases adopt the App's inputs (after every raw write): the pad word
        // is then read from the typed object.
        if case % 3 == 0 {
            for input in [INPUT, OTHER_INPUT] {
                c.note_block(input, 8);
                c.object::<ssx3_game_base::input::Input>(input);
            }
        }
        if no_movie {
            // These untouched high words are zero in fresh RAM; only the low
            // fields used by this branch need a private fixture.
            for field in [module::BOOT_PLAYER, module::BOOT_FINISHED] {
                assert_eq!(c.bus.read32(this + field), 0);
            }
            vtable_entry(c, FE_CAMERA_VTABLE, CAMERA_UPDATE_SLOT, CAMERA_UPDATE);
            c.bus.write32(this + module::UI, STATE);
            c.bus.write32(this + module::CAMERA_VTABLE, TABLE);
            c.bus.write16(
                TABLE + CAMERA_UPDATE_SLOT,
                if case % 2 == 0 { 0xffe0 } else { 0x20 },
            );
            c.bus.write32(TABLE + CAMERA_UPDATE_SLOT + 4, CAMERA_UPDATE);
        } else {
            c.bus
                .write32(this + module::BOOT_PLAYER, if existing { MOVIE } else { 0 });
            c.bus.write32(this + module::BOOT_SKIPPABLE, 0x51);
            c.bus
                .write32(this + module::BOOT_FINISHED, (case <= 1) as u32);
        }
    }

    // Real option initialization and both Open APIs, every movie choice, all
    // skip buttons/controllers, live callback mutations, and every call unwind.
    #[test]
    fn boot_movies_update_boundary() {
        let mut fixtures = (0..34).map(|case| (case, u32::MAX)).collect::<Vec<_>>();
        fixtures.extend((0..21).map(|unwind| (9, unwind)));
        fixtures.extend((0..8).map(|unwind| (3, unwind)));
        fixtures.extend((0..5).map(|unwind| (2, unwind)));
        fakes::boundary_mapped(
            boot_movies_update_a,
            fixtures.len() as u32,
            &|c, seed| {
                let (case, unwind) = fixtures[seed as usize % fixtures.len()];
                setup_boot(c, seed, case, unwind);
            },
            value_internal_calls,
            &[],
        );
    }

    // Mount's real pointer/value contracts, failure and high-bit handles,
    // live source/map reads (including a bank/map alias), and all unwinds.
    #[test]
    fn fe_module_load_anim_data_2_boundary() {
        let mut fixtures = (0..12).map(|case| (case, u32::MAX)).collect::<Vec<_>>();
        fixtures.extend((0..11).map(|unwind| (5, unwind)));
        fixtures.extend((0..6).map(|unwind| (0, unwind)));
        fakes::boundary_mapped(
            fe_module_load_anim_data_2_a,
            fixtures.len() as u32,
            &|c, seed| {
                setup(c, seed, 0x001a_2b00);
                let (case, unwind) = fixtures[seed as usize % fixtures.len()];
                c.bus.write32(UNWIND, unwind);
                c.bus.write32(MUTATE, case % 2);
                c.bus.write32(
                    MOUNT_REQUEST,
                    [0, 0x8000_0007, 0x1234, 0x9000_0007][case as usize % 4],
                );
                c.bus
                    .write32(MOUNT_STATUS, [0, 1, 2, u32::MAX][case as usize / 2 % 4]);
                c.bus.write32(
                    MOUNT_HANDLE,
                    if case == 10 {
                        0
                    } else {
                        [0, 0x8000_ffff, 0xdead_beef, OTHER_STATE][case as usize % 4]
                    },
                );
                c.bus
                    .write32(UNMOUNT_REQUEST, if case % 3 == 0 { 0 } else { 0x8000_0009 });
                c.bus.write32(REQUEST_PHASE, 0);
                c.bus
                    .write64(SOURCE_RESULT, 0xfedc_ba98_0000_0000 | OTHER_STATE as u64);
                c.bus
                    .write64(SECOND_ALLOCATION, 0x1234_5678_0000_0000 | BANK as u64);
                c.bus.write32(global(c, CHAR_SOURCE_GP), MOVIE_FILE);
                c.bus.write32(global(c, ANIM_MAP_GP), STATE);
                c.bus.write32(
                    global(c, BANKS_GP),
                    if case == 4 || case == 8 {
                        global(c, ANIM_MAP_GP)
                    } else {
                        BANKS
                    },
                );
                c.bus.write32(BANKS, 0x1234_5678);
                c.bus.write32(OTHER_BANKS, 0x9876_5432);
            },
            value_internal_calls,
            &[],
        );
    }

    /// A button ends the movie that plays: the pad's count is the typed pad's, its block still
    /// holds zero.
    #[test]
    fn boot_movies_end_on_a_button_of_the_typed_pad() {
        for typed_count in [0, 24] {
            let mut c = difftest::fresh();
            setup_boot(&mut c, 0, 25, u32::MAX);
            for pad in [DEVICE, OTHER_DEVICE] {
                c.bus.write32(pad, 0);
            }
            ssx3_game_input::pad::pad(&mut c, DEVICE).count = typed_count;
            boot_movies_update_a(&mut c);
            let finished = c.bus.read32(EXIT_THIS + module::BOOT_FINISHED);
            let player = c.bus.read32(EXIT_THIS + module::BOOT_PLAYER);
            let want = if typed_count == 0 { (0, MOVIE) } else { (1, 0) };
            assert_eq!((finished, player), want, "{typed_count} buttons");
        }
    }
}
