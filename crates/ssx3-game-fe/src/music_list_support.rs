//! Request-line song ordering, music-mode decisions and their UI leaves.

use crate::abi;
use crate::call::{Flow, Unwound};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{MUSIC_SYS, read_audio, read_audio_base, with_audio};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::ui::{TextureElement, read_texture_element};

const SONG_ORDER: u32 = 0x4c;
const SONG_COUNT: u32 = 0x14c;
const FIRST_SONG: u32 = 0x150;
const ENABLED_SONGS: u32 = 0x158;
const OWNED_SONGS: u32 = 0x160;
const SONG_ICONS: u32 = 0x194;
const ENABLED_COLOR: u32 = 0x204;
const OWNED_COLOR: u32 = 0x208;
const LOCKED_COLOR: u32 = 0x20c;
const WIDGET_VTABLE: u32 = 8;
const SHOW_SLOT: u32 = 0x48;
const WIDGET_COLOR: u32 = 0x78;
const WIDGET_COLOR_SECONDARY: u32 = 0x7c;
const TEXTURE_ITEMS: u32 = 0xc;
const TEXTURE_COUNT: u32 = 0x10;
const MENU_ITEMS: u32 = 0x74;
const MENU_FLAGS: u32 = 0x90;
const MENU_SCROLL_CURSOR: u32 = 0x95;
const MENU_VISIBLE_ITEMS: u32 = 0x96;
const MENU_ITEM_COUNT: u32 = 0x97;
const MENU_FIRST_ITEM: u32 = 0x98;
const LIST_COUNT: u32 = 0x0039_79c0;
const REQUEST_CREDIT: u32 = 0x168;
const REQUEST_CAN_BUY: u32 = 0x16c;
const REQUEST_HELP: u32 = 0x1f4;
const REQUEST_HELP_BACK: u32 = 0x1f8;
const REQUEST_PLAY: u32 = 0x1fc;
const REQUEST_PLAY_BACK: u32 = 0x200;
const APP_ONLINE: u32 = 0x84;
const SET_STRING: u32 = 0x003a_0c50;
const HASH: u32 = 0x0031_7670;
const SET_TEXT_ID: u32 = 0x003a_1000;
const SONG_PRICE: u32 = 0x0019_8ae8;
const EMPTY_STRING: u64 = 0x004a_1390;
const DISABLE_KEY: u64 = 0x0046_0738;
const ENABLE_KEY: u64 = 0x0046_0748;
const BUY_KEY: u64 = 0x0046_0758;
const AUDIO_PLAYER: u32 = 0x118;
#[cfg(test)]
const AUDIO_DEFAULT_PLAYLIST: u32 = 0x518;
#[cfg(test)]
const AUDIO_MUSIC_ACTIVE: u32 = 0x530;
#[cfg(test)]
const AUDIO_MUSIC_MODE: u32 = 0x608c;
#[cfg(test)]
const AUDIO_REQUEST_PLAYLIST: u32 = 0x6098;
#[cfg(test)]
const AUDIO_FADE_STATE: u32 = 0x5fd0;
#[cfg(test)]
const AUDIO_FADE_TIME: u32 = 0x5fd4;
#[cfg(test)]
const AUDIO_CHANNEL_ENABLED: u32 = 0x62b8;
#[cfg(test)]
const PLAYER_SONG_COUNT: u32 = 0x3ec;
const CONFIG: u32 = 0x0053_5610;
const CONFIG_LAST_BLOCK: u32 = 0x260;
const SET_PLAYLIST: u32 = 0x002b_4070;
const BE_GET: u32 = 0x0014_dc80;
const BE_INTERFACE: u32 = 0x0014_dd58;
const SET_CHANNEL_ENABLED: u32 = 0x0028_7558;
const IS_IN_GAME: u32 = 0x0028_b1b0;
const SONG_TAG: u32 = 0x002b_49e0;
const CURRENT_SONG_ENABLED: u32 = 0x002b_4af0;
const SELECT_SONG: u32 = 0x0028_d488;
const PLAY_MUSIC: u32 = 0x0028_cf98;
const GET_CHANNEL_VOLUME: u32 = 0x0028_7920;
const SET_CHANNEL_VOLUME: u32 = 0x0028_7700;
const CLEAR_PLAYLIST: u32 = 0x002b_3eb0;
const ENABLE_SONG: u32 = 0x002b_3fe8;
const EMPTY_PLAYLIST_HOOK: u32 = 0x002b_4060;

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

fn call(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    // These bridges change only the arguments the old caller prepared. In
    // particular, volume/playlist callees retain their full ABI passthrough.
    Ok(icall(c, target, &Args::whole(arguments))?.v0)
}

pub fn sort_song_list(c: &mut Cpu, this: u64) {
    let mut output = field(this, SONG_ORDER);
    for selected in [true, false] {
        let mut index = 0u32;
        // The output can overlap count/mask on malformed oversized lists.
        // Both words therefore remain live, including between the two passes.
        while (index as i32 as i64) < c.lw(field(this, SONG_COUNT)) as i64 {
            let mask = c.ld(field(this, OWNED_SONGS));
            if ((mask >> (index & 63)) & 1 != 0) == selected {
                c.sw(output, index as u64);
                output = output.wrapping_add(4);
            }
            index = index.wrapping_add(1);
        }
    }
}

fn show(c: &mut Cpu, widget: u64, visible: bool) -> Flow {
    let table = c.lw(field(widget, WIDGET_VTABLE));
    let delta = c.lh(field(table, SHOW_SLOT)) as u32;
    let target = c.lw(field(table, SHOW_SLOT + 4)) as u32;
    call(
        c,
        target,
        &[
            sx((widget as u32).wrapping_add(delta)),
            u64::from(visible),
            widget,
        ],
    )?;
    Ok(())
}

fn show_song_icon(c: &mut Cpu, widget: u64) -> Flow {
    let table = c.lw(field(widget, WIDGET_VTABLE));
    let delta = c.lh(field(table, SHOW_SLOT)) as u32;
    let target = c.lw(field(table, SHOW_SLOT + 4));
    // This call site uses a2 for the method and a3 for the unadjusted icon.
    call(
        c,
        target as u32,
        &[sx((widget as u32).wrapping_add(delta)), 1, target, widget],
    )?;
    Ok(())
}

pub fn update_song_icons(c: &mut Cpu, this: u64) -> Flow {
    for row in 0..8u32 {
        let icon_field = field(this, SONG_ICONS + row * 4);
        let icon = c.lw(icon_field);
        show(c, icon, false)?;
        let first = c.lw(field(this, FIRST_SONG)) as u32;
        let count = c.lw(field(this, SONG_COUNT)) as i64;
        let index = first.wrapping_add(row);
        if (index as i32 as i64) < count {
            let icon = c.lw(icon_field);
            let song = c.lw(field(this, SONG_ORDER.wrapping_add(index.wrapping_mul(4))));
            show_song_icon(c, icon)?;
            let enabled = c.ld(field(this, ENABLED_SONGS));
            let color_offset = if enabled >> (song & 63) & 1 != 0 {
                ENABLED_COLOR
            } else if c.ld(field(this, OWNED_SONGS)) >> (song & 63) & 1 != 0 {
                OWNED_COLOR
            } else {
                LOCKED_COLOR
            };
            let icon = c.lw(icon_field);
            let color = c.lw(field(this, color_offset));
            c.sw(field(icon, WIDGET_COLOR), u64::MAX);
            c.sw(field(icon, WIDGET_COLOR_SECONDARY), color);
        }
    }
    Ok(())
}

enum SongHelp {
    Disable,
    Enable,
    Buy {
        counted_songs: u32,
        scanned_mask: Option<u64>,
    },
}

pub fn update_buttons(c: &mut Cpu, this: u64, song: u64, app_slot: u32) -> Flow {
    let text = c.lw(field(this, REQUEST_HELP));
    if text != 0 {
        call(c, SET_STRING, &[text, EMPTY_STRING])?;
        let text = c.lw(field(this, REQUEST_HELP));
        show(c, text, false)?;
        let back = c.lw(field(this, REQUEST_HELP_BACK));
        show(c, back, false)?;
        let bit = 1u64 << (song & 63);
        let help = if c.ld(field(this, OWNED_SONGS)) & bit != 0 {
            let enabled = c.ld(field(this, ENABLED_SONGS));
            if enabled & !bit != 0 && enabled & bit != 0 {
                Some(SongHelp::Disable)
            } else if enabled & bit == 0 {
                Some(SongHelp::Enable)
            } else {
                None
            }
        } else if c.lw(field(this, REQUEST_CAN_BUY)) != 0 {
            let price = call(c, SONG_PRICE, &[this, song])? as i64;
            let credit = c.lw(field(this, REQUEST_CREDIT)) as i64;
            if credit >= price {
                Some(SongHelp::Buy {
                    counted_songs: 0,
                    scanned_mask: None,
                })
            } else {
                let owned_songs = c.ld(field(this, OWNED_SONGS));
                let counted_songs = owned_songs.count_ones();
                if counted_songs < 6 {
                    Some(SongHelp::Buy {
                        counted_songs,
                        scanned_mask: Some(owned_songs),
                    })
                } else {
                    None
                }
            }
        } else {
            None
        };
        if let Some(help) = help {
            // The buy call retains the optional scan's accumulator and mask.
            let id = match help {
                SongHelp::Disable => call(c, HASH, &[DISABLE_KEY])?,
                SongHelp::Enable => call(c, HASH, &[ENABLE_KEY])?,
                SongHelp::Buy {
                    counted_songs,
                    scanned_mask: None,
                } => call(c, HASH, &[BUY_KEY, u64::from(counted_songs)])?,
                SongHelp::Buy {
                    counted_songs,
                    scanned_mask: Some(mask),
                } => call(c, HASH, &[BUY_KEY, u64::from(counted_songs), mask])?,
            };
            let text = c.lw(field(this, REQUEST_HELP));
            call(c, SET_TEXT_ID, &[text, id])?;
            let text = c.lw(field(this, REQUEST_HELP));
            show(c, text, true)?;
            let back = c.lw(field(this, REQUEST_HELP_BACK));
            show(c, back, true)?;
        }
    }

    let app = c.lw(app_slot);
    let online = c.lw(field(app, APP_ONLINE));
    let play = c.lw(field(this, REQUEST_PLAY));
    let visible = online == 0 || c.ld(field(this, OWNED_SONGS)) >> (song & 63) & 1 != 0;
    show(c, play, visible)?;
    let back = c.lw(field(this, REQUEST_PLAY_BACK));
    show(c, back, visible)
}

// The old config snapshot was private scratch, not an external buffer. Only
// its flag is a native value. Its final copy lanes nevertheless crossed the
// legacy channel/volume ABI: keep those exact wide passthrough words here.
fn config_channel_call(c: &mut Cpu, this: u64, request: bool) -> Flow {
    let flags = c.lw(CONFIG);
    let (a2_offset, a3_offset, t0_offset) = if request {
        (0x10, 0x18, 0x20)
    } else {
        (8, 0x10, 0x18)
    };
    let a2 = c.ld(CONFIG + CONFIG_LAST_BLOCK + a2_offset);
    let a3 = c.ld(CONFIG + CONFIG_LAST_BLOCK + a3_offset);
    let t0 = c.ld(CONFIG + CONFIG_LAST_BLOCK + t0_offset);
    call(
        c,
        SET_CHANNEL_ENABLED,
        &[this, (flags >> 17) & 1, a2, a3, t0],
    )?;
    Ok(())
}

fn play_music(c: &mut Cpu, this: u64) -> Flow {
    call(c, PLAY_MUSIC, &[this, 0, 0, u64::MAX, 0])?;
    Ok(())
}

/// `radio_mode_id` (the music mode), sign-extended.
fn music_mode(c: &mut Cpu, audio: u64) -> u64 {
    read_audio(c, audio as u32, |a| sx(a.radio_mode_id as u32))
}

/// `mNumFESongs` of the music player at `player`, sign-extended.
fn music_num_fe_songs(c: &mut Cpu, player: u64) -> u64 {
    read_audio_base(c, player as u32, MUSIC_SYS, |a| {
        sx(a.music_num_fe_songs as u32)
    })
}

pub fn set_music_mode(c: &mut Cpu, this: u64, mode: u64) -> Flow {
    if music_mode(c, this) == mode {
        return Ok(());
    }
    with_audio(c, this as u32, |a| a.radio_mode_id = mode as i32);
    let player = sx(field(this, AUDIO_PLAYER));
    match mode {
        0 | 1 | 3 => {
            let request = mode != 0;
            let playlist = read_audio(c, this as u32, |a| {
                if request {
                    a.radio_play_list
                } else {
                    a.music_default_active_map
                }
            });
            call(c, SET_PLAYLIST, &[player, playlist])?;
            let be = call(c, BE_GET, &[])?;
            call(c, BE_INTERFACE, &[be, 4])?;
            config_channel_call(c, this, request)?;
            if request && read_audio(c, this as u32, |a| a.radio_play_list) == 0 {
                return Ok(());
            }
            if call(c, IS_IN_GAME, &[])? == 0
                || read_audio(c, this as u32, |a| a.music_song_playing) == 0
            {
                return Ok(());
            }
            let tag = call(c, SONG_TAG, &[player])?;
            if request {
                if sx((tag as u32).wrapping_sub(1)) < 3 {
                    return Ok(());
                }
                if call(c, CURRENT_SONG_ENABLED, &[player])? != 0 && tag != 0x12d {
                    return Ok(());
                }
            } else if sx((tag as u32).wrapping_sub(101)) >= 3 {
                return Ok(());
            }
            call(c, SELECT_SONG, &[this])?;
            play_music(c, this)?;
        }
        2 => {
            call(c, SET_CHANNEL_ENABLED, &[this, 0])?;
            if call(c, IS_IN_GAME, &[])? == 0 {
                return Ok(());
            }
            let tag = call(c, SONG_TAG, &[player])?;
            if sx((tag as u32).wrapping_sub(101)) < 3 {
                return Ok(());
            }
            play_music(c, this)?;
            with_audio(c, this as u32, |a| {
                a.cur_big_challenge_type = 0;
                a.in_big_challenge = 0;
            });
        }
        _ => {}
    }
    Ok(())
}

pub fn texture_set_find(c: &mut Cpu, this: u64, hash: u64) -> u64 {
    let count = c.lw(field(this, TEXTURE_COUNT)) as i64;
    if count <= 0 {
        return 0;
    }
    let mut item = c.lw(field(this, TEXTURE_ITEMS));
    let mut index = 0u32;
    loop {
        if sx(read_texture_element(c, item as u32, |e| e.hash_id)) == hash {
            return item;
        }
        index = index.wrapping_add(1);
        item = sx(field(item, TextureElement::STRIDE));
        if (index as i32 as i64) >= count {
            return 0;
        }
    }
}

pub fn reset_scroll(c: &mut Cpu, this: u64, visible_items: u64) -> Flow {
    c.sb(field(this, MENU_SCROLL_CURSOR), 0);
    let flags = c.lw(field(this, MENU_FLAGS));
    c.sb(field(this, MENU_VISIBLE_ITEMS), visible_items);
    c.sw(field(this, MENU_FLAGS), flags | 4);
    let count = call(c, LIST_COUNT, &[sx(field(this, MENU_ITEMS))])?;
    c.sb(field(this, MENU_ITEM_COUNT), count);
    c.sb(field(this, MENU_FIRST_ITEM), 0);
    Ok(())
}

pub fn set_music_channel_enabled(c: &mut Cpu, this: u64, enabled: u64) -> Flow {
    let active = if enabled != 0 {
        let mode = music_mode(c, this);
        mode != 2 && mode != 3
    } else {
        false
    };
    let volume = if active { channel_volume(c, this)? } else { 0 };
    set_channel_volume(c, this, volume)?;
    with_audio(c, this as u32, |a| a.dj_speech = i32::from(active));
    Ok(())
}

fn channel_volume(c: &mut Cpu, this: u64) -> Result<u32, Unwound> {
    call(c, GET_CHANNEL_VOLUME, &[this, 1])?;
    Ok(c.f[0])
}

fn set_channel_volume(c: &mut Cpu, this: u64, bits: u32) -> Flow {
    c.f[12] = bits;
    call(c, SET_CHANNEL_VOLUME, &[this, 2])?;
    Ok(())
}

pub fn set_playlist_mask(c: &mut Cpu, player: u64, mask: u64) -> Flow {
    call(c, CLEAR_PLAYLIST, &[player, mask])?;
    let mut index = 0u32;
    while (index as i32 as i64) < music_num_fe_songs(c, player) as i64 {
        if mask >> (index & 63) & 1 != 0 {
            call(c, ENABLE_SONG, &[player, sx(index)])?;
        }
        index = index.wrapping_add(1);
    }
    call(c, EMPTY_PLAYLIST_HOOK, &[player])?;
    Ok(())
}

fn sort_adapter(c: &mut Cpu) {
    adapt(c, sort_adapter_entry)
}

fn sort_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    sort_song_list(c, this);
    Ok(Out::VOID)
}

fn icons_adapter(c: &mut Cpu) {
    adapt(c, icons_adapter_entry)
}

fn icons_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    update_song_icons(c, this)?;
    Ok(Out::VOID)
}

fn texture_adapter(c: &mut Cpu) {
    adapt(c, texture_adapter_entry)
}

fn texture_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let hash = a.d(1);
    Ok(Out::raw(texture_set_find(c, this, hash)))
}

fn scroll_adapter(c: &mut Cpu) {
    adapt(c, scroll_adapter_entry)
}

fn scroll_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let visible_items = a.d(1);
    reset_scroll(c, this, visible_items)?;
    Ok(Out::VOID)
}

fn mode_adapter(c: &mut Cpu) {
    adapt(c, mode_adapter_entry)
}

fn mode_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let argument = a.d(1);
    set_music_mode(c, this, argument)?;
    Ok(Out::VOID)
}

fn channel_adapter(c: &mut Cpu) {
    adapt(c, channel_adapter_entry)
}

fn channel_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let argument = a.d(1);
    set_music_channel_enabled(c, this, argument)?;
    Ok(Out::VOID)
}

fn playlist_adapter(c: &mut Cpu) {
    adapt(c, playlist_adapter_entry)
}

fn playlist_adapter_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let argument = a.d(1);
    set_playlist_mask(c, this, argument)?;
    Ok(Out::VOID)
}

fn buttons_adapter(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = abi::arg64(c, 0);
    let song = abi::arg64(c, 1);
    let app_slot = (c.g[GP][0] as u32).wrapping_sub(0x848);
    if update_buttons(c, this, song, app_slot).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

/// SSXAudioSystem_SetMusicChannelEnabled called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_channel_adapter(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00287558;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(channel_adapter)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let this = ssx3_ee_rt::cpu::sx(x0);
        let argument = ssx3_ee_rt::cpu::sx(x1);
        if set_music_channel_enabled(c, this, argument).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SSXAudioSystem_SetMusicMode called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_mode_adapter(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0028bf78;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(mode_adapter)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let this = ssx3_ee_rt::cpu::sx(x0);
        let argument = ssx3_ee_rt::cpu::sx(x1);
        if set_music_mode(c, this, argument).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// UITextureSet_Find called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_texture_adapter(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00398380;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(texture_adapter)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let this = ssx3_ee_rt::cpu::sx(x0);
        let hash = ssx3_ee_rt::cpu::sx(x1);
        c.g[V0][0] = texture_set_find(c, this, hash);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0019_7ad8,
        sort_adapter,
        "cFEStateRequestLine_SortSongList",
    ),
    (
        0x0019_7ca0,
        icons_adapter,
        "cFEStateRequestLine_UpdateSongIcons",
    ),
    (
        0x0019_8340,
        buttons_adapter,
        "cFEStateRequestLine_UpdateButtons",
    ),
    (0x0028_bf78, mode_adapter, "SSXAudioSystem_SetMusicMode"),
    (0x0039_8380, texture_adapter, "UITextureSet_Find"),
    (0x0039_b760, scroll_adapter, "UIMenu_ResetScroll"),
    (
        0x0028_7558,
        channel_adapter,
        "SSXAudioSystem_SetMusicChannelEnabled",
    ),
    (0x002b_4070, playlist_adapter, "MusicPlayer_SetPlaylistMask"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, DATA, fakes};
    const TEXTURE_SIZE: u32 = TextureElement::STRIDE;
    const TEXTURE_HASH: u32 = 0x1c;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, T0, T1, T2, T3};

    const GATE: u32 = DATA + 0x3f070;
    const MAGIC: u32 = 0x6e12_0011;
    const BASE: u32 = DATA + 0xb8000;
    const CALL_COUNT: u32 = BASE;
    const UNWIND_AT: u32 = BASE + 4;
    const OUTCOME: u32 = BASE + 8;
    const FLAGS: u32 = BASE + 12;
    const ANSWER: u32 = BASE + 16;
    const RESULT: u32 = BASE + 24;
    const UNTOUCHED: u32 = BASE + 32;
    const PRICE_ANSWER: u32 = BASE + 40;
    const TAG_ANSWER: u32 = BASE + 48;
    const IN_GAME_ANSWER: u32 = BASE + 56;
    const CURRENT_ANSWER: u32 = BASE + 64;
    const VOLUME_BITS: u32 = BASE + 72;
    const ENABLE_CALLS: u32 = BASE + 76;
    const COUNT_AFTER: u32 = BASE + 80;
    const ACTIVE_AFTER: u32 = BASE + 84;
    const CREDIT_AFTER: u32 = BASE + 88;
    const MASK_AFTER: u32 = BASE + 96;
    const PLAYLIST_AFTER: u32 = BASE + 104;
    const SELF: u32 = BASE + 0x200;
    const WIDGETS: u32 = BASE + 0x1000;
    const REPLACEMENTS: u32 = BASE + 0x2000;
    const TABLE: u32 = BASE + 0x3000;
    const OTHER_TABLE: u32 = BASE + 0x3100;
    const JOURNAL: u32 = BASE + 0x4000;
    const ITEMS: u32 = BASE + 0x7000;
    const AUDIO: u32 = BASE + 0x8000;
    const APP: u32 = BASE + 0xf000;
    const SHOW: u32 = 0x003a_4a88;
    const MUTATE_ICONS: u32 = 1;
    const MUTATE_MENU: u32 = 2;
    const MUTATE_BUTTONS: u32 = 4;
    const MUTATE_PRICE: u32 = 8;
    const MUTATE_MODE: u32 = 16;
    const MUTATE_CONFIG: u32 = 32;
    const MUTATE_CHANNEL: u32 = 64;
    const MUTATE_PLAYLIST: u32 = 128;
    const MUTATE_CLEAR: u32 = 256;

    // Narrow records are proven contracts (price a0/a1; PlayMusic a0..t0).
    // Eight-word records additionally enforce complete legacy passthrough of
    // hash, visibility, sound and text bridges, including f14/f15.
    fn record(c: &mut Cpu, target: u32, argc: usize) -> [u64; 8] {
        let args = [A0, A1, A2, A3, T0, T1, T2, T3].map(|reg| c.g[reg][0]);
        let n = c.bus.read32(CALL_COUNT);
        assert!(n < 96, "bounded music/UI fake journal");
        c.bus.write32(CALL_COUNT, n + 1);
        let at = JOURNAL + n * 0x60;
        c.bus.write32(at, target);
        for (i, &arg) in args.iter().take(argc).enumerate() {
            c.bus.write64(at + 8 + i as u32 * 8, arg);
        }
        if argc == 8 {
            c.bus.write32(at + 0x48, c.f[14]);
            c.bus.write32(at + 0x4c, c.f[15]);
        }
        // The shared log has no per-target ABI. Normalize only the registers
        // excluded by those established narrow contracts, not unknown inputs.
        for reg in argc.min(4)..4 {
            c.g[A0 + reg][0] = 0;
        }
        fakes::fake_call(c, target);
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix(target as u64 ^ (n as u64) << 32 ^ i as u64);
        }
        c.f[14] = fakes::mix(target as u64 ^ n as u64) as u32;
        c.f[15] = !c.f[14];
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
        args
    }

    macro_rules! fake {
        ($name:ident, $previous:ident, $generated:path, $body:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fakes::fall_back(c);
                }
                ($body)(c);
            }
        };
    }

    fake!(
        fake_list_count,
        PREV_LIST_COUNT,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            let args = record(c, LIST_COUNT, 1);
            assert_eq!(args[0], sx(SELF + MENU_ITEMS));
            if c.bus.read32(FLAGS) & MUTATE_MENU != 0 {
                c.bus.write32(SELF + MENU_FLAGS, 0xa5a5_5a5a);
                c.bus.write8(SELF + MENU_SCROLL_CURSOR, 7);
                c.bus.write8(SELF + MENU_VISIBLE_ITEMS, 11);
                c.bus.write8(SELF + MENU_ITEM_COUNT, 13);
                c.bus.write8(SELF + MENU_FIRST_ITEM, 17);
            }
            c.g[V0][0] = c.bus.read64(ANSWER);
        }
    );

    fake!(
        fake_show,
        PREV_SHOW,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            let args = record(c, SHOW, 8);
            if c.bus.read32(FLAGS) & MUTATE_ICONS != 0 {
                for row in 0..8u32 {
                    c.bus
                        .write32(SELF + SONG_ICONS + row * 4, REPLACEMENTS + row * 0x100);
                    c.bus.write32(SELF + SONG_ORDER + row * 4, (row + 1) % 3);
                }
                c.bus.write32(SELF + FIRST_SONG, 0);
                c.bus.write32(SELF + SONG_COUNT, 5);
                // Colors and masks are read only after the visible callback.
                c.bus.write64(SELF + ENABLED_SONGS, 1);
                c.bus.write64(SELF + OWNED_SONGS, 3);
                c.bus.write32(SELF + ENABLED_COLOR, 0x91ab_cdef);
                c.bus.write32(SELF + OWNED_COLOR, 0x8123_4567);
                c.bus.write32(SELF + LOCKED_COLOR, 0xfedc_ba98);
            }
            if c.bus.read32(FLAGS) & MUTATE_BUTTONS != 0 {
                button_objects(c, REPLACEMENTS);
                c.bus.write32(APP + APP_ONLINE, 1);
                let mask = c.bus.read64(MASK_AFTER);
                c.bus.write64(SELF + OWNED_SONGS, mask);
            }
            // Both positive and negative this adjustments remain inside a widget.
            let object = args[0] as u32;
            assert!((WIDGETS - 16..REPLACEMENTS + 0x810).contains(&object));
        }
    );

    fn button_objects(c: &mut Cpu, base: u32) {
        for (i, offset) in [
            REQUEST_HELP,
            REQUEST_HELP_BACK,
            REQUEST_PLAY,
            REQUEST_PLAY_BACK,
        ]
        .into_iter()
        .enumerate()
        {
            c.bus.write32(SELF + offset, base + i as u32 * 0x100);
        }
    }

    fake!(
        fake_string,
        PREV_STRING,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            let args = record(c, SET_STRING, 8);
            assert_eq!(args[1], EMPTY_STRING);
            c.bus.write32(args[0] as u32 + WIDGET_COLOR, 0x1122_3344);
            if c.bus.read32(FLAGS) & MUTATE_BUTTONS != 0 {
                button_objects(c, REPLACEMENTS);
            }
        }
    );

    fake!(
        fake_hash,
        PREV_HASH,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            let args = record(c, HASH, 8);
            assert!([DISABLE_KEY, ENABLE_KEY, BUY_KEY].contains(&args[0]));
            if args[0] == BUY_KEY {
                assert!(args[1] < 6);
            }
            c.g[V0][0] = 0x1234_5678_8123_4000 ^ args[0];
            if c.bus.read32(FLAGS) & MUTATE_BUTTONS != 0 {
                button_objects(c, REPLACEMENTS + 0x400);
            }
        }
    );

    fake!(
        fake_text_id,
        PREV_TEXT_ID,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            let args = record(c, SET_TEXT_ID, 8);
            c.bus.write64(args[0] as u32 + WIDGET_COLOR, args[1]);
            if c.bus.read32(FLAGS) & MUTATE_BUTTONS != 0 {
                button_objects(c, REPLACEMENTS);
            }
        }
    );

    fake!(
        fake_price,
        PREV_PRICE,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, SONG_PRICE, 2);
            c.g[V0][0] = c.bus.read64(PRICE_ANSWER);
            if c.bus.read32(FLAGS) & MUTATE_PRICE != 0 {
                let credit = c.bus.read32(CREDIT_AFTER);
                let mask = c.bus.read64(MASK_AFTER);
                c.bus.write32(SELF + REQUEST_CREDIT, credit);
                c.bus.write64(SELF + OWNED_SONGS, mask);
            }
        }
    );

    fake!(
        fake_set_playlist,
        PREV_SET_PLAYLIST,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, SET_PLAYLIST, 8);
            if c.bus.read32(FLAGS) & MUTATE_MODE != 0 {
                c.bus
                    .write64(AUDIO + AUDIO_DEFAULT_PLAYLIST, 0xfedc_ba98_7654_3210);
                c.bus.write64(AUDIO + AUDIO_REQUEST_PLAYLIST, 0);
            }
        }
    );

    fake!(
        fake_be,
        PREV_BE,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, BE_GET, 0);
            c.g[V0][0] = 0x1234_5678_8123_4567;
        }
    );

    fake!(
        fake_interface,
        PREV_INTERFACE,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            let args = record(c, BE_INTERFACE, 8);
            assert_eq!(args[1], 4);
            if c.bus.read32(FLAGS) & MUTATE_CONFIG != 0 {
                c.bus.write32(CONFIG, 1 << 17);
                for i in 0..5u32 {
                    c.bus.write64(
                        CONFIG + CONFIG_LAST_BLOCK + i * 8,
                        0xfedc_ba98_8000_0000 | i as u64,
                    );
                }
            }
        }
    );

    fake!(
        fake_set_channel,
        PREV_SET_CHANNEL,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, SET_CHANNEL_ENABLED, 8);
            if c.bus.read32(FLAGS) & MUTATE_MODE != 0 {
                let playlist = c.bus.read64(PLAYLIST_AFTER);
                c.bus.write64(AUDIO + AUDIO_REQUEST_PLAYLIST, playlist);
            }
        }
    );

    fake!(
        fake_in_game,
        PREV_IN_GAME,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, IS_IN_GAME, 0);
            c.g[V0][0] = c.bus.read64(IN_GAME_ANSWER);
            if c.bus.read32(FLAGS) & MUTATE_MODE != 0 {
                let active = c.bus.read32(ACTIVE_AFTER);
                c.bus.write32(AUDIO + AUDIO_MUSIC_ACTIVE, active);
            }
        }
    );

    fake!(
        fake_tag,
        PREV_TAG,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, SONG_TAG, 1);
            c.g[V0][0] = c.bus.read64(TAG_ANSWER);
            if c.bus.read32(FLAGS) & MUTATE_MODE != 0 {
                c.bus.write32(AUDIO + AUDIO_MUSIC_MODE, 2);
            }
        }
    );

    fake!(
        fake_current,
        PREV_CURRENT,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, CURRENT_SONG_ENABLED, 1);
            c.g[V0][0] = c.bus.read64(CURRENT_ANSWER);
        }
    );

    fake!(
        fake_select,
        PREV_SELECT,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, SELECT_SONG, 1);
            c.bus.write32(AUDIO + AUDIO_FADE_STATE, 0x7654_3210);
        }
    );

    fake!(
        fake_play,
        PREV_PLAY,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            let args = record(c, PLAY_MUSIC, 5);
            assert_eq!(args[4], 0);
        }
    );

    fake!(
        fake_get_volume,
        PREV_GET_VOLUME,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            let args = record(c, GET_CHANNEL_VOLUME, 8);
            assert_eq!(args[1], 1);
            c.f[0] = c.bus.read32(VOLUME_BITS);
            if c.bus.read32(FLAGS) & MUTATE_CHANNEL != 0 {
                c.bus.write32(AUDIO + AUDIO_MUSIC_MODE, 2);
                c.bus.write32(AUDIO + AUDIO_CHANNEL_ENABLED, 0x7654_3210);
            }
        }
    );

    fake!(
        fake_set_volume,
        PREV_SET_VOLUME,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            let args = record(c, SET_CHANNEL_VOLUME, 8);
            assert_eq!(args[1], 2);
            if c.bus.read32(FLAGS) & MUTATE_CHANNEL != 0 {
                c.bus.write32(AUDIO + AUDIO_MUSIC_MODE, 3);
                c.bus.write32(AUDIO + AUDIO_CHANNEL_ENABLED, 0x89ab_cdef);
            }
        }
    );

    fake!(
        fake_clear,
        PREV_CLEAR,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, CLEAR_PLAYLIST, 8);
            if c.bus.read32(FLAGS) & MUTATE_CLEAR != 0 {
                let count = c.bus.read32(COUNT_AFTER);
                c.bus
                    .write32(AUDIO + AUDIO_PLAYER + PLAYER_SONG_COUNT, count);
            }
        }
    );

    fake!(
        fake_enable,
        PREV_ENABLE,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            let args = record(c, ENABLE_SONG, 8);
            assert!((args[1] as i64) >= 0 && args[1] < 66);
            let n = c.bus.read32(ENABLE_CALLS);
            assert!(n < 66);
            c.bus.write32(ENABLE_CALLS, n + 1);
            if c.bus.read32(FLAGS) & MUTATE_PLAYLIST != 0 {
                c.bus.write32(
                    AUDIO + AUDIO_PLAYER + PLAYER_SONG_COUNT,
                    if n == 0 { 4 } else { 1 },
                );
            }
        }
    );

    fake!(
        fake_empty,
        PREV_EMPTY,
        ssx3_game_base::difftest::fakes::deleted_body,
        |c: &mut Cpu| {
            record(c, EMPTY_PLAYLIST_HOOK, 8);
        }
    );

    fn wide(seed: u32, value: u32) -> u64 {
        value as u64
            | match seed % 3 {
                0 => 0,
                1 => 0x1234_5678_0000_0000,
                _ => 0xffff_ffff_0000_0000,
            }
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        difftest::elf_image(c);
        fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        for offset in (0..0x18000).step_by(4) {
            c.bus.write32(BASE + offset, 0);
        }
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(UNWIND_AT, u32::MAX);
        fakes::hook(0x003a_4a88, fake_show);
        fakes::hook(0x0039_79c0, fake_list_count);
        macro_rules! hook {
            ($slot:path, $fake:ident, $previous:ident) => {
                fakes::hook(ssx3_game_base::ports::named(stringify!($slot)), $fake);
            };
        }
        hook!(ee::s13::OVERRIDE_003A0C50, fake_string, PREV_STRING);
        hook!(ee::s10::OVERRIDE_00317670, fake_hash, PREV_HASH);
        hook!(ee::s13::OVERRIDE_003A1000, fake_text_id, PREV_TEXT_ID);
        hook!(ee::s03::OVERRIDE_00198AE8, fake_price, PREV_PRICE);
        hook!(
            ee::s08::OVERRIDE_002B4070,
            fake_set_playlist,
            PREV_SET_PLAYLIST
        );
        hook!(ee::s01::OVERRIDE_0014DC80, fake_be, PREV_BE);
        hook!(ee::s01::OVERRIDE_0014DD58, fake_interface, PREV_INTERFACE);
        hook!(
            ee::s07::OVERRIDE_00287558,
            fake_set_channel,
            PREV_SET_CHANNEL
        );
        hook!(ee::s07::OVERRIDE_0028B1B0, fake_in_game, PREV_IN_GAME);
        hook!(ee::s08::OVERRIDE_002B49E0, fake_tag, PREV_TAG);
        hook!(ee::s08::OVERRIDE_002B4AF0, fake_current, PREV_CURRENT);
        hook!(ee::s07::OVERRIDE_0028D488, fake_select, PREV_SELECT);
        hook!(ee::s07::OVERRIDE_0028CF98, fake_play, PREV_PLAY);
        hook!(ee::s07::OVERRIDE_00287920, fake_get_volume, PREV_GET_VOLUME);
        hook!(ee::s07::OVERRIDE_00287700, fake_set_volume, PREV_SET_VOLUME);
        hook!(ee::s08::OVERRIDE_002B3EB0, fake_clear, PREV_CLEAR);
        hook!(ee::s08::OVERRIDE_002B3FE8, fake_enable, PREV_ENABLE);
        hook!(ee::s08::OVERRIDE_002B4060, fake_empty, PREV_EMPTY);
        for (table, delta) in [(TABLE, -8i16), (OTHER_TABLE, 12i16)] {
            c.bus.write16(table + SHOW_SLOT, delta as u16);
            c.bus.write32(table + SHOW_SLOT + 4, SHOW);
        }
        for row in 0..8u32 {
            c.bus
                .write32(SELF + SONG_ICONS + row * 4, WIDGETS + row * 0x100);
            c.bus.write32(WIDGETS + row * 0x100 + WIDGET_VTABLE, TABLE);
            c.bus
                .write32(REPLACEMENTS + row * 0x100 + WIDGET_VTABLE, OTHER_TABLE);
        }
        button_objects(c, WIDGETS);
        c.bus.write32((c.g[GP][0] as u32).wrapping_sub(0x848), APP);
        c.g[A0][0] = wide(seed, SELF);
    }

    fn outcome(c: &mut Cpu, body: GuestFn) {
        let ra = c.g[RA][0] as u32;
        body(c);
        c.bus.write32(OUTCOME, if c.pc == ra { 1 } else { c.pc });
    }

    fn leaf_passthrough(c: &mut Cpu) {
        for (i, reg) in [A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.bus.write64(BASE + 0x100 + i as u32 * 8, c.g[reg][0]);
        }
        c.bus.write32(BASE + 0x128, c.f[14]);
        c.bus.write32(BASE + 0x12c, c.f[15]);
    }

    fn new_sort(c: &mut Cpu) {
        sort_adapter(c);
        leaf_passthrough(c);
    }

    // Both partitions, empty/negative counts, bit 63, all/none selected,
    // repeated shift positions, and output aliasing the live count at item 64.
    #[test]
    fn sort_song_list_boundary() {
        fakes::boundary_mapped(
            new_sort,
            32,
            &|c, seed| {
                setup(c, seed, 0x0019_7ad8);
                let count = [0, u32::MAX, 1, 8, 63, 64, 65, 66][seed as usize % 8];
                let mask = [0, u64::MAX, 0x8000_0000_0000_0001, 0xa529_c310_f0f0_55aa]
                    [seed as usize / 8 % 4];
                c.bus.write32(SELF + SONG_COUNT, count);
                c.bus.write64(SELF + OWNED_SONGS, mask);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn new_icons(c: &mut Cpu) {
        outcome(c, icons_adapter);
    }

    // Hidden/visible rows, all three colors (including enabled precedence),
    // negative/wrapping indices, callback mutations and every full-list unwind.
    #[test]
    fn update_song_icons_boundary() {
        fakes::boundary(new_icons, 48, &|c, seed| {
            setup(c, seed, 0x0019_7ca0);
            let (first, count) = if seed >= 16 {
                (0, 8)
            } else {
                [
                    (0, 0),
                    (0, 3),
                    (0, 8),
                    (0, u32::MAX),
                    (u32::MAX - 1, 5),
                    (3, 10),
                    (0x7fff_fffc, 7),
                    (0x7fff_ffff, 0x7fff_ffff),
                ][seed as usize % 8]
            };
            c.bus.write32(SELF + FIRST_SONG, first);
            c.bus.write32(SELF + SONG_COUNT, count);
            c.bus.write64(SELF + ENABLED_SONGS, 0x8000_0000_0000_0009);
            c.bus.write64(SELF + OWNED_SONGS, 0x8000_0000_0000_000b);
            for index in -2i32..11 {
                c.bus.write32(
                    SELF.wrapping_add(SONG_ORDER)
                        .wrapping_add((index as u32).wrapping_mul(4)),
                    [0, 1, 2, 63][index.rem_euclid(4) as usize],
                );
            }
            c.bus.write32(SELF + ENABLED_COLOR, 0x8000_0001);
            c.bus.write32(SELF + OWNED_COLOR, 0xf000_0002);
            c.bus.write32(SELF + LOCKED_COLOR, 0x7fff_0003);
            if (8..16).contains(&seed) || seed >= 32 {
                c.bus.write32(FLAGS, MUTATE_ICONS);
            }
            if (16..32).contains(&seed) {
                c.bus.write32(UNWIND_AT, seed - 16);
            }
        });
    }

    fn new_buttons(c: &mut Cpu) {
        outcome(c, buttons_adapter);
    }

    fn setup_buttons(c: &mut Cpu, seed: u32) {
        setup(c, seed, 0x0019_8340);
        let variant = if (40..60).contains(&seed) {
            6
        } else if seed >= 60 {
            3
        } else {
            seed % 20
        };
        let mut song = wide(seed + 1, 1);
        let mut owned = 2;
        let mut enabled = 2;
        let mut credit = 49;
        let mut price = 50;
        let mut flags = 0;
        c.bus.write32(SELF + REQUEST_CAN_BUY, 1);
        c.bus.write32(APP + APP_ONLINE, seed % 2);
        match variant {
            0 => c.bus.write32(SELF + REQUEST_HELP, 0),
            1 => {}
            2 => enabled = 0,
            3 => enabled = 10,
            4 => enabled = 8,
            5 => {
                owned = 0;
                c.bus.write32(SELF + REQUEST_CAN_BUY, 0);
            }
            6 => {
                owned = 0x3d;
                credit = 100;
            }
            7 => owned = 0x3d,
            8 => owned = 0x8000_0000_0000_003d,
            9 => {
                owned = 0x7d;
                credit = i32::MAX as u32;
                price = 0x1234_5678_0000_0000;
            }
            10 => {
                owned = 0x7d;
                credit = i32::MIN as u32;
                price = 0xffff_ffff_0000_0000;
            }
            11 => {
                owned = 0x7d;
                credit = i32::MAX as u32;
                price = 0x8000_0000;
            }
            12 => {
                song = wide(seed, 63);
                owned = 1 << 63;
                enabled = 0;
            }
            13 => {
                song = wide(seed, 64);
                owned = 1;
                enabled = 1;
            }
            14 => {
                song = u64::MAX;
                owned = 1 << 63;
                enabled = (1 << 63) | 1;
            }
            15..=17 => {
                owned = if variant == 17 { 0x3d } else { 0x7d };
                flags |= MUTATE_PRICE;
                c.bus
                    .write32(CREDIT_AFTER, if variant == 15 { 100 } else { 0 });
            }
            18 => {
                owned = 0;
                credit = 50;
            }
            _ => {
                owned = 0;
                c.bus.write32(APP + APP_ONLINE, 1);
                c.bus.write32(SELF + REQUEST_CAN_BUY, 0);
            }
        }
        c.bus.write64(
            MASK_AFTER,
            match variant {
                16 => 0x3d,
                17 => 0x7d,
                _ => owned,
            },
        );
        c.bus.write64(SELF + OWNED_SONGS, owned);
        c.bus.write64(SELF + ENABLED_SONGS, enabled);
        c.bus.write32(SELF + REQUEST_CREDIT, credit);
        c.bus.write64(PRICE_ANSWER, price);
        c.g[A1][0] = song;
        if (20..40).contains(&seed) || (50..60).contains(&seed) || seed >= 69 {
            flags |= MUTATE_BUTTONS;
        }
        c.bus.write32(FLAGS, flags);
        if (40..60).contains(&seed) {
            c.bus.write32(UNWIND_AT, (seed - 40) % 10);
        } else if seed >= 60 {
            c.bus.write32(UNWIND_AT, (seed - 60) % 9);
        }
    }

    // Missing label; enable/disable/only-enabled choices; buy/no-buy at six
    // owned songs; signed wide prices; wide song ids/bit 63; online visibility;
    // callback object/mask/credit mutations and every call-site unwind.
    #[test]
    fn update_buttons_boundary() {
        fakes::boundary(new_buttons, 78, &setup_buttons);
    }

    fn new_mode(c: &mut Cpu) {
        outcome(c, mode_adapter);
    }

    fn setup_mode(c: &mut Cpu, seed: u32) {
        setup(c, seed, 0x0028_bf78);
        let variant = match seed {
            64..=71 => 5,
            72..=80 => 6,
            81..=84 => 7,
            85..=93 => 8,
            _ => seed % 32,
        };
        let mut mode = match variant {
            1 | 6 | 9 | 11 | 13 | 15 | 17 | 19 | 21 | 23 | 25 | 27 | 29 => 1,
            2 | 7 | 30 => 2,
            3 | 8 => 3,
            4 => 4,
            _ => 0,
        };
        let mut old = if variant < 4 { mode as u32 } else { 9 };
        let mut playlist = 0x8123_4567_0000_0000;
        let mut active = 1;
        let mut in_game = 1;
        let mut tag = if mode == 0 { 101 } else { 301 };
        let mut current = 1;
        match variant {
            9 => playlist = 0,
            10 | 11 => in_game = 0,
            12 | 13 => active = 0,
            14 => tag = 100,
            15 => tag = 1,
            16 => tag = 104,
            17 => tag = 3,
            18 => tag = 103,
            19 => tag = 4,
            20 => tag = 0x1234_5678_0000_0065,
            21 => tag = 0x1234_5678_0000_0001,
            22 => tag = u64::MAX,
            23 => tag = 0x1234_5678_0000_012d,
            24 => mode = 0x1234_5678_0000_0000,
            25 => mode = 0x1234_5678_0000_0001,
            26 => {
                mode = u64::MAX;
                old = u32::MAX;
            }
            27 => {
                current = 0;
                tag = 0x1234_5678_0000_012d;
            }
            28 => {
                in_game = 0x1234_5678_0000_0000;
                active = u32::MAX;
            }
            29 => {
                tag = 4;
                current = 0x1234_5678_0000_0000;
            }
            30 => {
                tag = 101;
                active = 0;
            }
            31 => {
                mode = 2;
                tag = 100;
                active = 0;
            }
            _ => {}
        }
        let flags = if seed >= 32 {
            MUTATE_MODE | MUTATE_CONFIG
        } else {
            0
        };
        c.bus.write32(FLAGS, flags);
        c.bus.write64(PLAYLIST_AFTER, playlist);
        c.bus.write32(ACTIVE_AFTER, active);
        c.bus.write32(AUDIO + AUDIO_MUSIC_MODE, old);
        c.bus
            .write64(AUDIO + AUDIO_DEFAULT_PLAYLIST, 0xfedc_ba98_0123_4567);
        c.bus.write64(AUDIO + AUDIO_REQUEST_PLAYLIST, playlist);
        c.bus.write32(AUDIO + AUDIO_MUSIC_ACTIVE, active);
        c.bus.write32(AUDIO + AUDIO_FADE_STATE, 0x89ab_cdef);
        c.bus.write32(AUDIO + AUDIO_FADE_TIME, 0x7654_3210);
        c.bus.write64(IN_GAME_ANSWER, in_game);
        c.bus.write64(TAG_ANSWER, tag);
        c.bus.write64(CURRENT_ANSWER, current);
        c.bus.write32(CONFIG, (seed % 2) << 17);
        for i in 0..5u32 {
            c.bus.write64(
                CONFIG + CONFIG_LAST_BLOCK + i * 8,
                0x1234_5678_8000_0100 | i as u64,
            );
        }
        c.g[A0][0] = wide(seed + 1, AUDIO);
        c.g[A1][0] = mode;
        let unwind = match seed {
            64..=71 => Some(seed - 64),
            72..=80 => Some(seed - 72),
            81..=84 => Some(seed - 81),
            85..=93 => Some(seed - 85),
            _ => None,
        };
        if let Some(at) = unwind {
            c.bus.write32(UNWIND_AT, at);
        }
    }

    // Unchanged/unknown/full-width modes; every mode and early exit; low-word
    // range checks versus the whole 64-bit 301 comparison; wide masks/booleans;
    // live config/playlist/active mutations; all four call-chain unwind sets.
    #[test]
    fn set_music_mode_boundary() {
        fakes::boundary(new_mode, 112, &setup_mode);
    }

    fn texture_result(c: &mut Cpu, body: GuestFn) {
        body(c);
        c.bus.write64(RESULT, c.g[V0][0]);
        // a3 is untouched by this leaf, including on loop and early exits.
        c.bus.write64(UNTOUCHED, c.g[A3][0]);
        leaf_passthrough(c);
    }

    fn new_texture(c: &mut Cpu) {
        texture_result(c, texture_adapter);
    }

    // Empty/negative counts, first/middle/last/duplicate hits, misses,
    // sign-extended hashes versus noncanonical high words and KSEG pointers.
    #[test]
    fn texture_set_find_boundary() {
        fakes::boundary_mapped(
            new_texture,
            32,
            &|c, seed| {
                setup(c, seed, 0x0039_8380);
                let hashes = [0x8000_0001, 0x1234_5678, 0x8000_0001, 0xffff_ffff];
                for (i, &hash) in hashes.iter().enumerate() {
                    c.bus
                        .write32(ITEMS + i as u32 * TEXTURE_SIZE + TEXTURE_HASH, hash);
                }
                let pointer = if seed >= 16 {
                    ITEMS | 0x8000_0000
                } else {
                    ITEMS
                };
                c.bus.write32(SELF + TEXTURE_ITEMS, pointer);
                c.bus.write32(
                    SELF + TEXTURE_COUNT,
                    match seed % 8 {
                        0 => 0,
                        1 => u32::MAX,
                        _ => 4,
                    },
                );
                c.g[A1][0] = match seed % 8 {
                    2 => sx(hashes[0]),
                    3 => sx(hashes[1]),
                    4 => sx(hashes[3]),
                    5 => 0x8000_0001,
                    6 => 0x1234_5678_1234_5678,
                    _ => 0x7777_7777,
                };
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn new_scroll(c: &mut Cpu) {
        outcome(c, scroll_adapter);
    }

    // Byte truncation of both counts, preexisting dirty bits, callback mutation
    // of every touched field and an unwind before either post-call byte store.
    #[test]
    fn reset_scroll_boundary() {
        fakes::boundary(new_scroll, 24, &|c, seed| {
            setup(c, seed, 0x0039_b760);
            c.g[A1][0] = [0, 1, 0xff, 0x100, u64::MAX, 0x1234_5678_8000_0081][seed as usize % 6];
            c.bus
                .write32(SELF + MENU_FLAGS, [0, 4, u32::MAX][seed as usize % 3]);
            c.bus.write32(SELF + MENU_SCROLL_CURSOR - 1, 0xa1b2_c3d4);
            c.bus.write8(SELF + MENU_FIRST_ITEM, 0xef);
            c.bus.write64(
                ANSWER,
                [0, 8, 0xff, 0x100, u64::MAX, 0x1234_5678_8000_0081][seed as usize % 6],
            );
            if seed >= 6 {
                c.bus.write32(FLAGS, MUTATE_MENU);
            }
            if seed >= 18 {
                c.bus.write32(UNWIND_AT, 0);
            }
        });
    }

    fn new_channel(c: &mut Cpu) {
        outcome(c, channel_adapter);
    }

    // Zero and full-width nonzero enables; modes 2/3 and ordinary/signed modes;
    // exact float bits (signed zero, subnormal, infinities, NaNs), live callbacks
    // and both getter/setter unwinds. The entire passthrough ABI is journaled.
    #[test]
    fn set_music_channel_enabled_boundary() {
        fakes::boundary(new_channel, 48, &|c, seed| {
            setup(c, seed, 0x0028_7558);
            c.g[A0][0] = wide(seed, AUDIO);
            c.g[A1][0] = [0, 1, 0x1234_5678_0000_0000, u64::MAX][seed as usize % 4];
            c.bus.write32(
                AUDIO + AUDIO_MUSIC_MODE,
                [0, 1, 2, 3, 4, u32::MAX][seed as usize / 4 % 6],
            );
            c.bus.write32(AUDIO + AUDIO_CHANNEL_ENABLED, 0x8123_4567);
            c.bus.write32(
                VOLUME_BITS,
                [
                    0,
                    0x8000_0000,
                    1,
                    0x3f80_0000,
                    0x7f80_0000,
                    0xff80_0000,
                    0x7fc1_2345,
                    0xff81_2345,
                ][seed as usize % 8],
            );
            if seed >= 24 {
                c.bus.write32(FLAGS, MUTATE_CHANNEL);
                c.g[A1][0] = 0x1234_5678_0000_0000;
                c.bus.write32(AUDIO + AUDIO_MUSIC_MODE, 0);
                if (32..40).contains(&seed) {
                    c.bus.write32(UNWIND_AT, (seed - 32) % 2);
                } else if seed >= 40 {
                    c.g[A1][0] = 0;
                    c.bus.write32(UNWIND_AT, 0);
                }
            }
        });
    }

    fn new_playlist(c: &mut Cpu) {
        outcome(c, playlist_adapter);
    }

    // Empty/negative/full counts; empty/all/mixed masks and bit 63; shift
    // wraparound above 64; count mutation in clear/enable callbacks; unwind at
    // every call of a four-song list, including its empty-playlist hook.
    #[test]
    fn set_playlist_mask_boundary() {
        fakes::boundary(new_playlist, 48, &|c, seed| {
            setup(c, seed, 0x002b_4070);
            c.g[A0][0] = wide(seed, AUDIO + AUDIO_PLAYER);
            c.g[A1][0] =
                [0, u64::MAX, 0x8000_0000_0000_0001, 0xa529_c310_f0f0_55aa][seed as usize / 6 % 4];
            let count = [0, u32::MAX, 1, 8, 64, 66][seed as usize % 6];
            c.bus
                .write32(AUDIO + AUDIO_PLAYER + PLAYER_SONG_COUNT, count);
            if (24..36).contains(&seed) {
                c.bus.write32(FLAGS, MUTATE_CLEAR | MUTATE_PLAYLIST);
                c.bus
                    .write32(COUNT_AFTER, if seed % 2 == 0 { 8 } else { 0 });
            } else if seed >= 36 {
                c.g[A1][0] = u64::MAX;
                c.bus.write32(AUDIO + AUDIO_PLAYER + PLAYER_SONG_COUNT, 4);
                c.bus.write32(UNWIND_AT, (seed - 36) % 6);
            }
        });
    }
}
