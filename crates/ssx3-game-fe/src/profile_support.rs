//! Backend/profile compatibility fields, with native decisions and loop state.

use crate::abi;
use crate::call::{Flow, JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::scratch::lend;

const BE_INSTANCE_GP: u32 = 0x1f04;
const BE_INITIALIZED_GP: u32 = 0x1f00;
const BE_CURRENT_STATE_GP: u32 = 0x1efc;
const BE_LIBRARY_GP: u32 = 0x1ef8;
const BE_STATE_INSTANCE_GP: u32 = 0x1ea0;
const BE_MODE_GP: u32 = 0x1f30;
const APP_GP: u32 = 0x848;
const BE_STATES: u32 = 0x0053_08a8;
const STATE_VTABLE: u32 = 4;
const STATE_PURGE_SLOT: u32 = 0x10;
const STATE_ENTER_SLOT: u32 = 0x20;
const ALLOC: u32 = 0x0031_7d70;
const DELETE: u32 = 0x0031_7e50;
const BE_ALLOCATION_NAME: u32 = 0x004a_1200;
const LIBRARY_ALLOCATION_NAME: u32 = 0x0045_a638;
const LIBRARY_CTOR: u32 = 0x0014_9860;
const LIBRARY_DTOR: u32 = 0x0014_99a8;
const PRE_RACE_INSTANCE: u32 = 0x0015_6570;
const RACE_INSTANCE: u32 = 0x0015_3088;
const POST_RACE_INSTANCE: u32 = 0x0015_6338;
const REWARDS: u32 = 0x004a_6ca8;
const PROFILE_REWARD_BYTES: u32 = 0x9b50;
const RIDER_REWARD_BYTES: u32 = 0xf88;
const UNLOCKED_RIDERS: u32 = 0xf57;
const UNLOCKED_SONGS: u32 = 0xf70;
const ENABLED_SONGS: u32 = 0xf78;
const AUDIO_SETTING: u32 = 0xf80;
const COUNT_SET_BITS: u32 = 0x0015_7390;
const PLAYER_SLOTS: u32 = 0x0053_4fe0;
const PLAYER_DEFAULTS: u32 = 0x0053_5b20;
const PLAYER_BYTES: u32 = 0x1c;
const PLAYER_COUNT: u32 = 6;
const PLAYER_TABLE_BYTES: u32 = PLAYER_BYTES * PLAYER_COUNT;
const PLAYER_FLAGS: u32 = 0x10;
const PLAYER_CHARACTER: u32 = 0x11;
const PLAYER_ALT_CHARACTER: u32 = 0x12;
const DUAL_SHOCK_MASK: u32 = 2;
const PLAYER_NAME_BYTES: u64 = 12;
const INTERFACE_ENABLED: u32 = 8;
const INTERFACE_VTABLE: u32 = 0x0c;
const PLAYER_INTERFACE_TABLE: u32 = 0x0045_ae28;
const RESET_SLOTS: u32 = 0x0014_5b20;
const RESTORE_DEFAULTS: u32 = 0x0014_5bd8;
const SAVE_SLOT_DEFAULTS: u32 = 0x0014_5a98;
const STRNCPY: u32 = 0x0041_6ce0;
const STRLEN: u32 = 0x0041_6810;
const CHARACTER_NAMES: u32 = 0x0043_fa38;
const CHARACTER_NAME_BYTES: u32 = 8;
const PROFILE_NAMES: u32 = 0x0053_0990;
const PROFILE_NAME_BYTES: u32 = 0x88;
const TRACK_INDEX: u32 = 0x0053_5c08;
const TRACK_INFOS: u32 = 0x0043_d950;
const TRACK_INFO_BYTES: u32 = 100;
const APP_LOCALE: u32 = 0x8c;
const LOCALE_VTABLE: u32 = 4;
const LOCALE_STRING_SLOT: u32 = 0x20;
const DEFAULT_PLAYER_NAME: u32 = 0x0045_a268;
const STR_HASH: u32 = 0x0031_7670;
const USTR_SPRINTF: u32 = 0x002c_26d0;
const USTR_TO_ASCII: u32 = 0x002c_2580;
const NAME_ABI_BYTES: u32 = 0xd0;

fn global(c: &Cpu, offset: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(offset)
}

// Keep whole-register handles and the legacy arguments not overwritten at a
// call site. The native body itself never uses volatile registers as locals.
fn call_live(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    assert!(arguments.len() <= 8);
    for (index, &argument) in arguments.iter().enumerate() {
        c.g[A0 + index][0] = argument;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn state_method(c: &mut Cpu, object: u32, slot: u32) -> Flow {
    let table = c.lw(object.wrapping_add(STATE_VTABLE)) as u32;
    let delta = c.lh(table.wrapping_add(slot)) as u32;
    let target = c.lw(table.wrapping_add(slot + 4)) as u32;
    call_live(c, target, &[sx(object.wrapping_add(delta)), sx(object)])?;
    Ok(())
}

fn reward_record(profile: u32, rider: u32) -> u32 {
    REWARDS
        .wrapping_add(profile.wrapping_mul(PROFILE_REWARD_BYTES))
        .wrapping_add(rider.wrapping_mul(RIDER_REWARD_BYTES))
}

fn player_slot(slot: u32) -> u32 {
    PLAYER_SLOTS.wrapping_add(slot.wrapping_mul(PLAYER_BYTES))
}

pub fn be_library_get_instance(c: &mut Cpu) -> Result<u64, Unwound> {
    if c.lw(global(c, BE_INSTANCE_GP)) == 0 {
        let instance = call_live(c, ALLOC, &[4, sx(BE_ALLOCATION_NAME), 0, 0])?;
        c.sw(global(c, BE_INSTANCE_GP), instance);
        let allocation = call_live(c, ALLOC, &[1, sx(LIBRARY_ALLOCATION_NAME), 0, 0])?;
        let library = call_live(c, LIBRARY_CTOR, &[allocation])?;
        c.sw(global(c, BE_LIBRARY_GP), library);
        let pre = call_live(c, PRE_RACE_INSTANCE, &[0])?;
        c.sw(BE_STATES, pre);
        let race = call_live(c, RACE_INSTANCE, &[1])?;
        c.sw(BE_STATES + 4, race);
        let post = call_live(c, POST_RACE_INSTANCE, &[2])?;
        c.sw(BE_STATES + 8, post);
        c.sw(global(c, BE_CURRENT_STATE_GP), 0);
        let first = c.lw(BE_STATES) as u32;
        state_method(c, first, STATE_ENTER_SLOT)?;
        let instance = c.lw(global(c, BE_INSTANCE_GP));
        c.sw(global(c, BE_INITIALIZED_GP), 1);
        c.sw(global(c, BE_STATE_INSTANCE_GP), instance);
    }
    Ok(c.lw(global(c, BE_INSTANCE_GP)))
}

pub fn be_reward_int_get_unlocked_songs(c: &mut Cpu, profile: u32, rider: u32) -> u64 {
    c.ld(reward_record(profile, rider).wrapping_add(UNLOCKED_SONGS))
}

pub fn be_reward_int_get_enabled_songs(c: &mut Cpu, profile: u32, rider: u32) -> u64 {
    c.ld(reward_record(profile, rider).wrapping_add(ENABLED_SONGS))
}

pub fn be_reward_int_set_audio_setting(c: &mut Cpu, profile: u32, rider: u32, setting: u32) {
    c.sw(
        reward_record(profile, rider).wrapping_add(AUDIO_SETTING),
        setting as u64,
    );
}

pub fn be_reward_int_count_enabled_songs(
    c: &mut Cpu,
    this: u64,
    profile: u32,
    rider: u32,
) -> Result<u64, Unwound> {
    let mask = reward_record(profile, rider).wrapping_add(ENABLED_SONGS);
    call_live(c, COUNT_SET_BITS, &[this, 64, sx(mask), 0x9b50])
}

pub fn be_reward_int_set_unlocked_songs(c: &mut Cpu, profile: u32, rider: u32, songs: u64) {
    c.sd(
        reward_record(profile, rider).wrapping_add(UNLOCKED_SONGS),
        songs,
    );
}

pub fn be_reward_int_set_enabled_songs(c: &mut Cpu, profile: u32, rider: u32, songs: u64) {
    c.sd(
        reward_record(profile, rider).wrapping_add(ENABLED_SONGS),
        songs,
    );
}

pub fn be_library_shutdown(c: &mut Cpu) -> Flow {
    let library = c.lw(global(c, BE_LIBRARY_GP));
    if library != 0 {
        call_live(c, LIBRARY_DTOR, &[library, 3])?;
    }
    for index in 0..3 {
        let state = c.lw(BE_STATES + index * 4) as u32;
        state_method(c, state, STATE_PURGE_SLOT)?;
    }
    let instance = c.lw(global(c, BE_INSTANCE_GP));
    call_live(c, DELETE, &[instance])?;
    c.sw(global(c, BE_INSTANCE_GP), 0);
    c.sw(global(c, BE_INITIALIZED_GP), 0);
    Ok(())
}

pub fn be_new_player_int_get_character_by_slot(c: &mut Cpu, slot: u32) -> i8 {
    c.lb(player_slot(slot).wrapping_add(PLAYER_CHARACTER)) as i8
}

pub fn be_get_char_display_name(profile: u32, character: u32) -> u32 {
    if character.wrapping_sub(10) < 20 {
        CHARACTER_NAMES.wrapping_add(character.wrapping_mul(CHARACTER_NAME_BYTES))
    } else {
        PROFILE_NAMES.wrapping_add(profile.wrapping_mul(PROFILE_NAME_BYTES))
    }
}

fn copy_player_table(c: &mut Cpu, destination: u32, source: u32) {
    for offset in (0..PLAYER_TABLE_BYTES - 8).step_by(32) {
        let words = [
            c.ld(source + offset),
            c.ld(source + offset + 8),
            c.ld(source + offset + 16),
            c.ld(source + offset + 24),
        ];
        for (index, word) in words.into_iter().enumerate() {
            c.sd(destination + offset + index as u32 * 8, word);
        }
    }
    let last = c.ld(source + PLAYER_TABLE_BYTES - 8);
    c.sd(destination + PLAYER_TABLE_BYTES - 8, last);
}

pub fn be_new_player_int_reset_slots(c: &mut Cpu) {
    copy_player_table(c, PLAYER_SLOTS, PLAYER_DEFAULTS);
}

pub fn be_new_player_int_ctor(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    c.sw((this as u32).wrapping_add(INTERFACE_ENABLED), 0);
    c.sw(
        (this as u32).wrapping_add(INTERFACE_VTABLE),
        PLAYER_INTERFACE_TABLE as u64,
    );
    call_live(c, RESET_SLOTS, &[this])?;
    call_live(c, RESTORE_DEFAULTS, &[this])?;
    Ok(this)
}

pub fn be_new_player_int_save_slot_defaults(c: &mut Cpu) -> Flow {
    for index in 0..PLAYER_COUNT {
        let source = PLAYER_SLOTS + index * PLAYER_BYTES;
        let destination = PLAYER_DEFAULTS + index * PLAYER_BYTES;
        let old_flags = c.lw(destination + PLAYER_FLAGS) as u32;
        let new_flags = c.lw(source + PLAYER_FLAGS) as u32;
        c.sw(
            destination + PLAYER_FLAGS,
            ((old_flags & !DUAL_SHOCK_MASK) | (new_flags & DUAL_SHOCK_MASK)) as u64,
        );
        call_live(
            c,
            STRNCPY,
            &[sx(destination), sx(source), PLAYER_NAME_BYTES],
        )?;
    }
    Ok(())
}

pub fn be_new_race_int_get_track_info(c: &mut Cpu) -> u32 {
    let index = c.lw(TRACK_INDEX) as u32;
    TRACK_INFOS.wrapping_add(index.wrapping_mul(TRACK_INFO_BYTES))
}

pub fn be_new_player_int_v01(c: &mut Cpu, this: u64) -> Flow {
    let mode = c.lw(global(c, BE_MODE_GP)) as u32;
    if c.lw(mode.wrapping_add(INTERFACE_ENABLED)) == 0 {
        call_live(c, SAVE_SLOT_DEFAULTS, &[this])?;
    } else {
        copy_player_table(c, PLAYER_DEFAULTS, PLAYER_SLOTS);
    }
    Ok(())
}

pub fn be_new_player_int_set_name_by_slot(c: &mut Cpu, slot: u32, name: u64) -> Flow {
    call_live(
        c,
        STRNCPY,
        &[sx(player_slot(slot)), name, PLAYER_NAME_BYTES],
    )?;
    Ok(())
}

pub fn be_new_player_int_get_name(
    c: &mut Cpu,
    slot: u32,
    unicode_buffer: u32,
) -> Result<u32, Unwound> {
    let name = player_slot(slot);
    // Incoming a2 is only ABI pass-through to strlen/hash/locale, never a
    // native input. The formatter below replaces it with slot + 1.
    if call_live(c, STRLEN, &[sx(name)])? == 0 {
        let app = c.lw(global(c, APP_GP)) as u32;
        let locale = c.lw(app.wrapping_add(APP_LOCALE)) as u32;
        let table = c.lw(locale.wrapping_add(LOCALE_VTABLE)) as u32;
        let delta = c.lh(table.wrapping_add(LOCALE_STRING_SLOT)) as u32;
        let adjusted = sx(locale.wrapping_add(delta));
        let hash = call_live(c, STR_HASH, &[sx(DEFAULT_PLAYER_NAME)])?;
        // The hash callback may replace the table's target, but not the
        // already-captured table pointer or this adjustment.
        let target = c.lw(table.wrapping_add(LOCALE_STRING_SLOT + 4)) as u32;
        let format = call_live(c, target, &[adjusted, hash])?;
        call_live(
            c,
            USTR_SPRINTF,
            &[sx(unicode_buffer), format, sx(slot.wrapping_add(1))],
        )?;
        call_live(c, USTR_TO_ASCII, &[sx(name), sx(unicode_buffer)])?;
    }
    Ok(name)
}

pub fn be_new_player_int_set_alt_character_by_slot(c: &mut Cpu, slot: u32, character: u8) {
    c.sb(
        player_slot(slot).wrapping_add(PLAYER_ALT_CHARACTER),
        character as u64,
    );
}

pub fn be_reward_int_count_unlocked_rider_items(
    c: &mut Cpu,
    this: u64,
    profile: u32,
    rider: u32,
) -> Result<u64, Unwound> {
    let mask = reward_record(profile, rider).wrapping_add(UNLOCKED_RIDERS);
    call_live(c, COUNT_SET_BITS, &[this, 20, sx(mask), 0x9b50])
}

fn finish(c: &mut Cpu, return_address: u64, result: Option<u64>) {
    if let Some(result) = result {
        c.g[V0][0] = result;
    }
    c.g[RA][0] = return_address;
    c.pc = return_address as u32;
}

macro_rules! adapter {
    ($name:ident |$c:ident| $body:expr) => {
        #[allow(clippy::redundant_closure_call)] // the closure scopes `?` in the body
        fn $name($c: &mut Cpu) {
            let return_address = $c.g[RA][0];
            let result: Result<Option<u64>, Unwound> = (|| $body)();
            if let Ok(result) = result {
                finish($c, return_address, result);
            }
        }
    };
    ($name:ident |$c:ident, $arguments:ident| $body:expr) => {
        #[allow(clippy::redundant_closure_call)] // the closure scopes `?` in the body
        fn $name($c: &mut Cpu) {
            let return_address = $c.g[RA][0];
            let $arguments = [$c.g[A0][0], $c.g[A1][0], $c.g[A2][0], $c.g[A3][0]];
            let result: Result<Option<u64>, Unwound> = (|| $body)();
            if let Ok(result) = result {
                finish($c, return_address, result);
            }
        }
    };
}

adapter!(get_instance_adapter | c | be_library_get_instance(c).map(Some));
adapter!(
    get_unlocked_songs_adapter | c,
    a | {
        Ok(Some(be_reward_int_get_unlocked_songs(
            c,
            a[1] as u32,
            a[2] as u32,
        )))
    }
);
fn get_enabled_songs_adapter(c: &mut Cpu) {
    let return_address = c.g[RA][0];
    let profile = abi::arg(c, 1);
    let rider = abi::arg(c, 2);
    let songs = be_reward_int_get_enabled_songs(c, profile, rider);
    finish(c, return_address, Some(songs));
}
adapter!(
    set_audio_setting_adapter | c,
    a | {
        be_reward_int_set_audio_setting(c, a[1] as u32, a[2] as u32, a[3] as u32);
        Ok(None)
    }
);
fn count_enabled_songs_adapter(c: &mut Cpu) {
    let return_address = c.g[RA][0];
    let this = abi::arg64(c, 0);
    let profile = abi::arg(c, 1);
    let rider = abi::arg(c, 2);
    if let Ok(count) = be_reward_int_count_enabled_songs(c, this, profile, rider) {
        finish(c, return_address, Some(count));
    }
}
adapter!(
    set_unlocked_songs_adapter | c,
    a | {
        be_reward_int_set_unlocked_songs(c, a[1] as u32, a[2] as u32, a[3]);
        Ok(None)
    }
);
adapter!(
    set_enabled_songs_adapter | c,
    a | {
        be_reward_int_set_enabled_songs(c, a[1] as u32, a[2] as u32, a[3]);
        Ok(None)
    }
);
adapter!(shutdown_adapter | c | be_library_shutdown(c).map(|()| None));
fn get_character_adapter(c: &mut Cpu) {
    let return_address = c.g[RA][0];
    let slot = abi::arg(c, 1);
    let character = be_new_player_int_get_character_by_slot(c, slot);
    finish(c, return_address, Some(character as i64 as u64));
}
adapter!(
    get_display_name_adapter | c,
    a | { Ok(Some(sx(be_get_char_display_name(a[1] as u32, a[2] as u32)))) }
);
adapter!(
    reset_slots_adapter | c | {
        be_new_player_int_reset_slots(c);
        Ok(None)
    }
);
adapter!(
    player_ctor_adapter | c,
    a | be_new_player_int_ctor(c, a[0]).map(Some)
);
adapter!(save_slot_defaults_adapter | c | be_new_player_int_save_slot_defaults(c).map(|()| None));
adapter!(get_track_info_adapter | c | Ok(Some(sx(be_new_race_int_get_track_info(c)))));
adapter!(
    player_v01_adapter | c,
    a | be_new_player_int_v01(c, a[0]).map(|()| None)
);
adapter!(
    set_name_adapter | c,
    a | { be_new_player_int_set_name_by_slot(c, a[1] as u32, a[2]).map(|()| None) }
);

fn get_name_adapter(c: &mut Cpu) {
    let return_address = c.g[RA][0];
    let slot = abi::arg(c, 1);
    // Exactly the old 0xd0-byte external unsigned-short buffer, without its
    // saved-register area. UStr_Sprintf produces it; UStr_ToAscii consumes it.
    let result = lend(c, NAME_ABI_BYTES, |c, buffer| {
        be_new_player_int_get_name(c, slot, buffer)
    });
    if let Ok(name) = result {
        finish(c, return_address, Some(sx(name)));
    }
}

adapter!(
    set_alt_character_adapter | c,
    a | {
        be_new_player_int_set_alt_character_by_slot(c, a[1] as u32, a[2] as u8);
        Ok(None)
    }
);
adapter!(
    count_unlocked_riders_adapter | c,
    a | { be_reward_int_count_unlocked_rider_items(c, a[0], a[1] as u32, a[2] as u32).map(Some) }
);

/// cBE_getBE called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_instance_adapter(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0014dc80;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(get_instance_adapter)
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
        let return_address = c.g[RA][0];
        let result: Result<Option<u64>, Unwound> = (|| be_library_get_instance(c).map(Some))();
        if let Ok(result) = result {
            finish(c, return_address, result);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BENewRaceInt_GetTrackInfo called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_track_info_adapter(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00144bc0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(get_track_info_adapter)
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
        let return_address = c.g[RA][0];
        let result: Result<Option<u64>, Unwound> =
            (|| Ok(Some(sx(be_new_race_int_get_track_info(c)))))();
        if let Ok(result) = result {
            finish(c, return_address, result);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BENewPlayerInt_GetCharacterBySlot called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_character_adapter(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00147488;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(get_character_adapter)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let return_address = c.g[RA][0];
        let slot = x1;
        let character = be_new_player_int_get_character_by_slot(c, slot);
        finish(c, return_address, Some(character as i64 as u64));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BERewardInt_GetEnabledSongs called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_enabled_songs_adapter(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00158750;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(get_enabled_songs_adapter)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let return_address = c.g[RA][0];
        let profile = x1;
        let rider = x2;
        let songs = be_reward_int_get_enabled_songs(c, profile, rider);
        finish(c, return_address, Some(songs));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0014_dc80, get_instance_adapter, "cBE_getBE"),
    (
        0x0015_8728,
        get_unlocked_songs_adapter,
        "BERewardInt_GetUnlockedSongs",
    ),
    (
        0x0015_8750,
        get_enabled_songs_adapter,
        "BERewardInt_GetEnabledSongs",
    ),
    (
        0x0015_87f8,
        set_audio_setting_adapter,
        "BERewardInt_SetAudioSetting",
    ),
    (
        0x0015_87b8,
        count_enabled_songs_adapter,
        "BERewardInt_CountEnabledSongs",
    ),
    (
        0x0015_8820,
        set_unlocked_songs_adapter,
        "BERewardInt_SetUnlockedSongs",
    ),
    (
        0x0015_8848,
        set_enabled_songs_adapter,
        "BERewardInt_SetEnabledSongs",
    ),
    (0x0014_dd98, shutdown_adapter, "BELibrary_Shutdown"),
    (
        0x0014_7488,
        get_character_adapter,
        "BENewPlayerInt_GetCharacterBySlot",
    ),
    (
        0x0014_eec8,
        get_display_name_adapter,
        "BE_GetCharDisplayName",
    ),
    (
        0x0014_5b20,
        reset_slots_adapter,
        "BENewPlayerInt_ResetSlots",
    ),
    (0x0014_5930, player_ctor_adapter, "BENewPlayerInt_ctor"),
    (
        0x0014_5a98,
        save_slot_defaults_adapter,
        "BENewPlayerInt_SaveSlotDefaults",
    ),
    (
        0x0014_4bc0,
        get_track_info_adapter,
        "BENewRaceInt_GetTrackInfo",
    ),
    (0x0014_59b8, player_v01_adapter, "BENewPlayerInt_v01"),
    (
        0x0014_7138,
        set_name_adapter,
        "BENewPlayerInt_SetNameBySlot",
    ),
    (0x0014_7170, get_name_adapter, "BENewPlayerInt_GetName"),
    (
        0x0014_74a8,
        set_alt_character_adapter,
        "BENewPlayerInt_SetAltCharacterBySlot",
    ),
    (
        0x0015_77a0,
        count_unlocked_riders_adapter,
        "BERewardInt_CountUnlockedRiderItems",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook};
    use crate::difftest::{self, DATA, fill};
    use ssx3_ee_rt::cpu::reg::T3;

    const GATE: u32 = DATA + 0x3f04c;
    const MAGIC: u32 = 0x6e12_0008;
    const BASE: u32 = DATA + 0x8c000;
    const RESULT: u32 = BASE;
    const FINISHED: u32 = BASE + 8;
    const ENTRY: u32 = BASE + 0x0c;
    const SEED: u32 = BASE + 0x10;
    const CALL_COUNT: u32 = BASE + 0x14;
    const UNWIND_AT: u32 = BASE + 0x18;
    const ALLOC_COUNT: u32 = BASE + 0x1c;
    const INSTANCE: u32 = BASE + 0x100;
    const LIBRARY: u32 = BASE + 0x200;
    const OBJECT: u32 = BASE + 0x300;
    const MODE: u32 = BASE + 0x400;
    const STATE_A: u32 = BASE + 0x500;
    const STATE_B: u32 = BASE + 0x600;
    const STATE_C: u32 = BASE + 0x700;
    const STATE_A2: u32 = BASE + 0x800;
    const STATE_B2: u32 = BASE + 0x900;
    const STATE_C2: u32 = BASE + 0xa00;
    const APP_A: u32 = BASE + 0xb00;
    const APP_B: u32 = BASE + 0xc00;
    const LOCALE_A: u32 = BASE + 0xd00;
    const LOCALE_B: u32 = BASE + 0xe00;
    const FORMAT: u32 = BASE + 0xf00;
    const INPUT_NAME: u32 = BASE + 0x1000;
    const TABLE_A: u32 = BASE + 0x1400;
    const TABLE_B: u32 = BASE + 0x1500;
    const TABLE_C: u32 = BASE + 0x1600;
    const TABLE_LOCALE_A: u32 = BASE + 0x1700;
    const TABLE_LOCALE_B: u32 = BASE + 0x1800;
    const JOURNAL: u32 = BASE + 0x2000;
    const RECORD_BYTES: u32 = 0xa0;
    const RETURN_PC: u32 = 0x0010_0000;
    const PRE_ENTER: u32 = 0x0015_6750;
    const PRE_DESTROY: u32 = 0x0015_c830;
    const RACE_DESTROY: u32 = 0x0015_c870;
    const POST_DESTROY: u32 = 0x0015_c8b0;
    const LOCALE_GET_STRING: u32 = 0x0019_5eb8;
    const BASE_LOCALE_GET_STRING: u32 = 0x001d_cc58;

    fn wide(value: u32, seed: u32) -> u64 {
        ([0, 0x1234_5678, 0x8000_0000, u32::MAX][seed as usize % 4] as u64) << 32 | value as u64
    }

    fn record(c: &mut Cpu, target: u32, arguments: &[usize]) -> u32 {
        let index = c.bus.read32(CALL_COUNT);
        assert!(index < 32);
        c.bus.write32(CALL_COUNT, index + 1);
        let at = JOURNAL + index * RECORD_BYTES;
        c.bus.write32(at, target);
        for &argument in arguments {
            c.bus
                .write64(at + 8 + argument as u32 * 8, c.g[A0 + argument][0]);
        }
        at
    }

    fn snapshot_words(c: &mut Cpu, at: u32, addresses: &[u32]) {
        assert!(addresses.len() <= 20);
        for (index, &address) in addresses.iter().enumerate() {
            let value = c.bus.read32(address);
            c.bus.write32(at + 0x40 + index as u32 * 4, value);
        }
    }

    macro_rules! snapshot {
        ($c:ident, $at:ident, $addresses:expr $(,)?) => {{
            let addresses = $addresses;
            snapshot_words($c, $at, addresses);
        }};
    }

    fn finish_fake(c: &mut Cpu, target: u32, result: u64) {
        let index = c.bus.read32(CALL_COUNT) - 1;
        // Keep the entire ordinary journal. These concrete signatures consume
        // no t0-t3/f14-f15; the sole format fixture has one integer at a2.
        fakes::fake_call(c, target);
        c.g[V0][0] = result;
        for register in A0..=T3 {
            if register == A2
                && c.bus.read32(ENTRY) == 0x0014_7170
                && c.bus.read32(SEED) & 1 != 0
                && matches!(
                    target,
                    STRLEN | STR_HASH | LOCALE_GET_STRING | BASE_LOCALE_GET_STRING
                )
            {
                continue;
            }
            c.g[register][0] = 0xa123_b456_0000_0000 | (target as u64 + register as u64);
        }
        for register in 12..16 {
            c.f[register] = 0x3f00_0000 ^ target ^ register as u32;
        }
        if index == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | index << 4;
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $generated:ident
            $target:ident [$($argument:literal),*] |$c:ident, $at:ident| $body:expr;)*) => {
            $(
                #[allow(clippy::redundant_closure_call)] // the closure scopes `?` in the body
        fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    let $at = record($c, $target, &[$($argument),*]);
                    let result: u64 = $body;
                    finish_fake($c, $target, result);
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(
                    ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                    $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_alloc s10 OVERRIDE_00317D70 f_00317d70__generated
        ALLOC [0, 1, 2, 3] |c, at| {
            snapshot!(c, at, &[global(c, BE_INSTANCE_GP), global(c, BE_LIBRARY_GP)]);
            let index = c.bus.read32(ALLOC_COUNT);
            c.bus.write32(ALLOC_COUNT, index + 1);
            wide(if index == 0 { INSTANCE } else { LIBRARY }, c.bus.read32(SEED))
        };
        fake_library_ctor s01 OVERRIDE_00149860 f_00149860__generated
        LIBRARY_CTOR [0] |c, at| {
            snapshot!(c, at, &[global(c, BE_INSTANCE_GP), global(c, BE_LIBRARY_GP)]);
            wide(LIBRARY + 0x40, c.bus.read32(SEED).wrapping_add(1))
        };
        fake_pre_instance s01 OVERRIDE_00156570 f_00156570__generated
        PRE_RACE_INSTANCE [0] |c, at| {
            snapshot!(c, at, &[global(c, BE_LIBRARY_GP)]);
            wide(STATE_A, c.bus.read32(SEED))
        };
        fake_race_instance s01 OVERRIDE_00153088 f_00153088__generated
        RACE_INSTANCE [0] |c, at| {
            snapshot!(c, at, &[BE_STATES]);
            if c.bus.read32(SEED) & 1 != 0 {
                c.bus.write32(BE_STATES, STATE_A2);
            }
            wide(STATE_B, c.bus.read32(SEED))
        };
        fake_post_instance s01 OVERRIDE_00156338 f_00156338__generated
        POST_RACE_INSTANCE [0] |c, at| {
            snapshot!(c, at, &[BE_STATES, BE_STATES + 4]);
            wide(STATE_C, c.bus.read32(SEED))
        };
        fake_pre_enter s01 OVERRIDE_00156750 f_00156750__generated
        PRE_ENTER [0] |c, at| {
            snapshot!(c, at, &[
                BE_STATES, BE_STATES + 4, BE_STATES + 8,
                global(c, BE_CURRENT_STATE_GP), global(c, BE_INITIALIZED_GP),
                global(c, BE_STATE_INSTANCE_GP),
            ]);
            c.bus.write32(global(c, BE_INSTANCE_GP), INSTANCE + 0x80);
            wide(0, c.bus.read32(SEED))
        };
        fake_count_bits s01 OVERRIDE_00157390 f_00157390__generated
        COUNT_SET_BITS [0, 1, 2] |c, at| {
            let count = c.g[A1][0] as u32;
            let mask = c.g[A2][0] as u32;
            assert!(count == 20 || count == 64);
            let mut answer = 0;
            for bit in 0..count {
                answer += ((c.bus.read8(mask + bit / 8) >> (bit % 8)) & 1) as u32;
            }
            snapshot!(c, at, &[mask & !3, (mask + (count - 1) / 8) & !3]);
            wide(answer, c.bus.read32(SEED))
        };
        fake_library_dtor s01 OVERRIDE_001499A8 f_001499a8__generated
        LIBRARY_DTOR [0, 1] |c, at| {
            snapshot!(c, at, &[global(c, BE_INSTANCE_GP), BE_STATES]);
            c.bus.write32(BE_STATES, STATE_A2);
            wide(0, c.bus.read32(SEED))
        };
        fake_pre_destroy s01 OVERRIDE_0015C830 f_0015c830__generated
        PRE_DESTROY [0] |c, at| {
            snapshot!(c, at, &[BE_STATES + 4, global(c, BE_INITIALIZED_GP)]);
            c.bus.write32(BE_STATES + 4, STATE_B2);
            wide(0, c.bus.read32(SEED))
        };
        fake_race_destroy s01 OVERRIDE_0015C870 f_0015c870__generated
        RACE_DESTROY [0] |c, at| {
            snapshot!(c, at, &[BE_STATES + 8, global(c, BE_INITIALIZED_GP)]);
            c.bus.write32(BE_STATES + 8, STATE_C2);
            wide(0, c.bus.read32(SEED))
        };
        fake_post_destroy s01 OVERRIDE_0015C8B0 f_0015c8b0__generated
        POST_DESTROY [0] |c, at| {
            snapshot!(c, at, &[global(c, BE_INSTANCE_GP), global(c, BE_INITIALIZED_GP)]);
            c.bus.write32(global(c, BE_INSTANCE_GP), INSTANCE + 0x80);
            wide(0, c.bus.read32(SEED))
        };
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated
        DELETE [0] |c, at| {
            snapshot!(c, at, &[global(c, BE_INSTANCE_GP), global(c, BE_INITIALIZED_GP)]);
            wide(0, c.bus.read32(SEED))
        };
        fake_reset_slots s01 OVERRIDE_00145B20 f_00145b20__generated
        RESET_SLOTS [] |c, at| {
            let object = c.g[A0][0] as u32;
            snapshot!(c, at, &[object + INTERFACE_ENABLED, object + INTERFACE_VTABLE]);
            c.bus.write32(object + INTERFACE_ENABLED, 0x6543);
            c.bus.write32(object + INTERFACE_VTABLE, 0x1234_5678);
            wide(0, c.bus.read32(SEED))
        };
        fake_restore_defaults s01 OVERRIDE_00145BD8 f_00145bd8__generated
        RESTORE_DEFAULTS [0] |c, at| {
            let object = c.g[A0][0] as u32;
            snapshot!(c, at, &[object + INTERFACE_ENABLED, object + INTERFACE_VTABLE]);
            c.bus.write32(object + INTERFACE_ENABLED, 0x9876);
            wide(0, c.bus.read32(SEED))
        };
        fake_save_defaults s01 OVERRIDE_00145A98 f_00145a98__generated
        SAVE_SLOT_DEFAULTS [] |c, at| {
            snapshot!(c, at, &[PLAYER_SLOTS, PLAYER_DEFAULTS, MODE + INTERFACE_ENABLED]);
            c.bus.write32(PLAYER_DEFAULTS, 0x1978_1234);
            wide(0, c.bus.read32(SEED))
        };
        fake_strncpy s15 OVERRIDE_00416CE0 f_00416ce0__generated
        STRNCPY [0, 1, 2] |c, at| {
            let destination = c.g[A0][0] as u32;
            let source = c.g[A1][0] as u32;
            let count = c.g[A2][0] as u32;
            assert_eq!(count, PLAYER_NAME_BYTES as u32);
            snapshot!(c, at, &[
                destination + PLAYER_FLAGS, source + PLAYER_FLAGS,
                destination, source,
            ]);
            let mut ended = false;
            for offset in 0..count {
                let byte = if ended { 0 } else { c.bus.read8(source + offset) };
                ended |= byte == 0;
                c.bus.write8(destination + offset, byte);
            }
            if c.bus.read32(ENTRY) == SAVE_SLOT_DEFAULTS {
                let index = (destination - PLAYER_DEFAULTS) / PLAYER_BYTES;
                if index + 1 < PLAYER_COUNT {
                    let next = PLAYER_SLOTS + (index + 1) * PLAYER_BYTES + PLAYER_FLAGS;
                    let value = c.bus.read32(next);
                    c.bus.write32(next, value ^ 2);
                    let next = PLAYER_DEFAULTS + (index + 1) * PLAYER_BYTES + PLAYER_FLAGS;
                    let value = c.bus.read32(next);
                    c.bus.write32(next, value ^ 0x8000_1000);
                }
            }
            wide(destination, c.bus.read32(SEED))
        };
        fake_strlen s15 OVERRIDE_00416810 f_00416810__generated
        STRLEN [0] |c, at| {
            let name = c.g[A0][0] as u32;
            let length = (0..PLAYER_NAME_BYTES as u32)
                .find(|&offset| c.bus.read8(name + offset) == 0)
                .unwrap_or(PLAYER_NAME_BYTES as u32);
            snapshot!(c, at, &[name, global(c, APP_GP)]);
            c.bus.write32(global(c, APP_GP), APP_B);
            if length != 0 && c.bus.read32(SEED) % 3 == 2 {
                1u64 << 32
            } else {
                length as u64
            }
        };
        fake_hash s10 OVERRIDE_00317670 f_00317670__generated
        STR_HASH [0] |c, at| {
            snapshot!(c, at, &[
                LOCALE_B + LOCALE_VTABLE,
                TABLE_LOCALE_B + LOCALE_STRING_SLOT,
                TABLE_LOCALE_B + LOCALE_STRING_SLOT + 4,
            ]);
            if c.bus.read32(SEED) & 1 != 0 {
                c.bus.write32(
                    TABLE_LOCALE_B + LOCALE_STRING_SLOT + 4,
                    BASE_LOCALE_GET_STRING,
                );
            }
            c.bus.write16(TABLE_LOCALE_B + LOCALE_STRING_SLOT, (-32i16) as u16);
            c.bus.write32(LOCALE_B + LOCALE_VTABLE, TABLE_LOCALE_A);
            wide(0x8765_4321, c.bus.read32(SEED))
        };
        fake_locale_string s02 OVERRIDE_00195EB8 f_00195eb8__generated
        LOCALE_GET_STRING [0, 1] |c, at| {
            snapshot!(c, at, &[LOCALE_B + LOCALE_VTABLE]);
            wide(FORMAT, c.bus.read32(SEED).wrapping_add(1))
        };
        fake_base_locale_string s04 OVERRIDE_001DCC58 f_001dcc58__generated
        BASE_LOCALE_GET_STRING [0, 1] |c, at| {
            snapshot!(c, at, &[LOCALE_B + LOCALE_VTABLE]);
            wide(FORMAT, c.bus.read32(SEED).wrapping_add(1))
        };
        fake_unicode_format s08 OVERRIDE_002C26D0 f_002c26d0__generated
        USTR_SPRINTF [1, 2] |c, at| {
            let destination = c.g[A0][0] as u32;
            let number = c.g[A2][0] as u32;
            c.bus.write32(at + 0x40, number);
            // Write the whole external ABI buffer, including its last halfword.
            for index in 0..NAME_ABI_BYTES / 2 {
                c.bus.write16(destination + index * 2, (0x40 + number + index) as u16);
            }
            c.bus.write16(destination + NAME_ABI_BYTES - 2, 0);
            wide(7, c.bus.read32(SEED))
        };
        fake_unicode_to_ascii s08 OVERRIDE_002C2580 f_002c2580__generated
        USTR_TO_ASCII [0] |c, at| {
            let destination = c.g[A0][0] as u32;
            let source = c.g[A1][0] as u32;
            snapshot!(c, at, &[
                source, source + NAME_ABI_BYTES - 8,
                source + NAME_ABI_BYTES - 4,
            ]);
            for offset in 0..PLAYER_NAME_BYTES as u32 {
                let value = c.bus.read16(source + offset * 2) as u8;
                c.bus.write8(destination + offset, value);
            }
            wide(destination, c.bus.read32(SEED))
        };
    }

    fn set_slot(c: &mut Cpu, table: u32, slot: u32, delta: i16, target: u32) {
        c.bus.write16(table + slot, delta as u16);
        c.bus.write16(table + slot + 2, 0);
        c.bus.write32(table + slot + 4, target);
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        difftest::elf_image(c);
        let mut random = fakes::machine(c, seed, entry as u64, 0);
        fill(c, &mut random, BASE, 0x1000);
        for offset in (0x2000..0x4000).step_by(4) {
            c.bus.write32(BASE + offset, 0);
        }
        fill(c, &mut random, PLAYER_SLOTS, PLAYER_TABLE_BYTES / 4);
        fill(c, &mut random, PLAYER_DEFAULTS, PLAYER_TABLE_BYTES / 4);
        c.bus.write64(RESULT, 0xface_feed_dead_beef);
        c.bus.write32(FINISHED, 0);
        c.bus.write32(ENTRY, entry);
        c.bus.write32(SEED, seed);
        c.bus.write32(CALL_COUNT, 0);
        c.bus.write32(ALLOC_COUNT, 0);
        c.bus.write32(
            UNWIND_AT,
            if seed % 3 == 0 {
                seed / 3 % 9
            } else {
                u32::MAX
            },
        );
        c.g[RA][0] = wide(RETURN_PC, seed);
        c.g[A0][0] = wide(OBJECT, seed);
        c.g[A1][0] = wide(seed % PLAYER_COUNT, seed.wrapping_add(1));
        c.g[A2][0] = wide(0x32, seed.wrapping_add(2));
        c.g[A3][0] = wide(0x23, seed.wrapping_add(3));
        c.pc = entry;
        c.bus.write32(global(c, BE_INSTANCE_GP), INSTANCE);
        c.bus.write32(global(c, BE_LIBRARY_GP), LIBRARY);
        c.bus.write32(global(c, BE_INITIALIZED_GP), 0x8765);
        c.bus.write32(global(c, BE_CURRENT_STATE_GP), 2);
        c.bus
            .write32(global(c, BE_STATE_INSTANCE_GP), INSTANCE + 0x40);
        c.bus.write32(global(c, BE_MODE_GP), MODE);
        c.bus.write32(MODE + INTERFACE_ENABLED, 1);
        c.bus.write32(global(c, APP_GP), APP_A);
        c.bus.write32(APP_A + APP_LOCALE, LOCALE_A);
        c.bus.write32(APP_B + APP_LOCALE, LOCALE_B);
        c.bus.write32(LOCALE_A + LOCALE_VTABLE, TABLE_LOCALE_A);
        c.bus.write32(LOCALE_B + LOCALE_VTABLE, TABLE_LOCALE_B);
        for (table, purge, enter) in [
            (TABLE_A, PRE_DESTROY, PRE_ENTER),
            (TABLE_B, RACE_DESTROY, 0x0015_3258),
            (TABLE_C, POST_DESTROY, 0x0015_6510),
        ] {
            let delta = if seed & 1 == 0 { 24 } else { -16 };
            set_slot(c, table, STATE_PURGE_SLOT, delta, purge);
            set_slot(c, table, STATE_ENTER_SLOT, delta, enter);
        }
        for (object, table) in [
            (STATE_A, TABLE_A),
            (STATE_A2, TABLE_A),
            (STATE_B, TABLE_B),
            (STATE_B2, TABLE_B),
            (STATE_C, TABLE_C),
            (STATE_C2, TABLE_C),
        ] {
            c.bus.write32(object + STATE_VTABLE, table);
        }
        c.bus.write32(BE_STATES, STATE_A);
        c.bus.write32(BE_STATES + 4, STATE_B);
        c.bus.write32(BE_STATES + 8, STATE_C);
        set_slot(c, TABLE_LOCALE_A, LOCALE_STRING_SLOT, -8, LOCALE_GET_STRING);
        set_slot(c, TABLE_LOCALE_B, LOCALE_STRING_SLOT, 16, LOCALE_GET_STRING);
        for offset in 0..32 {
            c.bus.write8(
                INPUT_NAME + offset,
                if offset == 7 { 0 } else { b'A' + offset as u8 },
            );
        }
        c.bus.write16(FORMAT, b'%' as u16);
        c.bus.write16(FORMAT + 2, b'd' as u16);
        c.bus.write16(FORMAT + 4, 0);
        arm(c);
    }

    fn keep(_c: &mut Cpu, _call: &[u64; 7]) -> Map {
        Map::Keep
    }

    fn observe(c: &mut Cpu, returns_value: bool) {
        if c.pc == RETURN_PC {
            if returns_value {
                c.bus.write64(RESULT, c.g[V0][0]);
            }
            c.bus.write32(FINISHED, 1);
        }
    }

    macro_rules! pair {
        ($new:ident, $adapter:ident, $returns_value:literal) => {
            fn $new(c: &mut Cpu) {
                $adapter(c);
                observe(c, $returns_value);
            }
        };
    }

    pair!(new_instance, get_instance_adapter, true);
    pair!(new_unlocked, get_unlocked_songs_adapter, true);
    pair!(new_enabled, get_enabled_songs_adapter, true);
    pair!(new_audio, set_audio_setting_adapter, false);
    pair!(new_count_enabled, count_enabled_songs_adapter, true);
    pair!(new_set_unlocked, set_unlocked_songs_adapter, false);
    pair!(new_set_enabled, set_enabled_songs_adapter, false);
    pair!(new_shutdown, shutdown_adapter, false);
    pair!(new_character, get_character_adapter, true);
    pair!(new_display, get_display_name_adapter, true);
    pair!(new_reset, reset_slots_adapter, false);
    pair!(new_ctor, player_ctor_adapter, true);
    pair!(new_defaults, save_slot_defaults_adapter, false);
    pair!(new_track, get_track_info_adapter, true);
    pair!(new_submit, player_v01_adapter, false);
    pair!(new_set_name, set_name_adapter, false);
    pair!(new_name, get_name_adapter, true);
    pair!(new_alt, set_alt_character_adapter, false);
    pair!(new_count_riders, count_unlocked_riders_adapter, true);

    fn reward_fixture(c: &mut Cpu, seed: u32) {
        let profile = [0, 1, 2, u32::MAX][seed as usize % 4];
        let rider = [0, 1, 5, 9, u32::MAX][seed as usize % 5];
        c.g[A1][0] = wide(profile, seed);
        c.g[A2][0] = wide(rider, seed.wrapping_add(1));
        let bits = [
            0,
            u64::MAX,
            1u64 << 63,
            1u64 << 32,
            0x0123_4567_89ab_cdef,
            0xaaaa_5555_ffff_0000,
        ][seed as usize % 6];
        c.g[A3][0] = bits;
        let record = reward_record(profile, rider);
        for (index, offset) in [
            UNLOCKED_RIDERS & !7,
            UNLOCKED_SONGS,
            ENABLED_SONGS,
            AUDIO_SETTING,
        ]
        .into_iter()
        .enumerate()
        {
            c.bus.write64(
                record.wrapping_add(offset),
                wide(0x7654_3210 ^ seed, index as u32),
            );
        }
        c.bus.write64(record.wrapping_add(UNLOCKED_SONGS), bits);
        c.bus.write64(record.wrapping_add(ENABLED_SONGS), !bits);
        for offset in 0..3 {
            c.bus.write8(
                record.wrapping_add(UNLOCKED_RIDERS + offset),
                (bits >> (offset * 8)) as u8,
            );
        }
        c.bus
            .write32(UNWIND_AT, if seed % 4 == 0 { 0 } else { u32::MAX });
    }

    #[test]
    fn be_library_get_instance_boundary() {
        // Cached and first initialization; mutation of the first phase and
        // singleton during callbacks; every initialization call can unwind.
        fakes::boundary(new_instance, 54, &|c, seed| {
            setup(c, seed, 0x0014_dc80);
            c.bus.write32(
                global(c, BE_INSTANCE_GP),
                if seed % 5 == 4 { INSTANCE } else { 0 },
            );
        });
    }

    #[test]
    fn be_reward_int_get_unlocked_songs_boundary() {
        fakes::boundary_mapped(
            new_unlocked,
            24,
            &|c, seed| {
                setup(c, seed, 0x0015_8728);
                reward_fixture(c, seed);
            },
            keep,
            &[],
        );
    }

    #[test]
    fn be_reward_int_get_enabled_songs_boundary() {
        fakes::boundary_mapped(
            new_enabled,
            24,
            &|c, seed| {
                setup(c, seed, 0x0015_8750);
                reward_fixture(c, seed);
            },
            keep,
            &[],
        );
    }

    #[test]
    fn be_reward_int_set_audio_setting_boundary() {
        // A word store preserves neighboring bytes and drops only upper bits.
        fakes::boundary_mapped(
            new_audio,
            24,
            &|c, seed| {
                setup(c, seed, 0x0015_87f8);
                reward_fixture(c, seed);
            },
            keep,
            &[],
        );
    }

    #[test]
    fn be_reward_int_count_enabled_songs_boundary() {
        // Zero/sign/high-word masks and whole-register answers; call unwind.
        fakes::boundary(new_count_enabled, 24, &|c, seed| {
            setup(c, seed, 0x0015_87b8);
            reward_fixture(c, seed);
        });
    }

    #[test]
    fn be_reward_int_set_unlocked_songs_boundary() {
        fakes::boundary_mapped(
            new_set_unlocked,
            24,
            &|c, seed| {
                setup(c, seed, 0x0015_8820);
                reward_fixture(c, seed);
            },
            keep,
            &[],
        );
    }

    #[test]
    fn be_reward_int_set_enabled_songs_boundary() {
        fakes::boundary_mapped(
            new_set_enabled,
            24,
            &|c, seed| {
                setup(c, seed, 0x0015_8848);
                reward_fixture(c, seed);
            },
            keep,
            &[],
        );
    }

    #[test]
    fn be_library_shutdown_boundary() {
        // Null/non-null library; signed this deltas; each destructor replaces
        // the next phase; final singleton reload; each call may unwind.
        fakes::boundary(new_shutdown, 48, &|c, seed| {
            setup(c, seed, 0x0014_dd98);
            c.bus.write32(
                global(c, BE_LIBRARY_GP),
                if seed & 1 == 0 { 0 } else { LIBRARY },
            );
        });
    }

    #[test]
    fn be_new_player_int_get_character_by_slot_boundary() {
        // All slots and byte sign-extension, including 0x80 and 0xff.
        fakes::boundary_mapped(
            new_character,
            24,
            &|c, seed| {
                setup(c, seed, 0x0014_7488);
                let byte = [0, 1, 0x7f, 0x80, 0xff][seed as usize % 5];
                c.bus
                    .write8(player_slot(seed % PLAYER_COUNT) + PLAYER_CHARACTER, byte);
            },
            keep,
            &[],
        );
    }

    #[test]
    fn be_get_char_display_name_boundary() {
        // Both interval edges, signed/wrapped IDs and noncanonical high words.
        fakes::boundary_mapped(
            new_display,
            32,
            &|c, seed| {
                setup(c, seed, 0x0014_eec8);
                let character = [0, 9, 10, 11, 29, 30, u32::MAX, 0x8000_0000][seed as usize % 8];
                c.g[A2][0] = wide(character, seed);
            },
            keep,
            &[],
        );
    }

    #[test]
    fn be_new_player_int_reset_slots_boundary() {
        // All 0xa8 bytes and unchanged adjacent canaries. The unaligned branch
        // is unreachable: both compiled-in table addresses are 8-byte aligned.
        fakes::boundary_mapped(
            new_reset,
            12,
            &|c, seed| {
                setup(c, seed, RESET_SLOTS);
                c.bus.write32(PLAYER_SLOTS - 4, 0xaabb_ccdd);
                c.bus
                    .write32(PLAYER_SLOTS + PLAYER_TABLE_BYTES, 0x8877_6655);
            },
            keep,
            &[],
        );
    }

    #[test]
    fn be_new_player_int_ctor_boundary() {
        // Wide this/result, stores before reset, callback changes preserved
        // before RestoreDefaults, and unwind at either call.
        fakes::boundary(new_ctor, 18, &|c, seed| {
            setup(c, seed, 0x0014_5930);
            if seed & 1 != 0 {
                c.g[A0][0] = wide(PLAYER_SLOTS, seed);
            }
            c.bus.write32(
                UNWIND_AT,
                match seed % 3 {
                    0 => 0,
                    1 => 1,
                    _ => u32::MAX,
                },
            );
        });
    }

    #[test]
    fn be_new_player_int_save_slot_defaults_boundary() {
        // Six names, both DualShock bit values, preservation of every other
        // flag, next-record mutations by strncpy, and unwind at each slot.
        fakes::boundary(new_defaults, 36, &|c, seed| {
            setup(c, seed, SAVE_SLOT_DEFAULTS);
            c.bus.write32(
                UNWIND_AT,
                if seed & 1 == 0 {
                    seed / 2 % PLAYER_COUNT
                } else {
                    u32::MAX
                },
            );
            for index in 0..PLAYER_COUNT {
                c.bus
                    .write8(PLAYER_SLOTS + index * PLAYER_BYTES + (seed % 12), 0);
            }
        });
    }

    #[test]
    fn be_new_race_int_get_track_info_boundary() {
        fakes::boundary_mapped(
            new_track,
            16,
            &|c, seed| {
                setup(c, seed, 0x0014_4bc0);
                c.bus.write32(
                    TRACK_INDEX,
                    [0, 1, 53, u32::MAX, 0x8000_0000][seed as usize % 5],
                );
            },
            keep,
            &[],
        );
    }

    #[test]
    fn be_new_player_int_v01_boundary() {
        // Full-table submit versus name/flag submit, negative enabled values,
        // all 0xa8 bytes and propagation of the delegated call's unwind.
        fakes::boundary(new_submit, 24, &|c, seed| {
            setup(c, seed, 0x0014_59b8);
            c.bus.write32(
                MODE + INTERFACE_ENABLED,
                [0, 1, u32::MAX][seed as usize % 3],
            );
            c.bus
                .write32(UNWIND_AT, if seed % 6 == 0 { 0 } else { u32::MAX });
        });
    }

    #[test]
    fn be_new_player_int_set_name_by_slot_boundary() {
        // External, self-aliasing and partially overlapping sources, embedded
        // NUL and full-width source pointer forwarding; call unwind.
        fakes::boundary(new_set_name, 24, &|c, seed| {
            setup(c, seed, 0x0014_7138);
            let destination = player_slot(seed % PLAYER_COUNT);
            let source = match seed % 4 {
                0 => INPUT_NAME,
                1 => destination,
                2 => destination + 1,
                _ => destination - 1,
            };
            c.g[A2][0] = wide(source, seed);
            c.bus
                .write32(UNWIND_AT, if seed % 5 == 0 { 0 } else { u32::MAX });
        });
    }

    #[test]
    fn be_new_player_int_get_name_boundary() {
        // Existing/empty names, a nonzero strlen with zero low word, locale
        // replacement by strlen, hash mutation of the cached vtable/delta,
        // complete 0xd0-byte ABI production/consumption, preserved/clobbered
        // incoming a2, and all unwind sites.
        fakes::boundary(new_name, 54, &|c, seed| {
            setup(c, seed, 0x0014_7170);
            let name = player_slot(seed % PLAYER_COUNT);
            c.bus.write8(name, if seed % 3 == 0 { 0 } else { b'Q' });
            c.bus.write8(name + 1, 0);
            c.bus.write32(
                UNWIND_AT,
                if seed % 3 == 0 && seed % 6 == 0 {
                    seed / 6 % 5
                } else {
                    u32::MAX
                },
            );
        });
    }

    #[test]
    fn be_new_player_int_set_alt_character_by_slot_boundary() {
        // Only the low byte is written; neighboring character/flags survive.
        fakes::boundary_mapped(
            new_alt,
            24,
            &|c, seed| {
                setup(c, seed, 0x0014_74a8);
                c.g[A2][0] =
                    [0, 0x7f, 0x80, 0xff, u64::MAX, 0x1234_5678_89ab_cdef][seed as usize % 6];
            },
            keep,
            &[],
        );
    }

    #[test]
    fn be_reward_int_count_unlocked_rider_items_boundary() {
        // Twenty-bit range, including the final partial byte; wide answers.
        fakes::boundary(new_count_riders, 24, &|c, seed| {
            setup(c, seed, 0x0015_77a0);
            reward_fixture(c, seed);
        });
    }
}
