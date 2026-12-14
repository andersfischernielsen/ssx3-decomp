//! `src/sound/ssxAudio.cpp`: the volume-mix table loader, preset (`SetDebugMode`), play-list
//! name reader, the audio-system destructor and the music event helper, as typed native Rust
//! (cluster n20, list `list-n20-sound-ssxaudio-6`).
//!
//! The audio system (`cSSXAudio`) and its `FileParser` scratch stay in guest RAM at their
//! original layout; fields are accessed through named offsets below. Calls into functions that
//! are still register-level (the `FileParser` methods, `strcasecmp`/`strcpy`, the subsystem
//! destructors, `SetChannelVolume`/`SetSfxSubChannelsEnabled`) stay `gcall`s by address, so the
//! call logs match the old bodies'.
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
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BXFILE_EXISTS: u32 = 0x0031_7f38;
const FILE_PARSER_CTOR: u32 = 0x002a_77f8;
const FILE_PARSER_DTOR: u32 = 0x002a_7890;
const FILE_PARSER_FIND_NEXT_SECTION: u32 = 0x002a_7b08;
const FILE_PARSER_GET_NAME: u32 = 0x002a_7da0;
const FILE_PARSER_IS_EOF: u32 = 0x002a_7f90;
const FILE_PARSER_ASSIGN_INT: u32 = 0x002a_80d8;
const STRCASECMP: u32 = 0x0041_aa88;
const STRCPY: u32 = 0x0041_66f4;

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

/// The string constants the mix loader matches (`0x4a0000 + offset`).
const KEY_MUSIC: u32 = 0x004a_35d8;
const KEY_DJ: u32 = 0x004a_35e0;
const KEY_PA: u32 = 0x004a_35e8;
const KEY_CHARACTER: u32 = 0x004a_2930;
const KEY_BOARD: u32 = 0x004a_35b0;
const KEY_COLLISION: u32 = 0x004a_2940;
const KEY_AMBIENT: u32 = 0x004a_35f0;
const KEY_ARCADE_SFX: u32 = 0x004a_2950;
const KEY_ARCADE_SPEECH: u32 = 0x004a_2960;
const KEY_TIME: u32 = 0x004a_35f8;

/// `(key string, mAudioMixes field offset)`, in the old body's comparison order.
const MIX_KEYS: [(u32, u32); 9] = [
    (KEY_MUSIC, 0x00),
    (KEY_DJ, 0x04),
    (KEY_PA, 0x08),
    (KEY_CHARACTER, 0x0c),
    (KEY_BOARD, 0x10),
    (KEY_COLLISION, 0x14),
    (KEY_AMBIENT, 0x18),
    (KEY_ARCADE_SFX, 0x1c),
    (KEY_ARCADE_SPEECH, 0x20),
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

/// One matched integer key: `AssignInt(&parser, key, &val)` then store `val` into the field
/// named by `field_off` of mix `mNumAudioMixes` (count read after the call, as the old body).
fn assign_mix_level(
    c: &mut Cpu,
    parser: u32,
    val_slot: u32,
    this: u32,
    key: u32,
    field_off: u32,
) -> R<()> {
    gcall(c, FILE_PARSER_ASSIGN_INT, [parser, key, val_slot])?;
    let count = rd32(c, this.wrapping_add(AUD_NUM_MIXES));
    let val = rd32(c, val_slot);
    let at = this
        .wrapping_add(AUD_MIXES)
        .wrapping_add(count.wrapping_mul(AUD_MIX_STRIDE))
        .wrapping_add(field_off);
    wr32(c, at, val);
    Ok(())
}

/// The TIME key: `AssignInt`, then `(float)val * .lit4[gp - 0x461c]` stored into `mix.time`.
fn assign_mix_time(c: &mut Cpu, parser: u32, val_slot: u32, this: u32) -> R<()> {
    gcall(c, FILE_PARSER_ASSIGN_INT, [parser, KEY_TIME, val_slot])?;
    let count = rd32(c, this.wrapping_add(AUD_NUM_MIXES));
    let val = rd32(c, val_slot) as i32;
    let scale = FpuF32(lit4_bits(c, GP_TIME_SCALE));
    let time = FpuF32::from_i32(val) * scale;
    let at = this
        .wrapping_add(AUD_MIXES)
        .wrapping_add(count.wrapping_mul(AUD_MIX_STRIDE))
        .wrapping_add(AUD_MIX_TIME);
    c.sw(at, time.0 as u64);
    Ok(())
}

/// `void cSSXAudio::LoadMixes()` (0x287fc8): read `data/config/mix.inf` with a `FileParser`,
/// fill all 25 mixes with defaults 100/0, then up to 25 sections whose keys fill the nine
/// levels and the millisecond TIME (stored in seconds). Finally destroy the parser.
pub fn ssx_audio_system_load_volume_config(c: &mut Cpu, this: u32) -> R<()> {
    let filename_at = gp(c).wrapping_add(GP_AUDIO_MIX_FILENAME as u32);
    let filename = rd32(c, filename_at);
    wr32(c, this.wrapping_add(AUD_NUM_MIXES), 0);
    with_stack(c, 0x8d0, |c, frame| -> R<()> {
        let val_slot = frame.wrapping_add(0x810);
        gcall(c, FILE_PARSER_CTOR, [frame, filename, 0x100])?;
        // The old body copies `mBasePtr` into `mPtr` (`parser.cur = parser.start`).
        let base = rd32(c, frame.wrapping_add(0x4));
        wr32(c, frame.wrapping_add(0x8), base);
        init_audio_mixes(c, this);
        loop {
            let count = rd32(c, this.wrapping_add(AUD_NUM_MIXES));
            if !((count as i32 as i64) < AUD_NUM_MAX_MIXES) {
                break;
            }
            gcall(c, FILE_PARSER_FIND_NEXT_SECTION, [frame])?;
            if c.g[V0][0] == 0 {
                break;
            }
            loop {
                gcall(c, FILE_PARSER_IS_EOF, [frame])?;
                if c.g[V0][0] != 0 {
                    break;
                }
                gcall(c, FILE_PARSER_GET_NAME, [frame])?;
                let name = c.g[V0][0] as u32;
                let mut matched = false;
                for &(key, off) in MIX_KEYS.iter() {
                    gcall(c, STRCASECMP, [name, key])?;
                    if c.g[V0][0] == 0 {
                        assign_mix_level(c, frame, val_slot, this, key, off)?;
                        matched = true;
                        break;
                    }
                }
                if !matched {
                    gcall(c, STRCASECMP, [name, KEY_TIME])?;
                    if c.g[V0][0] == 0 {
                        assign_mix_time(c, frame, val_slot, this)?;
                    }
                }
            }
            let next = rd32(c, this.wrapping_add(AUD_NUM_MIXES)).wrapping_add(1);
            wr32(c, this.wrapping_add(AUD_NUM_MIXES), next);
        }
        gcall(c, FILE_PARSER_DTOR, [frame, 2])?;
        Ok(())
    })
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
    with_stack(c, 0x840, |c, parser| -> R<()> {
        gcall(c, FILE_PARSER_CTOR, [parser, filename, 0x100])?;
        wr32(c, this.wrapping_add(AUD_NUM_PLAYLISTS), 0);
        loop {
            let count = rd32(c, this.wrapping_add(AUD_NUM_PLAYLISTS));
            if !((count as i32 as i64) < AUD_MAX_PLAYLISTS) {
                break;
            }
            gcall(c, FILE_PARSER_FIND_NEXT_SECTION, [parser])?;
            if c.g[V0][0] == 0 {
                break;
            }
            let section = c.g[V0][0] as u32;
            let count = rd32(c, this.wrapping_add(AUD_NUM_PLAYLISTS));
            let dst = this
                .wrapping_add(AUD_PLAYLIST_NAMES)
                .wrapping_add(count.wrapping_mul(AUD_PLAYLIST_STRIDE));
            gcall(c, STRCPY, [dst, section])?;
            let next = rd32(c, this.wrapping_add(AUD_NUM_PLAYLISTS)).wrapping_add(1);
            wr32(c, this.wrapping_add(AUD_NUM_PLAYLISTS), next);
        }
        gcall(c, FILE_PARSER_DTOR, [parser, 2])?;
        Ok(())
    })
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
    (0x0028_8f60, a_set_debug_mode, "SSXAudioSystem_SetDebugMode"),
    (
        0x0028_9470,
        a_read_playlist_names,
        "SSXAudioSystem_ReadPlaylistNames",
    ),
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
    const FIND_CTR: u32 = CFG + 0x00;
    const ISEOF_CTR: u32 = CFG + 0x04;
    const GETNAME_CTR: u32 = CFG + 0x08;
    const ASSIGN_CTR: u32 = CFG + 0x0c;
    const EXISTS_ANS: u32 = CFG + 0x10;
    const DELBIG_ADDR: u32 = CFG + 0x18;
    const DELBIG_VAL: u32 = CFG + 0x1c;
    const JOURNAL_ADDR: u32 = CFG + 0x20;
    const MUTATE_ADDR: u32 = CFG + 0x24;
    const MUTATE_VAL: u32 = CFG + 0x28;
    const VALS: u32 = DATA + 0x11100;
    const NAMES: u32 = DATA + 0x11200;
    const FIND_SCRIPT: u32 = DATA + 0x11280;
    const ISEOF_SCRIPT: u32 = DATA + 0x11400;
    const STRINGS: u32 = DATA + 0x11800;
    const VALUE_LEN: u32 = 16;
    const NAME_LEN: u32 = 32;
    const FIND_LEN: usize = 32;
    const ISEOF_LEN: usize = 128;
    const THIS: u32 = DATA + 0x16000;
    const OBJ: u32 = DATA + 0x22000;
    const BM: u32 = DATA + 0x24000;
    const MON: u32 = DATA + 0x25000;
    const VP: u32 = DATA + 0x26000;
    const BIGFILE: u32 = DATA + 0x27000;
    const HISTORY: u32 = DATA + 0x27100;
    const HISTORY2: u32 = DATA + 0x27180;
    const STACK_JOURNAL: u32 = DATA + 0x27500;
    const UNKNOWN_NAME: u32 = STRINGS + 0x800;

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
        fake_parser_ctor,
        s08,
        OVERRIDE_002A77F8,
        f_002a77f8__generated,
        ok0
    );
    gated_fake!(
        fake_parser_dtor,
        s08,
        OVERRIDE_002A7890,
        f_002a7890__generated,
        ok0
    );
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

    // FileParser_GetName answers the next name pointer from NAMES.
    fn get_name_body(c: &mut Cpu) {
        let n = c.bus.read32(GETNAME_CTR);
        c.bus.write32(GETNAME_CTR, n.wrapping_add(1));
        let idx = n % NAME_LEN;
        let v = c.bus.read32(NAMES + 4 * idx);
        answer(c, v as u64);
    }
    gated_fake!(
        fake_get_name,
        s08,
        OVERRIDE_002A7DA0,
        f_002a7da0__generated,
        get_name_body
    );

    // strcasecmp: equal only for the same string address; a mismatch is a high-only nonzero
    // (the old body checks the whole 64-bit v0).
    fn strcasecmp_body(c: &mut Cpu) {
        let a0 = c.g[A0][0] as u32;
        let a1 = c.g[A1][0] as u32;
        if a0 == a1 {
            answer(c, 0);
        } else {
            answer(c, 1u64 << 32);
        }
    }
    gated_fake!(
        fake_strcasecmp,
        s15,
        OVERRIDE_0041AA88,
        f_0041aa88__generated,
        strcasecmp_body
    );

    // AssignInt writes the next scripted value through a2.
    fn assign_int_body(c: &mut Cpu) {
        let n = c.bus.read32(ASSIGN_CTR);
        c.bus.write32(ASSIGN_CTR, n.wrapping_add(1));
        let v = c.bus.read32(VALS + 4 * (n % VALUE_LEN));
        let out = c.g[A2][0] as u32;
        c.bus.write32(out, v);
        answer(c, 1);
    }
    gated_fake!(
        fake_assign_int,
        s08,
        OVERRIDE_002A80D8,
        f_002a80d8__generated,
        assign_int_body
    );

    // FindNextSection answers the next 64-bit script entry (zero past the script).
    fn find_section_body(c: &mut Cpu) {
        let n = c.bus.read32(FIND_CTR);
        c.bus.write32(FIND_CTR, n.wrapping_add(1));
        let v = if (n as usize) < FIND_LEN {
            c.bus.read64(FIND_SCRIPT + 8 * n)
        } else {
            0
        };
        answer(c, v);
    }
    gated_fake!(
        fake_find_section,
        s08,
        OVERRIDE_002A7B08,
        f_002a7b08__generated,
        find_section_body
    );

    // IsEOF answers the next 64-bit script entry (nonzero past the script ends every loop).
    fn iseof_body(c: &mut Cpu) {
        let n = c.bus.read32(ISEOF_CTR);
        c.bus.write32(ISEOF_CTR, n.wrapping_add(1));
        let v = if (n as usize) < ISEOF_LEN {
            c.bus.read64(ISEOF_SCRIPT + 8 * n)
        } else {
            1
        };
        answer(c, v);
    }
    gated_fake!(
        fake_iseof,
        s08,
        OVERRIDE_002A7F90,
        f_002a7f90__generated,
        iseof_body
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

    // strcpy: bounded byte copy including the terminating NUL, returns dst.
    fn strcpy_body(c: &mut Cpu) {
        let dst = c.g[A0][0] as u32;
        let src = c.g[A1][0] as u32;
        let mut i = 0u32;
        loop {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(dst.wrapping_add(i), b);
            i += 1;
            if b == 0 || i >= 0x40 {
                break;
            }
        }
        answer(c, dst as u64);
    }
    gated_fake!(
        fake_strcpy,
        s15,
        OVERRIDE_004166F4,
        f_004166f4__generated,
        strcpy_body
    );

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
            addr_of_mut!(ee::s08::OVERRIDE_002A77F8),
            fake_parser_ctor,
            prev_cell(fake_parser_ctor),
        );
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002A7890),
            fake_parser_dtor,
            prev_cell(fake_parser_dtor),
        );
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002A7B08),
            fake_find_section,
            prev_cell(fake_find_section),
        );
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002A7DA0),
            fake_get_name,
            prev_cell(fake_get_name),
        );
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002A7F90),
            fake_iseof,
            prev_cell(fake_iseof),
        );
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002A80D8),
            fake_assign_int,
            prev_cell(fake_assign_int),
        );
        hook(
            addr_of_mut!(ee::s15::OVERRIDE_0041AA88),
            fake_strcasecmp,
            prev_cell(fake_strcasecmp),
        );
        hook(
            addr_of_mut!(ee::s15::OVERRIDE_004166F4),
            fake_strcpy,
            prev_cell(fake_strcpy),
        );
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

    #[test]
    fn ssx_audio_system_load_volume_config_boundary() {
        // Branches: missing-file? (no, LoadMixes always constructs the parser), FindNextSection
        // zero immediately / after some sections / count reaching 25; FindNextSection high-only
        // nonzero entries; IsEOF nonzero immediately (zero keys) / high-only EOF / keys before
        // EOF; every key (nine integer levels + TIME) and an unmatched name; TIME int values with
        // edge bit patterns and varied .lit4 scale.
        fakes::boundary_mapped(
            ee::s07::f_00287fc8__generated,
            a_load_volume_config,
            64,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_7fc8);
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
                // Integer values AssignInt returns (read back with lw, sign-extended).
                let vals: [u32; 10] = [
                    0,
                    1,
                    100,
                    0xffff_fffb,
                    0x7fff_ffff,
                    0x8000_0000,
                    0xffff_ffff,
                    1000,
                    0x1234_5678,
                    0xffff_ff9c,
                ];
                for (i, &v) in vals.iter().enumerate() {
                    put32(c, VALS + 4 * i as u32, v);
                }
                // GetName's script: the ten key strings and an unknown string, rotated by seed.
                let keys: [u32; 11] = [
                    KEY_MUSIC,
                    KEY_DJ,
                    KEY_PA,
                    KEY_CHARACTER,
                    KEY_BOARD,
                    KEY_COLLISION,
                    KEY_AMBIENT,
                    KEY_ARCADE_SFX,
                    KEY_ARCADE_SPEECH,
                    KEY_TIME,
                    UNKNOWN_NAME,
                ];
                write_name_string(c, UNKNOWN_NAME, "NOT_A_KEY");
                for i in 0..NAME_LEN {
                    let k = keys[((seed as usize) + i as usize) % keys.len()];
                    put32(c, NAMES + 4 * i, k);
                }
                put32(c, GETNAME_CTR, 0);
                put32(c, ASSIGN_CTR, 0);
                put32(c, ISEOF_CTR, 0);
                put32(c, FIND_CTR, 0);
                // Outer sections: zero, small, near and at the 25-mix limit.
                let sections = [0usize, 1, 2, 3, 5, 10, 23, 24, 25][(seed as usize / 6) % 9];
                for i in 0..FIND_LEN {
                    let v = if i < sections {
                        if (i + seed as usize) % 3 == 0 {
                            1u64 << 33 // high-only nonzero
                        } else {
                            (i + 1) as u64
                        }
                    } else {
                        0
                    };
                    put64(c, FIND_SCRIPT + 8 * i as u32, v);
                }
                // Inner key loops: 0, 1 or 2 keys per section, terminated by a normal or
                // high-only nonzero IsEOF answer.
                let mut at = 0usize;
                for s in 0..sections.min(AUD_NUM_MAX_MIXES as usize) {
                    let k = (seed as usize + s) % 3;
                    for _ in 0..k {
                        if at < ISEOF_LEN {
                            put64(c, ISEOF_SCRIPT + 8 * at as u32, 0);
                            at += 1;
                        }
                    }
                    if at < ISEOF_LEN {
                        let term = if (s + seed as usize) % 2 == 0 {
                            1u64
                        } else {
                            1u64 << 32
                        };
                        put64(c, ISEOF_SCRIPT + 8 * at as u32, term);
                        at += 1;
                    }
                }
                for i in at..ISEOF_LEN {
                    put64(c, ISEOF_SCRIPT + 8 * i as u32, 1);
                }
                set_args(c, &[THIS]);
            },
            fakes::kernel_map,
            &[],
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

    #[test]
    fn ssx_audio_system_read_playlist_names_boundary() {
        // Branches: missing file (whole-64 zero result; high-only nonzero takes the open path),
        // sections present / none / 20-name limit reached; empty and non-empty names copied at
        // `mPlayListName[count]` (count*0x14 stride), parser destroyed.
        fakes::boundary_mapped(
            ee::s07::f_00289470__generated,
            a_read_playlist_names,
            64,
            &|c, seed| {
                let mut r = base(c, seed, 0x0028_9470);
                fill(c, &mut r, THIS, 0x18c0);
                let filename = STRINGS + 0x700;
                write_name_string(c, filename, "data/config/playlist.inf");
                put32(
                    c,
                    GAME_GP.wrapping_add(GP_PLAYLIST_FILENAME as u32),
                    filename,
                );
                put32(c, FIND_CTR, 0);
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
                for i in 0..FIND_LEN {
                    if i < n_sections {
                        let slot = STRINGS + 0x20 * i as u32;
                        let s = match (i + seed as usize) % 4 {
                            0 => "",
                            1 => "A",
                            2 => "name",
                            _ => "section",
                        };
                        write_name_string(c, slot, s);
                        put64(c, FIND_SCRIPT + 8 * i as u32, slot as u64);
                    } else {
                        put64(c, FIND_SCRIPT + 8 * i as u32, 0);
                    }
                }
                set_args(c, &[THIS]);
            },
            fakes::kernel_map,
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
