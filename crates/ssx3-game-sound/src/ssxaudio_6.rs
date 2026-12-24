//! `src/sound/ssxAudio.cpp`: the volume-mix table loader, preset (`SetDebugMode`), play-list
//! name reader, the audio-system destructor and the music event helper, as typed native Rust
//! (cluster n20, list `list-n20-sound-ssxaudio-6`).
//!
//! The audio system (`cSSXAudio`) stays in guest RAM at its original layout; fields are accessed
//! through named offsets below. The mix and play-list loaders read their `.inf` files with an
//! owned [`IniParser`] value (no guest parser object) and compare keys in Rust. Calls into
//! functions that are still register-level (`BXFILE_exists`, the subsystem destructors,
//! `SetChannelVolume`/`SetSfxSubChannelsEnabled`) stay `gcall`s by address, so the call logs
//! match the old bodies'.
//!
//! Floats: the mix `TIME` conversion uses [`FpuF32`] (`cvt.s.w` then `mul.s` in the old order).
//! The preset constants are loaded from `.lit4` through `gp` exactly where the old body loads
//! them (each preset uses its own slot, with distinct values). `f12` is written at each call at
//! the same points as the old body's `mov.s`/`mtc1`/`lwc1`, including leaving it untouched
//! before the trailing `SetSfxSubChannelsEnabled` call.
//!
//! Not reproduced on purpose: cycle charges, stack frames and callee-saved register saves,
//! event delivery at the loop back edges, FPR residue (`f20`/`f21`, `f0`/`f1`), stale argument
//! registers and `v0` leftovers. The `flags == 0` virtual-base fix-up of the destructor uses a
//! `0x100`-byte stack frame at the same offsets as the old body so the stack copied vtables have
//! the same addresses. Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{gcall, Unwound};
use crate::ps2f::FpuF32;
use crate::soundsys_7::IniParser;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BXFILE_EXISTS: u32 = 0x0031_7f38;

const SSX_AUDIO_SYSTEM_SET_CHANNEL_VOLUME: u32 = 0x0028_7700;
const SSX_AUDIO_SYSTEM_SET_SFX_SUB_CHANNELS_ENABLED: u32 = 0x0028_75d0;

const SSX_AUDIO_UNLOAD_LOADING_SCREEN_BANK: u32 = 0x0028_f730;
const SNDSYS_REMOVE_USERDATA_CLIENT: u32 = 0x003b_5a60;
const SPEECH_SYS_SHUTDOWN: u32 = 0x002b_0da0;
const FILESYS_DELBIGSYNC: u32 = 0x003d_edc0;
const MEM_MAN_FREE: u32 = 0x0031_7e98;
const CONTROLLER_DTOR: u32 = 0x002a_b478;
const STREAM_SYS_DTOR: u32 = 0x002a_a648;
const SND_BANK_MAN_DTOR: u32 = 0x0028_bb10;
const BANK_MONITOR_DTOR: u32 = 0x002a_dee8;
const BUILTIN_DELETE: u32 = 0x0031_7e50;

/// `SSXAudioSystem_HandleUserChunk` / callback address passed to `SNDSYS_removeuserdataclient`
/// (`0x290000 - 0x69b0`).
const USERDATA_CALLBACK: u32 = 0x0028_9650;

// --- Guest data. -------------------------------------------------------------------------------

/// The audio-system object field offsets (`include/sound/ssxaudio.h`).
const AUD_OBJECT_VPTR: u32 = 0x0c;
const AUD_MUSIC_OBJ: u32 = 0x5558;
const AUD_SPEECH_SUB: u32 = 0x5560;
const AUD_SPEECH_VPTR: u32 = 0x571c;
const AUD_VBASE_PTR: u32 = 0x118;
/// The language big-file handle and the play-history array.
const AUD_LANGUAGE_BIG_FILE: u32 = 0x5728;
const AUD_PLAY_HISTORY_ARRAY: u32 = 0x5980;

/// `cSSXAudio::mPlayListName[20][20]` and `mNumPlayLists`.
const AUD_PLAYLIST_NAMES: u32 = 0x60a4;
const AUD_PLAYLIST_STRIDE: u32 = 0x14;
const AUD_MAX_PLAYLISTS: i64 = 20;
const AUD_NUM_PLAYLISTS: u32 = 0x6234;

/// `cSSXAudio::mPreset`, `mNumAudioMixes` and `mAudioMixes[25]`.
const AUD_PRESET: u32 = 0x6470;
const AUD_NUM_MIXES: u32 = 0x6478;
const AUD_MIXES: u32 = 0x647c;
const AUD_MIX_STRIDE: u32 = 0x28;
const AUD_NUM_MAX_MIXES: i64 = 25;
const AUD_MIX_FIELDS: [u32; 9] = [0x00, 0x04, 0x08, 0x0c, 0x10, 0x14, 0x18, 0x1c, 0x20];
const AUD_MIX_TIME: u32 = 0x24;

/// The sound-system vtable addresses stored by the destructor.
const VTABLE_OBJECT: u32 = 0x0048_36b8;
const VTABLE_MUSIC: u32 = 0x0048_3688;
const VTABLE_SPEECH: u32 = 0x0048_36d8;
const VTABLE_SOUND_SYS: u32 = 0x0048_3708;
const VTABLE_BANK_MONITOR: u32 = 0x0048_3648;
const VTABLE_BANK_MANAGER: u32 = 0x0048_3728;

/// The virtual-base offsets used to rebase the stack-copy vtable deltas.
const VBASE_SOUND_SYS: u32 = 0x6c90;
const VBASE_BANK_MANAGER: u32 = 0x6c98;

/// `gp`-relative globals: the mix file name, the play-list file name and the `.lit4` count.
const GP_AUDIO_MIX_FILENAME: i32 = 0x470;
const GP_PLAYLIST_FILENAME: i32 = 0x46c;
/// `.lit4` `0.001f` used to convert the mix TIME from milliseconds.
const GP_TIME_SCALE: i32 = -0x461c;
/// `.lit4` preset volume constants (each preset uses its own slot).
const GP_PRESET_ALL: i32 = -0x45f4;
const GP_PRESET_NO_SPEECH: i32 = -0x45f0;
const GP_PRESET_NO_MUSIC: i32 = -0x45ec;
const GP_PRESET_EFFECTS_ONLY: i32 = -0x45e8;
const GP_PRESET_MUSIC_ONLY: i32 = -0x45e4;

/// The mix keys the loader matches without case, with the `mAudioMixes` field each fills; the
/// `TIME` key is read separately.
const MIX_KEYS: [(&[u8], u32); 9] = [
    (b"MUSIC", 0x00),
    (b"DJ", 0x04),
    (b"PA", 0x08),
    (b"CHARACTER", 0x0c),
    (b"BOARD", 0x10),
    (b"COLLISION", 0x14),
    (b"AMBIENT", 0x18),
    (b"ARCADESFX", 0x1c),
    (b"ARCADESPEECH", 0x20),
];

// --- Helpers. ----------------------------------------------------------------------------------

fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn lit4_bits(c: &mut Cpu, off: i32) -> u32 {
    let at = gp(c).wrapping_add(off as u32);
    c.bus.read32(at)
}

/// Scratch frame below `sp` (restored when `f` succeeds, like the old frame's epilogue).
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buffer = (old as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(buffer);
    let r = f(c, buffer);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- SSXAudioSystem_LoadVolumeConfig (cSSXAudio_LoadMixes). -----------------------------------

/// Fill the nine integer fields and the time of one `tAudioMix` with the defaults (100 and 0).
fn init_audio_mixes(c: &mut Cpu, this: u32) {
    for i in 0..AUD_NUM_MAX_MIXES as u32 {
        let mix = this
            .wrapping_add(AUD_MIXES)
            .wrapping_add(i.wrapping_mul(AUD_MIX_STRIDE));
        for &off in &AUD_MIX_FIELDS {
            wr32(c, mix.wrapping_add(off), 100);
        }
        wr32(c, mix.wrapping_add(AUD_MIX_TIME), 0);
    }
}

/// `void cSSXAudio::LoadMixes()` (0x287fc8): read `data/config/mix.inf` with an owned
/// [`IniParser`], fill all 25 mixes with defaults 100/0, then up to 25 sections whose keys fill
/// the nine levels and the millisecond TIME (stored in seconds). Finally close the parser.
///
/// `val` is the old frame's `int` out slot: a key whose `= value` fails to parse leaves it as the
/// previous key set it (the old slot was never cleared, so before the first key it was stale
/// stack; here it starts at 0).
pub fn ssx_audio_system_load_volume_config(c: &mut Cpu, this: u32) -> R<()> {
    let filename_at = gp(c).wrapping_add(GP_AUDIO_MIX_FILENAME as u32);
    let filename = rd32(c, filename_at);
    wr32(c, this.wrapping_add(AUD_NUM_MIXES), 0);
    let mut parser = IniParser::open(c, filename, 0x100)?;
    // The old body copies `mBasePtr` into `mPtr` (`parser.cur = parser.start`).
    parser.ptr = parser.base;
    init_audio_mixes(c, this);
    let mut val: i32 = 0;
    loop {
        let count = rd32(c, this.wrapping_add(AUD_NUM_MIXES));
        if !((count as i32 as i64) < AUD_NUM_MAX_MIXES) {
            break;
        }
        if parser.next_section(c).is_none() {
            break;
        }
        while !parser.at_section_end(c) {
            let name = parser.read_token(c).to_vec();
            if let Some(&(key, field)) = MIX_KEYS
                .iter()
                .find(|(key, _)| name.eq_ignore_ascii_case(key))
            {
                if let Some(level) = parser.get_int(c, key) {
                    val = level;
                }
                let count = rd32(c, this.wrapping_add(AUD_NUM_MIXES));
                wr32(c, mix_field(this, count, field), val as u32);
            } else if name.eq_ignore_ascii_case(b"TIME") {
                if let Some(millis) = parser.get_int(c, b"TIME") {
                    val = millis;
                }
                let count = rd32(c, this.wrapping_add(AUD_NUM_MIXES));
                let scale = FpuF32(lit4_bits(c, GP_TIME_SCALE));
                let time = FpuF32::from_i32(val) * scale;
                wr32(c, mix_field(this, count, AUD_MIX_TIME), time.0);
            }
        }
        let next = rd32(c, this.wrapping_add(AUD_NUM_MIXES)).wrapping_add(1);
        wr32(c, this.wrapping_add(AUD_NUM_MIXES), next);
    }
    parser.close(c)
}

/// The address of field `field` of mix number `count`.
fn mix_field(this: u32, count: u32, field: u32) -> u32 {
    this.wrapping_add(AUD_MIXES)
        .wrapping_add(count.wrapping_mul(AUD_MIX_STRIDE))
        .wrapping_add(field)
}

// --- SSXAudioSystem_SetDebugMode (cSSXAudio_SetPreset). ---------------------------------------

fn set_channel(c: &mut Cpu, this: u32, channel: u32, f12: Option<u32>) -> R<()> {
    if let Some(bits) = f12 {
        c.f[12] = bits;
    }
    gcall(c, SSX_AUDIO_SYSTEM_SET_CHANNEL_VOLUME, [this, channel])?;
    Ok(())
}

/// `void cSSXAudio::SetPreset(int mode)` (0x288f60, the game calls it `SetDebugMode`): store
/// `mode` in `mPreset`; modes 0..5 set the ten channels and the arcade subchannels, any other
/// mode only stores. The mode check is the old whole-64-bit `a1 < 6`.
pub fn ssx_audio_system_set_debug_mode(c: &mut Cpu, this: u32, mode: u64) -> R<()> {
    wr32(c, this.wrapping_add(AUD_PRESET), mode as u32);
    if !(mode < 6) {
        return Ok(());
    }
    let set_arcade = |c: &mut Cpu, on: u32| -> R<()> {
        gcall(c, SSX_AUDIO_SYSTEM_SET_SFX_SUB_CHANNELS_ENABLED, [this, on])?;
        Ok(())
    };
    match mode as u32 {
        0 => {
            let v = lit4_bits(c, GP_PRESET_ALL);
            for ch in [1u32, 5, 2, 3, 4, 6, 7, 8, 9, 10] {
                set_channel(c, this, ch, Some(v))?;
            }
            set_arcade(c, 1)?;
        }
        1 => {
            let hi = lit4_bits(c, GP_PRESET_NO_SPEECH);
            let lo = 0u32;
            let seq = [
                (1, hi),
                (5, hi),
                (2, lo),
                (3, lo),
                (4, lo),
                (6, hi),
                (7, hi),
                (8, hi),
                (9, lo),
                (10, lo),
            ];
            for (ch, bits) in seq {
                set_channel(c, this, ch, Some(bits))?;
            }
            set_arcade(c, 1)?;
        }
        2 => {
            let v = lit4_bits(c, GP_PRESET_NO_MUSIC);
            set_channel(c, this, 1, Some(0))?;
            for ch in [5u32, 2, 3, 4, 6, 7, 8, 9, 10] {
                set_channel(c, this, ch, Some(v))?;
            }
            set_arcade(c, 1)?;
        }
        3 => {
            let hi = lit4_bits(c, GP_PRESET_EFFECTS_ONLY);
            let lo = 0u32;
            let seq = [
                (1, lo),
                (5, hi),
                (2, lo),
                (3, lo),
                (4, lo),
                (6, hi),
                (7, hi),
                (8, hi),
                (9, lo),
                (10, lo),
            ];
            for (ch, bits) in seq {
                set_channel(c, this, ch, Some(bits))?;
            }
            set_arcade(c, 1)?;
        }
        4 => {
            let v = lit4_bits(c, GP_PRESET_MUSIC_ONLY);
            set_channel(c, this, 1, Some(v))?;
            for ch in [5u32, 2, 3, 4, 6, 7, 8, 9, 10] {
                set_channel(c, this, ch, Some(0))?;
            }
            set_arcade(c, 0)?;
        }
        _ => {
            for ch in [1u32, 5, 2, 3, 4, 6, 7, 8, 9, 10] {
                set_channel(c, this, ch, Some(0))?;
            }
            set_arcade(c, 0)?;
        }
    }
    Ok(())
}

// --- SSXAudioSystem_ReadPlaylistNames. --------------------------------------------------------

/// `void cSSXAudio::ReadPlayListNames()` (0x289470): when `data/config/playlist.inf` exists,
/// parse up to 20 section names into `mPlayListName[count]` (`0x14` bytes each) and count them
/// in `mNumPlayLists`; a missing file only clears the count.
pub fn ssx_audio_system_read_playlist_names(c: &mut Cpu, this: u32) -> R<()> {
    let filename_at = gp(c).wrapping_add(GP_PLAYLIST_FILENAME as u32);
    let filename = rd32(c, filename_at);
    gcall(c, BXFILE_EXISTS, [filename])?;
    let exists = c.g[V0][0];
    let filename_at = gp(c).wrapping_add(GP_PLAYLIST_FILENAME as u32);
    let filename = rd32(c, filename_at);
    if exists == 0 {
        wr32(c, this.wrapping_add(AUD_NUM_PLAYLISTS), 0);
        return Ok(());
    }
    let mut parser = IniParser::open(c, filename, 0x100)?;
    wr32(c, this.wrapping_add(AUD_NUM_PLAYLISTS), 0);
    loop {
        let count = rd32(c, this.wrapping_add(AUD_NUM_PLAYLISTS));
        if !((count as i32 as i64) < AUD_MAX_PLAYLISTS) {
            break;
        }
        let Some(section) = parser.next_section(c) else {
            break;
        };
        // `strcpy` into the 20-byte slot (a longer name runs on into the next slot, as before).
        let dst = this
            .wrapping_add(AUD_PLAYLIST_NAMES)
            .wrapping_add(count.wrapping_mul(AUD_PLAYLIST_STRIDE));
        for (i, b) in section.iter().enumerate() {
            c.sb(dst.wrapping_add(i as u32), u64::from(*b));
        }
        c.sb(dst.wrapping_add(section.len() as u32), 0);
        let next = rd32(c, this.wrapping_add(AUD_NUM_PLAYLISTS)).wrapping_add(1);
        wr32(c, this.wrapping_add(AUD_NUM_PLAYLISTS), next);
    }
    parser.close(c)
}

// --- SSXAudioSystem_dtor. ---------------------------------------------------------------------

/// Copy an 8-byte-aligned table of `count` entries from guest memory to the stack frame.
fn copy_table_entries(c: &mut Cpu, src: u32, dst: u32, count: u32) {
    for i in 0..count {
        let v = c.ld(src.wrapping_add(i.wrapping_mul(8)));
        c.sd(dst.wrapping_add(i.wrapping_mul(8)), v);
    }
}

/// The g++ 2.95 not-in-charge (`flags == 0`) virtual-base vtable fix-up: copy the three base
/// vtables (`cSoundSys` 4 entries, `cBankMonitor` 8, `cBankManager` 7) onto the stack frame at
/// offsets `0`, `0x20`, `0x60`, rebase the delta words of the entries the old body adjusts
/// (`SoundSys` 1,2; `BankMonitor` 1,2,3,5,6; `BankManager` 1), and point the subobjects at the
/// copies. The old body reads the base-object pointers again after each vtable pointer store.
fn dtor_fixup_tables(c: &mut Cpu, this: u32, frame: u32) {
    // SoundSys table: 4 entries, stored at frame+0.
    copy_table_entries(c, VTABLE_SOUND_SYS, frame, 4);
    let e1 = c.lhu(VTABLE_SOUND_SYS.wrapping_add(0x8)) as u32;
    let e2 = c.lhu(VTABLE_SOUND_SYS.wrapping_add(0x10)) as u32;
    let vp = rd32(c, this.wrapping_add(AUD_VBASE_PTR));
    let bm = rd32(c, vp);
    let monitor = rd32(c, bm.wrapping_add(0x1d8));
    wr32(c, monitor.wrapping_add(4), frame);
    let vp = rd32(c, this.wrapping_add(AUD_VBASE_PTR));
    let bm = rd32(c, vp);
    let monitor = rd32(c, bm.wrapping_add(0x1d8));
    let delta1 = this.wrapping_sub(monitor.wrapping_sub(VBASE_SOUND_SYS));
    c.sh(frame.wrapping_add(0x8), e1.wrapping_add(delta1) as u64);
    c.sh(frame.wrapping_add(0x10), e2.wrapping_add(delta1) as u64);

    // BankMonitor table: 8 entries, stored at frame+0x20.
    let src = VTABLE_BANK_MONITOR;
    copy_table_entries(c, src, frame.wrapping_add(0x20), 8);
    let vp = rd32(c, this.wrapping_add(AUD_VBASE_PTR));
    let bm = rd32(c, vp);
    wr32(c, bm.wrapping_add(0xab0), frame.wrapping_add(0x20));
    let vp = rd32(c, this.wrapping_add(AUD_VBASE_PTR));
    let bm = rd32(c, vp);
    let delta2 = this.wrapping_sub(bm.wrapping_sub(VBASE_BANK_MANAGER));
    let b1 = c.lhu(src.wrapping_add(0x8)) as u32;
    let b2 = c.lhu(src.wrapping_add(0x10)) as u32;
    let b3 = c.lhu(src.wrapping_add(0x18)) as u32;
    let b5 = c.lhu(src.wrapping_add(0x28)) as u32;
    let b6 = c.lhu(src.wrapping_add(0x30)) as u32;
    c.sh(frame.wrapping_add(0x28), b1.wrapping_add(delta2) as u64);
    c.sh(frame.wrapping_add(0x30), b2.wrapping_add(delta2) as u64);
    c.sh(frame.wrapping_add(0x38), b3.wrapping_add(delta2) as u64);
    c.sh(frame.wrapping_add(0x48), b5.wrapping_add(delta2) as u64);
    c.sh(frame.wrapping_add(0x50), b6.wrapping_add(delta2) as u64);

    // BankManager table: 7 entries, stored at frame+0x60. The pointer store precedes the
    // delta patch in the old body; `bm` and `delta2` are the pointers loaded for the
    // BankMonitor table (the old body reuses them).
    let src = VTABLE_BANK_MANAGER;
    copy_table_entries(c, src, frame.wrapping_add(0x60), 7);
    let m1 = c.lhu(src.wrapping_add(0x8)) as u32;
    let patched = m1.wrapping_add(delta2) as u64;
    wr32(c, bm.wrapping_add(0x1d4), frame.wrapping_add(0x60));
    c.sh(frame.wrapping_add(0x68), patched);
}

/// `void SSXAudioSystem::~SSXAudioSystem(int flags)` (0x285210): store the base vtables, run
/// the `flags == 0` stack vtable fix-up, unload the loading-screen bank, remove the user-data
/// callback, shut the speech system down, close the language big file and free the play history
/// array, run the controller destructor, destroy the virtual bases for `flags & 2`, and delete
/// the object for `flags & 1`. `flags` is checked as the old whole 64-bit register.
pub fn ssx_audio_system_dtor(c: &mut Cpu, this: u32, flags: u64) -> R<()> {
    with_stack(c, 0x100, |c, frame| -> R<()> {
        wr32(c, this.wrapping_add(AUD_MUSIC_OBJ), VTABLE_MUSIC);
        wr32(c, this.wrapping_add(AUD_OBJECT_VPTR), VTABLE_OBJECT);
        wr32(c, this.wrapping_add(AUD_SPEECH_VPTR), VTABLE_SPEECH);

        let vp = rd32(c, this.wrapping_add(AUD_VBASE_PTR));
        let bm = rd32(c, vp);
        let monitor = rd32(c, bm.wrapping_add(0x1d8));
        wr32(c, monitor.wrapping_add(4), VTABLE_SOUND_SYS);
        let vp = rd32(c, this.wrapping_add(AUD_VBASE_PTR));
        let bm = rd32(c, vp);
        wr32(c, bm.wrapping_add(0xab0), VTABLE_BANK_MONITOR);
        let vp = rd32(c, this.wrapping_add(AUD_VBASE_PTR));
        let bm = rd32(c, vp);
        wr32(c, bm.wrapping_add(0x1d4), VTABLE_BANK_MANAGER);

        if flags == 0 {
            dtor_fixup_tables(c, this, frame);
        }

        gcall(c, SSX_AUDIO_UNLOAD_LOADING_SCREEN_BANK, [this])?;
        gcall(c, SNDSYS_REMOVE_USERDATA_CLIENT, [USERDATA_CALLBACK])?;
        gcall(c, SPEECH_SYS_SHUTDOWN, [this.wrapping_add(AUD_SPEECH_SUB)])?;
        let big = rd32(c, this.wrapping_add(AUD_LANGUAGE_BIG_FILE));
        let history;
        if big != 0 {
            gcall(c, FILESYS_DELBIGSYNC, [big, 0x64])?;
            history = rd32(c, this.wrapping_add(AUD_PLAY_HISTORY_ARRAY));
        } else {
            history = rd32(c, this.wrapping_add(AUD_PLAY_HISTORY_ARRAY));
        }
        if history != 0 {
            gcall(c, MEM_MAN_FREE, [history])?;
        }
        gcall(c, CONTROLLER_DTOR, [this, 0])?;

        if flags & 2 != 0 {
            let vp = rd32(c, this.wrapping_add(AUD_VBASE_PTR));
            gcall(c, STREAM_SYS_DTOR, [vp, 0])?;
            let vp = rd32(c, this.wrapping_add(AUD_VBASE_PTR));
            let bm = rd32(c, vp);
            gcall(c, SND_BANK_MAN_DTOR, [bm, 0])?;
            let vp = rd32(c, this.wrapping_add(AUD_VBASE_PTR));
            let bm = rd32(c, vp);
            let monitor = rd32(c, bm.wrapping_add(0x1d8));
            gcall(c, BANK_MONITOR_DTOR, [monitor, 0])?;
        }
        if flags & 1 != 0 {
            gcall(c, BUILTIN_DELETE, [this])?;
        }
        Ok(())
    })
}

// --- SSXAudioSystem_SetMusicEvent1. -----------------------------------------------------------

/// `void cSSXAudio::FrontEndFadeSong()` (0x2861d0, the hand port calls it `SetMusicEvent1`):
/// call the music object's function pointer at `*(this+0x5558) + 0x24` with the adjusted object
/// `this + 0x118 + lh(obj + 0x20)` and argument 1.
pub fn ssx_audio_system_set_music_event1(c: &mut Cpu, this: u32) -> R<()> {
    let obj = rd32(c, this.wrapping_add(AUD_MUSIC_OBJ));
    let delta = c.lh(obj.wrapping_add(0x20)) as u32;
    let target = rd32(c, obj.wrapping_add(0x24));
    let object = this.wrapping_add(0x118).wrapping_add(delta);
    gcall(c, target, [object, 1])?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_load_volume_config(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_load_volume_config(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_set_debug_mode(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_set_debug_mode(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_read_playlist_names(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_read_playlist_names(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_dtor(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_set_music_event1(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_set_music_event1(c, arg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0028_7fc8,
        a_load_volume_config,
        "SSXAudioSystem_LoadVolumeConfig",
    ),
    (
        0x0028_9470,
        a_read_playlist_names,
        "SSXAudioSystem_ReadPlaylistNames",
    ),
    (0x0028_8f60, a_set_debug_mode, "SSXAudioSystem_SetDebugMode"),
    (0x0028_5210, a_dtor, "SSXAudioSystem_dtor"),
    (
        0x0028_61d0,
        a_set_music_event1,
        "SSXAudioSystem_SetMusicEvent1",
    ),
];

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use ssx3_ee as ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;
    use std::ptr::addr_of_mut;

    const GATE: u32 = DATA + 0x2580;
    const MAGIC: u32 = 0x5e20_0049;

    // Fixture data, all in DATA+0x10000..0x40000.
    const CFG: u32 = DATA + 0x11000;
    const EXISTS_ANS: u32 = CFG + 0x10;
    const DELBIG_ADDR: u32 = CFG + 0x18;
    const DELBIG_VAL: u32 = CFG + 0x1c;
    const JOURNAL_ADDR: u32 = CFG + 0x20;
    const MUTATE_ADDR: u32 = CFG + 0x24;
    const MUTATE_VAL: u32 = CFG + 0x28;
    const STRINGS: u32 = DATA + 0x11800;
    /// Set while a folded producer runs: nested leaf fakes then run their real body unfolded.
    const IN_FOLD: u32 = CFG + 0x30;
    /// The `.inf` text the fakes serve: its length (a 64-bit word), the text and the buffer
    /// `operator new` answers.
    const INI_LEN: u32 = CFG + 0x38;
    const INI_TEXT: u32 = DATA + 0x12000;
    const INI_BUF: u32 = DATA + 0x14000;
    const THIS: u32 = DATA + 0x16000;
    const OBJ: u32 = DATA + 0x22000;
    const BM: u32 = DATA + 0x24000;
    const MON: u32 = DATA + 0x25000;
    const VP: u32 = DATA + 0x26000;
    const BIGFILE: u32 = DATA + 0x27000;
    const HISTORY: u32 = DATA + 0x27100;
    const HISTORY2: u32 = DATA + 0x27180;
    const STACK_JOURNAL: u32 = DATA + 0x27500;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn set_args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0][i]][0] = sx(*v);
        }
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn base(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, u64::from(MAGIC ^ entry), 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * (seed & 0x1ff));
        arm(c);
        r
    }

    fn rand64(r: &mut Rng) -> u64 {
        (r.next_u32() as u64) | ((r.next_u32() as u64) << 32)
    }

    macro_rules! gated_fake {
        ($name:ident, $shard:ident, $slot:ident, $gen:ident, $body:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ee::$shard::$gen);
                }
                $body(c);
            }
        };
    }

    fn ok0(c: &mut Cpu) {
        answer(c, 0);
    }

    // --- Simple callees: always return zero, leave f12/f13 and guest RAM alone. -----------------

    gated_fake!(
        fake_set_channel,
        s07,
        OVERRIDE_00287700,
        f_00287700__generated,
        ok0
    );
    gated_fake!(
        fake_set_arcade,
        s07,
        OVERRIDE_002875D0,
        f_002875d0__generated,
        ok0
    );
    // UnloadLoadingScreenBank: while the destructor's frame is alive, copy its 0x98-byte
    // vtable-copy area to a journal in guest RAM so the boundary oracle also compares the
    // copied tables and their rebased deltas (not just the stack-pointer fields).
    fn unload_body(c: &mut Cpu) {
        let journal = c.bus.read32(JOURNAL_ADDR);
        if journal != 0 {
            let frame = c.g[SP][0] as u32;
            for i in 0..0x98u32 {
                let b = c.bus.read8(frame.wrapping_add(i));
                c.bus.write8(journal.wrapping_add(i), b);
            }
        }
        answer(c, 0);
    }
    gated_fake!(
        fake_unload,
        s07,
        OVERRIDE_0028F730,
        f_0028f730__generated,
        unload_body
    );
    gated_fake!(
        fake_remove_userdata,
        s13,
        OVERRIDE_003B5A60,
        f_003b5a60__generated,
        ok0
    );
    gated_fake!(
        fake_speech_shutdown,
        s08,
        OVERRIDE_002B0DA0,
        f_002b0da0__generated,
        ok0
    );
    gated_fake!(
        fake_mem_free,
        s10,
        OVERRIDE_00317E98,
        f_00317e98__generated,
        ok0
    );
    gated_fake!(
        fake_controller_dtor,
        s08,
        OVERRIDE_002AB478,
        f_002ab478__generated,
        ok0
    );
    gated_fake!(
        fake_stream_dtor,
        s08,
        OVERRIDE_002AA648,
        f_002aa648__generated,
        ok0
    );
    gated_fake!(
        fake_bankman_dtor,
        s07,
        OVERRIDE_0028BB10,
        f_0028bb10__generated,
        ok0
    );
    gated_fake!(
        fake_monitor_dtor,
        s08,
        OVERRIDE_002ADEE8,
        f_002adee8__generated,
        ok0
    );
    gated_fake!(
        fake_delete,
        s10,
        OVERRIDE_00317E50,
        f_00317e50__generated,
        ok0
    );

    // BXFILE_exists answers the configured 64-bit word and optionally mutates a guest word
    // (the destructor-like reload of the file-name global after the call).
    fn bxfile_exists_body(c: &mut Cpu) {
        let addr = c.bus.read32(MUTATE_ADDR);
        if addr != 0 {
            let val = c.bus.read32(MUTATE_VAL);
            c.bus.write32(addr, val);
        }
        let v = c.bus.read64(EXISTS_ANS);
        answer(c, v);
    }
    gated_fake!(
        fake_bxfile_exists,
        s10,
        OVERRIDE_00317F38,
        f_00317f38__generated,
        bxfile_exists_body
    );

    // The file the loaders read: `BXFILE_size`, `operator new` and `FILE_loadat` serve the fixture's
    // text, so the constructor (run for real on the old side) and `IniParser::open` make the same
    // calls with the same answers.
    fn bxfile_size_body(c: &mut Cpu) {
        let v = c.bus.read64(INI_LEN);
        answer(c, v);
    }
    gated_fake!(
        fake_bxfile_size,
        s10,
        OVERRIDE_00317F98,
        f_00317f98__generated,
        bxfile_size_body
    );
    fn operator_new_body(c: &mut Cpu) {
        answer(c, INI_BUF as u64);
    }
    gated_fake!(
        fake_operator_new,
        s10,
        OVERRIDE_00317E30,
        f_00317e30__generated,
        operator_new_body
    );
    fn file_loadat_body(c: &mut Cpu) {
        let dst = c.g[A1][0] as u32;
        let n = c.g[A2][0] as u32;
        for i in 0..n.min(0x2000) {
            let b = c.bus.read8(INI_TEXT + i);
            c.bus.write8(dst.wrapping_add(i), b);
        }
        answer(c, 0);
    }
    gated_fake!(
        fake_file_loadat,
        s14,
        OVERRIDE_003E1B68,
        f_003e1b68__generated,
        file_loadat_body
    );

    // The old body's parser methods and `strcpy` run for real, folded: the typed side does the
    // same work in Rust (an owned `IniParser`, a direct byte copy). A leaf reached inside a folded
    // method (`strcasecmp` from `GetInt`) runs its body directly. The constructor and destructor
    // are not folded: `parser_map` drops their entries, so their file and free calls still compare
    // with those of `IniParser::open` and `close`.
    fn folded(c: &mut Cpu, body: fn(&mut Cpu)) {
        c.bus.write32(IN_FOLD, 1);
        fakes::fold(c, body);
        c.bus.write32(IN_FOLD, 0);
    }

    macro_rules! fold_fakes {
        ($(($fake:ident, $shard:ident, $slot:ident, $gen:ident, $leaf:expr)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($fake), ee::$shard::$gen);
                    }
                    // Any producer reached inside a folded one (a method calling another method
                    // or a leaf) runs directly: it is part of the outer fold.
                    if c.bus.read32(IN_FOLD) != 0 {
                        return ee::$shard::$gen(c);
                    }
                    folded(c, ee::$shard::$gen);
                }
            )*
            fn hook_folds() {
                $(
                    hook(
                        addr_of_mut!(ee::$shard::$slot),
                        $fake,
                        prev_cell($fake),
                    );
                )*
            }
        };
    }

    fold_fakes!(
        (
            fold_next_section,
            s08,
            OVERRIDE_002A7B08,
            f_002a7b08__generated,
            false
        ),
        (
            fold_is_eof,
            s08,
            OVERRIDE_002A7F90,
            f_002a7f90__generated,
            false
        ),
        (
            fold_read_token,
            s08,
            OVERRIDE_002A7DA0,
            f_002a7da0__generated,
            false
        ),
        (
            fold_get_int,
            s08,
            OVERRIDE_002A80D8,
            f_002a80d8__generated,
            false
        ),
        (
            fold_strcasecmp,
            s15,
            OVERRIDE_0041AA88,
            f_0041aa88__generated,
            true
        ),
        (
            fold_strcpy,
            s15,
            OVERRIDE_004166F4,
            f_004166f4__generated,
            true
        ),
    );

    const INI_CTOR: u32 = 0x002a_77f8;
    const INI_DTOR: u32 = 0x002a_7890;

    fn parser_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            INI_CTOR | INI_DTOR => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    // FILESYS_delbigsync: optionally writes a configuration word into a configured address so
    // the destructor's reload of the play-history field after the call is exercised.
    fn delbigsync_body(c: &mut Cpu) {
        let addr = c.bus.read32(DELBIG_ADDR);
        let val = c.bus.read32(DELBIG_VAL);
        if addr != 0 {
            c.bus.write32(addr, val);
        }
        answer(c, 0);
    }
    gated_fake!(
        fake_delbigsync,
        s14,
        OVERRIDE_003DEDC0,
        f_003dedc0__generated,
        delbigsync_body
    );

    fn arm(c: &mut Cpu) {
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317F38),
            fake_bxfile_exists,
            prev_cell(fake_bxfile_exists),
        );
        hook(
            addr_of_mut!(ee::s07::OVERRIDE_00287700),
            fake_set_channel,
            prev_cell(fake_set_channel),
        );
        hook(
            addr_of_mut!(ee::s07::OVERRIDE_002875D0),
            fake_set_arcade,
            prev_cell(fake_set_arcade),
        );
        hook(
            addr_of_mut!(ee::s07::OVERRIDE_0028F730),
            fake_unload,
            prev_cell(fake_unload),
        );
        hook(
            addr_of_mut!(ee::s13::OVERRIDE_003B5A60),
            fake_remove_userdata,
            prev_cell(fake_remove_userdata),
        );
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002B0DA0),
            fake_speech_shutdown,
            prev_cell(fake_speech_shutdown),
        );
        hook(
            addr_of_mut!(ee::s14::OVERRIDE_003DEDC0),
            fake_delbigsync,
            prev_cell(fake_delbigsync),
        );
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E98),
            fake_mem_free,
            prev_cell(fake_mem_free),
        );
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002AB478),
            fake_controller_dtor,
            prev_cell(fake_controller_dtor),
        );
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002AA648),
            fake_stream_dtor,
            prev_cell(fake_stream_dtor),
        );
        hook(
            addr_of_mut!(ee::s07::OVERRIDE_0028BB10),
            fake_bankman_dtor,
            prev_cell(fake_bankman_dtor),
        );
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002ADEE8),
            fake_monitor_dtor,
            prev_cell(fake_monitor_dtor),
        );
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E50),
            fake_delete,
            prev_cell(fake_delete),
        );
        hook_folds();
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317F98),
            fake_bxfile_size,
            prev_cell(fake_bxfile_size),
        );
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E30),
            fake_operator_new,
            prev_cell(fake_operator_new),
        );
        hook(
            addr_of_mut!(ee::s14::OVERRIDE_003E1B68),
            fake_file_loadat,
            prev_cell(fake_file_loadat),
        );
        c.bus.write32(IN_FOLD, 0);
        c.bus.write32(GATE, MAGIC);
    }

    fn write_name_string(c: &mut Cpu, at: u32, s: &str) {
        let bytes = s.as_bytes();
        for (i, &b) in bytes.iter().enumerate() {
            c.bus.write8(at.wrapping_add(i as u32), b);
        }
        c.bus.write8(at.wrapping_add(bytes.len() as u32), 0);
    }

    // --- Boundary tests. ----------------------------------------------------------------------

    /// The `mix.inf` text of fixture `seed`: sections of zero to three lines; the nine level keys
    /// and `TIME` (upper and lower case), a line of an unknown key, and integer values at the
    /// edges. Every key has a number after its `=` (the old body reads its stack slot
    /// uninitialised when a value fails to parse).
    fn mix_text(seed: u32) -> String {
        let keys = [
            "MUSIC",
            "DJ",
            "PA",
            "CHARACTER",
            "BOARD",
            "COLLISION",
            "AMBIENT",
            "ARCADESFX",
            "ARCADESPEECH",
            "TIME",
            "NOT_A_KEY",
            "music",
            "time",
        ];
        let values = [
            "0",
            "1",
            "100",
            "-5",
            "2147483647",
            "-2147483648",
            "1000",
            "12345",
        ];
        let sections = [0usize, 1, 2, 3, 5, 10, 23, 24, 25, 26][(seed as usize / 6) % 10];
        let mut text = String::new();
        for s in 0..sections {
            text.push_str(&format!("[S{s}]\n"));
            for line in 0..(seed as usize + s) % 4 {
                let k = keys[(seed as usize + 3 * s + line) % keys.len()];
                let v = values[(seed as usize + s + 5 * line) % values.len()];
                text.push_str(&format!("{k} = {v}\n"));
            }
        }
        text
    }

    fn serve_text(c: &mut Cpu, text: &str) {
        for (i, b) in text.bytes().enumerate() {
            c.bus.write8(INI_TEXT + i as u32, b);
        }
        c.bus.write64(INI_LEN, text.len() as u64);
    }

    #[test]
    fn ssx_audio_system_load_volume_config_boundary() {
        // Branches: an empty file (size 0, nothing loaded); zero, one, a few, 23 to 26 sections
        // (the 25-mix limit stops the loop with the file unread); sections with zero to three
        // lines; every key (nine integer levels, TIME in both cases, a lower-case level key) and
        // an unknown key; integer values at the edges (negative, int max/min) and varied .lit4
        // TIME scales. Not covered: a key whose value is not a number (the old body reads its
        // uninitialised stack slot there).
        fakes::boundary_mapped(
            ee::s07::f_00287fc8__generated,
            a_load_volume_config,
            120,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_7fc8);
                crate::difftest::elf_image(c);
                fill(c, &mut r, THIS, 0x1b40);
                let filename = STRINGS + 0x700;
                write_name_string(c, filename, "data/config/mix.inf");
                put32(
                    c,
                    GAME_GP.wrapping_add(GP_AUDIO_MIX_FILENAME as u32),
                    filename,
                );
                // Mix TIME scale (.lit4 at gp - 0x461c): valid PS2 floats, varied.
                let scale = [
                    0x3a83_126f,
                    0x3f80_0000,
                    0x0000_0000,
                    0xbf80_0000,
                    0x4120_0000,
                    0x0000_0001,
                ][(seed as usize) % 6];
                put32(c, GAME_GP.wrapping_add(GP_TIME_SCALE as u32), scale);
                serve_text(c, &mix_text(seed));
                set_args(c, &[THIS]);
            },
            parser_map,
            // The old `sscanf` (under `GetInt`) initialises newlib's stdio/reent statics
            // (0x454690.., 0x454834..); the owned-value scan never touches them (as in
            // `soundsys_22`'s `ini_parser_read_int_boundary`).
            &[0x0045_4000..0x0045_5000],
        );
    }

    #[test]
    fn ssx_audio_system_set_debug_mode_boundary() {
        // Branches: modes 0..5 (each channel/arcade call sequence and f12 values, with distinct
        // .lit4 slots per preset); mode >= 6, low-word 0..5 with high bits set, and 0xffff...
        // (whole-64 check: only mPreset stored, no calls).
        fakes::boundary_mapped(
            ee::s07::f_00288f60__generated,
            a_set_debug_mode,
            72,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_8f60);
                fill(c, &mut r, THIS, 0x1920);
                // The mode jump table at 0x482970 (the old body dispatches through it).
                let table: [u32; 6] = [
                    0x0028_8fa0,
                    0x0028_9024,
                    0x0028_90cc,
                    0x0028_9150,
                    0x0028_9214,
                    0x0028_92cc,
                ];
                for (i, &t) in table.iter().enumerate() {
                    put32(c, 0x0048_2970 + 4 * i as u32, t);
                }
                // Distinct preset constants at the five .lit4 slots the old body reads.
                let slots = [
                    (GP_PRESET_ALL, 0x3f80_0000u32),
                    (GP_PRESET_NO_SPEECH, 0x4000_0000),
                    (GP_PRESET_NO_MUSIC, 0x4040_0000),
                    (GP_PRESET_EFFECTS_ONLY, 0x4080_0000),
                    (GP_PRESET_MUSIC_ONLY, 0x40a0_0000),
                ];
                for (off, base_bits) in slots {
                    // Vary the mantissa by seed so each slot is recognisable.
                    put32(
                        c,
                        GAME_GP.wrapping_add(off as u32),
                        base_bits ^ (seed & 0x3f),
                    );
                }
                let modes: [u64; 16] = [
                    0,
                    1,
                    2,
                    3,
                    4,
                    5,
                    6,
                    7,
                    10,
                    0xffff_ffff_ffff_ffff,
                    0x1_0000_0000,
                    0x1_0000_0000 | 1,
                    0x1_0000_0000 | 5,
                    0x8000_0000_0000_0000 | 2,
                    0x0000_0001_0000_0002,
                    0x0000_0002_0000_0004,
                ];
                // Every mode 0..5 gets many seeds; skip modes get high-bit variations too.
                let mode = if (seed as usize) % 3 != 0 {
                    modes[(seed as usize / 3) % 6]
                } else {
                    modes[6 + ((seed as usize) / 6) % 10]
                };
                set_args(c, &[THIS]);
                c.g[A1][0] = mode;
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The `playlist.inf` text of fixture `n_sections`: names of every shape (empty, one letter,
    /// words, one that runs past its 20-byte slot into the next) and comment lines between.
    fn playlist_text(n_sections: usize, seed: u32) -> String {
        let mut text = String::new();
        for i in 0..n_sections {
            let name = match (i + seed as usize) % 5 {
                0 => "",
                1 => "A",
                2 => "name",
                3 if i < 18 => "a_very_long_playlist_name_over_twenty",
                _ => "section",
            };
            text.push_str(&format!("# {i}\n[{name}]\nSONG = \"s{i}\"\n"));
        }
        text
    }

    #[test]
    fn ssx_audio_system_read_playlist_names_boundary() {
        // Branches: missing file (whole-64 zero result; high-only nonzero takes the open path);
        // an existing but empty file; sections present / none / 20-name limit reached (19, 20 and
        // 25 sections); empty, short and over-long names copied at `mPlayListName[count]`
        // (count*0x14 stride), the parser closed; the file name reloaded after `BXFILE_exists`.
        fakes::boundary_mapped(
            ee::s07::f_00289470__generated,
            a_read_playlist_names,
            64,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_9470);
                crate::difftest::elf_image(c);
                fill(c, &mut r, THIS, 0x18c0);
                let filename = STRINGS + 0x700;
                write_name_string(c, filename, "data/config/playlist.inf");
                put32(
                    c,
                    GAME_GP.wrapping_add(GP_PLAYLIST_FILENAME as u32),
                    filename,
                );
                // Missing on a quarter of seeds (all bits zero); open otherwise, including
                // high-only nonzero answers.
                let exists: u64 = match seed % 8 {
                    0 => 0,
                    1 => 0,
                    2 => 1,
                    3 => 1u64 << 32,
                    _ => 1,
                };
                put64(c, EXISTS_ANS, exists);
                put32(c, MUTATE_ADDR, 0);
                put32(c, MUTATE_VAL, 0);
                if exists != 0 && seed % 2 == 0 {
                    let filename2 = STRINGS + 0x740;
                    write_name_string(c, filename2, "data/config/playlist2.inf");
                    put32(
                        c,
                        MUTATE_ADDR,
                        GAME_GP.wrapping_add(GP_PLAYLIST_FILENAME as u32),
                    );
                    put32(c, MUTATE_VAL, filename2);
                }
                let n_sections = [0usize, 1, 2, 5, 19, 20, 25][(seed as usize / 8) % 7];
                serve_text(c, &playlist_text(n_sections, seed));
                set_args(c, &[THIS]);
            },
            parser_map,
            &[],
        );
    }

    #[test]
    fn ssx_audio_system_dtor_boundary() {
        // Branches: flags == 0 (vtable fix-up with stack copies/rebased deltas, storing the stack
        // pointers into monitor+4/BM+0xab0/BM+0x1d4) vs nonzero (including high-only nonzero and
        // high bit with low 0..3); big file zero/nonzero (call order and reload of history after
        // FILESYS_delbigsync); history array zero/nonzero (free call); flags bit 1 (virtual base
        // destructors, each with a0 from the current chain), flags bit 0 (operator delete).
        fakes::boundary_mapped(
            ee::s07::f_00285210__generated,
            a_dtor,
            60,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_5210);
                fill(c, &mut r, THIS, 0x1c00);
                fill(c, &mut r, BM, 0x300);
                fill(c, &mut r, MON, 0x10);
                fill(c, &mut r, VP, 4);
                fill(c, &mut r, BIGFILE, 8);
                fill(c, &mut r, HISTORY, 8);
                // The base vtables the fix-up copies and the delta words it rebases.
                for i in 0..4u32 {
                    c.bus.write64(VTABLE_SOUND_SYS + 8 * i, rand64(&mut r));
                }
                for i in 0..8u32 {
                    c.bus.write64(VTABLE_BANK_MONITOR + 8 * i, rand64(&mut r));
                }
                for i in 0..7u32 {
                    c.bus.write64(VTABLE_BANK_MANAGER + 8 * i, rand64(&mut r));
                }
                // The virtual-base pointer chain: *(this+0x118) -> BM; BM+0x1d8 -> MON.
                put32(c, THIS + AUD_VBASE_PTR, VP);
                put32(c, VP, BM);
                put32(c, BM + 0x1d8, MON);
                // Six data combinations (big file / history before and after delbigsync).
                let combo = seed % 6;
                let (big, history0, delbig_writes) = match combo {
                    0 => (0u32, 0u32, None),
                    1 => (0u32, HISTORY, None),
                    2 => (BIGFILE, 0u32, Some(HISTORY2)),
                    3 => (BIGFILE, HISTORY, Some(0)),
                    4 => (BIGFILE, HISTORY, Some(HISTORY2)),
                    _ => (BIGFILE, 0u32, Some(0)),
                };
                put32(c, THIS + AUD_LANGUAGE_BIG_FILE, big);
                put32(c, THIS + AUD_PLAY_HISTORY_ARRAY, history0);
                put32(c, DELBIG_ADDR, 0);
                put32(c, DELBIG_VAL, 0);
                if let Some(v) = delbig_writes {
                    put32(c, DELBIG_ADDR, THIS + AUD_PLAY_HISTORY_ARRAY);
                    put32(c, DELBIG_VAL, v);
                    // Seed content at the destination so a zero write is distinguishable.
                    if v != 0 {
                        put32(c, v, 0x1234_5678);
                    }
                }
                let flag_cases: [u64; 10] = [
                    0,
                    1,
                    2,
                    3,
                    0x1_0000_0000,
                    0x1_0000_0001,
                    0x1_0000_0002,
                    0x1_0000_0003,
                    0xffff_ffff_ffff_ffff,
                    0x8000_0000_0000_0000,
                ];
                let flags = flag_cases[(seed as usize / 6) % flag_cases.len()];
                put32(c, JOURNAL_ADDR, if flags == 0 { STACK_JOURNAL } else { 0 });
                set_args(c, &[THIS]);
                c.g[A1][0] = flags;
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ssx_audio_system_set_music_event1_boundary() {
        // No branches: one indirect call with this+0x118+lh(obj+0x20) and a1=1 for positive,
        // negative and wrap-around short deltas; f12/f13 untouched.
        fakes::boundary_mapped(
            ee::s07::f_002861d0__generated,
            a_set_music_event1,
            32,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_61d0);
                fill(c, &mut r, THIS, 0x1558);
                fill(c, &mut r, OBJ, 0x10);
                let obj = OBJ;
                put32(c, THIS + AUD_MUSIC_OBJ, obj);
                let deltas: [u16; 8] = [0, 4, 0x7ffc, 0xfffc, 0xfff8, 0x8000, 0xfffe, 0x7fff];
                c.bus.write16(obj + 0x20, deltas[(seed as usize) % 8]);
                let target = fakes::FAKE + 0x10 * ((seed % 4) as u32);
                put32(c, obj + 0x24, target);
                set_args(c, &[THIS]);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
