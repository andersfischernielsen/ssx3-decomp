//! `ssxapp_6` (main), native (`docs/plans/single-loop.md`, cluster n24, list
//! `list-n24-main-ssxapp-6`): `SSXApp_BootLoad` (`cSSXApp_initload`), the game's one-time load.
//!
//! The `SSXApp` object, its fields, the `gp`-relative globals, the `D_00442100` texture-name table
//! and the `0x535610` BE option record stay at their guest addresses and layouts, reached
//! through the named offsets below. Calls into code that is still register-level go through
//! `call_full` by address with whole 64-bit argument lanes (same-unit calls included, so the call
//! logs match the generated body's).
//!
//! The old body's five inline `Cfg_82D0()` copies of the `0x288`-byte BE option record into its
//! guest stack frame only feed the output mode and the five volume/flag nibbles, and the record at
//! `0x535610` is always 8-aligned. The typed body reads the record's first word directly at the
//! same points (after each `cAudioInterface_bxAudio` call) and does not write the stack copies,
//! as `SSXApp_ApplyDisplayOptions` does.
//!
//! Floats: none; all values passed to callees are integer pointers, sizes, tags, handles or bit
//! fields copied through the integer lanes. Not reproduced on purpose: cycle charges, guest stack
//! frames and saved registers, stale argument lanes for callees that ignore them, event delivery
//! at the old loop back edges (the 60 Hz boundary fixture never makes an event due), and the
//! incidental `v0` of void paths (the adapter leaves the last callee result untouched). Kernel
//! services: none. No function is held out of `TYPED`.

use crate::abi::{arg64, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::input::Input;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `initOnline()` / `ssx_LoadNetModules()` (0x0022_8ee0).
const SSX_LOAD_NET_MODULES: u32 = 0x0022_8ee0;
/// `BXFILE_exists(path)` (0x0031_7f38).
const BXFILE_EXISTS: u32 = 0x0031_7f38;
/// `FILESYS_addbigsync(path, 0, 100, out)` (0x003d_ed50).
const FILESYS_ADDBIGSYNC: u32 = 0x003d_ed50;
/// `func_00256188()` / `dnas_addOverlayArchive()` (0x0025_6188).
const DNAS_ADD_OVERLAY: u32 = 0x0025_6188;
/// `EA_MemAllocNamed(size, name, flags, 0)` (0x0031_7d70).
const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
/// `cSSXScriptEngine_ctor(this)` (0x0027_7f20).
const SCRIPT_ENGINE_CTOR: u32 = 0x0027_7f20;
/// `cSSXScriptEngine_InitOnce(this)` (0x0027_8210).
const SCRIPT_ENGINE_INIT: u32 = 0x0027_8210;
/// `cSSXApp_loadInputMap(self, path)` (0x0022_6b60).
const INPUT_MAP_LOAD_FROM_FILE: u32 = 0x0022_6b60;
/// `cInput_setPad(input, pad)` (0x0024_4400).
const INPUT_SET_PAD: u32 = 0x0024_4400;
/// `cInput_setMap(input, map)` (0x0024_4408).
const INPUT_SET_MAP: u32 = 0x0024_4408;
/// `StrHash(name)` / `GetHashValue32(name)` (0x0031_7670).
const STR_HASH: u32 = 0x0031_7670;
/// `cUIFontInterface_addFontEntry(fonts, index, name, hash)` (0x0039_84b0).
const FONT_ADD_ENTRY: u32 = 0x0039_84b0;
/// `cUIFontInterface_loadFonts(fonts)` (0x0039_8568).
const FONT_LOAD_FONTS: u32 = 0x0039_8568;
/// `cBE_getBE()` (0x0014_dc80).
const BE_GET_BE: u32 = 0x0014_dc80;
/// `cBE_getInterface(be, kind)` (0x0014_dd58).
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
/// `SSXApp_ApplyDisplayOptions(self)` (0x0022_8c08).
const APPLY_DISPLAY_OPTIONS: u32 = 0x0022_8c08;
/// `SSXApp_LoadLocale(self)` (0x0022_8a78).
const LOAD_LOCALE: u32 = 0x0022_8a78;
/// `cRiderAnimBase_initAIAnimEventMap()` (0x0031_1870).
const ANIM_EVENT_MAP_INIT: u32 = 0x0031_1870;
/// `cGameAnimMap_ctor(this)` (0x0031_4d98).
const ANIM_MAP_CTOR: u32 = 0x0031_4d98;
/// `cGameAnimMap_initMap(this)` (0x0031_4dd8).
const ANIM_MAP_INIT: u32 = 0x0031_4dd8;
/// `cAnimDataBase_ctor(this)` (0x0031_1048).
const ANIM_DB_CTOR: u32 = 0x0031_1048;
/// `cAudioInterface_bxAudio()` (0x0028_b180).
const BX_AUDIO: u32 = 0x0028_b180;
/// `cSSXAudio_BEAudioModeToAudioMode(audio, mode)` (0x0028_9d08).
const AUDIO_MODE_FROM_BE: u32 = 0x0028_9d08;
/// `SSXAUDIO_Init(mode)` (0x0028_4bb0).
const SSX_AUDIO_INIT: u32 = 0x0028_4bb0;
/// `func_0031A6B8()` / `SSXApp_SetMainThreadPriority()` (0x0031_a6b8).
const SET_LOADER_PRIORITY: u32 = 0x0031_a6b8;
/// `func_00287410(audio, sfxVol)` (0x0028_7410).
const AUDIO_APPLY_SFX_VOLUME: u32 = 0x0028_7410;
/// `cSSXAudio_SetSFXVolume(audio, speechVol)` (0x0028_7488).
const AUDIO_SET_SPEECH_VOLUME: u32 = 0x0028_7488;
/// `func_00287520(audio, musicVol)` (0x0028_7520).
const AUDIO_APPLY_MUSIC_VOLUME: u32 = 0x0028_7520;
/// `cSSXAudio_SetDJSpeech(audio, use)` (0x0028_7558).
const AUDIO_SET_DJ_SPEECH: u32 = 0x0028_7558;
/// `cSSXAudio_SetArcadeSFX(audio, use)` (0x0028_75d0).
const AUDIO_SET_ARCADE_SFX: u32 = 0x0028_75d0;
/// `WORLDTRIGGERMANAGER_Init()` (0x002b_4b08).
const WORLD_TRIGGER_MANAGER_INIT: u32 = 0x002b_4b08;
/// `strcmp(track, "")` (0x0041_65a8).
const TRACK_STRCMP: u32 = 0x0041_65a8;
/// `cBXString_operator=(&D_004A4CB8, track)` / `cBXString_cBXString4` (0x0031_84e8).
const BXSTRING_ASSIGN_TRACK: u32 = 0x0031_84e8;

// --- Guest data, constants and layouts. --------------------------------------------------------

/// `lui 0x480000`: the string/global pool addressed as `0x480000 - off`.
const HI_DATA: u32 = 0x0048_0000;
/// `lui 0x4a0000`: the second string pool (`D_004A29xx`).
const HI_STR2: u32 = 0x004a_0000;
/// `lui 0x440000`: the character texture name-pointer table at `+0x2100`.
const HI_TEX: u32 = 0x0044_0000;
const TEXTURE_NAMES: u32 = HI_TEX.wrapping_add(0x2100);
const TEXTURE_COUNT: u32 = 11;

/// `D_00535610`: the `0x288`-byte BE option record; word 0 holds the output mode and volumes.
const OPTIONS: u32 = 0x0053_0000 + 0x5610;
const OPTIONS_MODE_SHIFT: u32 = 12;
const OPTIONS_MODE_MASK: u32 = 0x3;
const OPTIONS_SFX_VOLUME_MASK: u32 = 0xf;
const OPTIONS_SPEECH_VOLUME_SHIFT: u32 = 8;
const OPTIONS_MUSIC_VOLUME_SHIFT: u32 = 4;
const OPTIONS_USE_DJ_SPEECH_SHIFT: u32 = 17;
const OPTIONS_USE_ARCADE_SFX_SHIFT: u32 = 16;
const OPTIONS_FLAG_MASK: u32 = 0x1;

/// `gp`-relative globals (`gp = 0x4a30f0`).
const GP_BIG_MDLPS2: i32 = -0x728;
const GP_BIG_RWRDPS2: i32 = -0x724;
const GP_SCRIPT_ENGINE: i32 = -0x84c;
const GP_BXSTRING_TRACK: i32 = 0x1bc8;

/// SSXApp fields written or read by the load.
const SELF_BE: u32 = 0x78;
const SELF_FONTS: u32 = 0x88;
const SELF_ANIM_DB: u32 = 0x90;
const SELF_ANIM_MAP: u32 = 0x94;
const SELF_PADS: u32 = 0xa8;
const SELF_PLAYERS: u32 = 0xb0;
const SELF_INPUT_MAPS: u32 = 0xb8;
const SELF_CMDLINE_TRACK: u32 = 0xcc;
const SELF_BIG_AUDIO: u32 = 0xd4;
const SELF_BIG_MUSIC: u32 = 0xd8;
const SELF_BIG_MUSIC2: u32 = 0xdc;
const SELF_BIG_SPEECH: u32 = 0xe0;
const SELF_BIG_SCDAT: u32 = 0xe4;
const SELF_BIG_MDLPS2: u32 = 0xe8;
const SELF_BIG_TEX: u32 = 0xec;
const SELF_BIG_RWRDPS2: u32 = 0x118;

/// Mounted archive path pointers (`D_0047A8xx`) and archive names.
const STR_MUSIC: u32 = HI_DATA.wrapping_sub(0x57d8);
const STR_MUSIC2: u32 = HI_DATA.wrapping_sub(0x57c0);
const STR_AUDIO: u32 = HI_DATA.wrapping_sub(0x57a8);
const STR_SPEECH: u32 = HI_DATA.wrapping_sub(0x5790);
const STR_SCDAT: u32 = HI_DATA.wrapping_sub(0x5778);
const STR_INPUT_MAP: u32 = HI_DATA.wrapping_sub(0x5720);
const STR_INPUT2_MAP: u32 = HI_DATA.wrapping_sub(0x5708);
const STR_FEFONT_ENTRY: u32 = HI_DATA.wrapping_sub(0x56d8);
const STR_HUDFONT_ENTRY: u32 = HI_DATA.wrapping_sub(0x56c0);

/// Allocator tags and font names (`0x004a29xx`).
const TAG_SCRIPT_ENGINE: u32 = HI_DATA.wrapping_sub(0x5730);
const TAG_INPUT: u32 = HI_STR2.wrapping_add(0x29d0);
const TAG_FONT_INTERFACE: u32 = HI_DATA.wrapping_sub(0x56f0);
const STR_FEFONT_NAME: u32 = HI_STR2.wrapping_add(0x29d8);
const STR_HUDFONT_NAME: u32 = HI_STR2.wrapping_add(0x29e0);
const TAG_ANIM_MAP: u32 = HI_DATA.wrapping_sub(0x56a8);
const TAG_ANIM_DB: u32 = HI_DATA.wrapping_sub(0x5698);
const STR_EMPTY_TRACK: u32 = HI_STR2.wrapping_add(0x29e8);

/// `cUIFontInterface`: four `0xc`-byte entries after the first word, then the flag and counters.
const FONT_ENTRY_WORDS: u32 = 12;
const FONT_FLAG: u32 = 0x34;
const FONT_F38: u32 = 0x38;
const FONT_F3C: u32 = 0x3c;
const FONT_F40: u32 = 0x40;
const FONT_INTERFACE_BYTES: u32 = 0x44;
const SCRIPT_ENGINE_BYTES: u32 = 0xa50;
const ANIM_MAP_BYTES: u32 = 0x1848;
const ANIM_DB_BYTES: u32 = 0x3fc;
const INPUT_BYTES: u32 = 8;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn gp_at(gp: u32, off: i32) -> u32 {
    gp.wrapping_add(off as u32)
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// `if (BXFILE_exists(path)) FILESYS_addbigsync(path, 0, 100, out)`.
fn big_if_exists(c: &mut Cpu, path: u32, out: u32) -> R<()> {
    if call_full(c, BXFILE_EXISTS, [sx(path), 0, 0, 0, 0, 0, 0, 0])? != 0 {
        call_full(
            c,
            FILESYS_ADDBIGSYNC,
            [sx(path), 0, 0x64, sx(out), 0, 0, 0, 0],
        )?;
    }
    Ok(())
}

// --- SSXApp_BootLoad (0x002282d0). -------------------------------------------------------------

/// `void cSSXApp_initload(SSXApp* self)` (0x2282d0, `SSXApp_BootLoad`): the game's one-time load:
/// network modules, the four audio big files and the other archives, the script engine, the two
/// input maps and cInputs, the font interface, the BE options and locale, the animation data, the
/// audio volumes from the BE option record, the world triggers and the command-line track.
pub fn ssxapp_boot_load(c: &mut Cpu, this_full: u64) -> R<()> {
    let self_lo = this_full as u32;
    let gp = c.g[GP][0] as u32;

    // initOnline(): the network modules.
    call_full(c, SSX_LOAD_NET_MODULES, [this_full, 0, 0, 0, 0, 0, 0, 0])?;

    // The four audio big files (music, music2, audio, speech).
    for (path, field) in [
        (STR_MUSIC, SELF_BIG_MUSIC),
        (STR_MUSIC2, SELF_BIG_MUSIC2),
        (STR_AUDIO, SELF_BIG_AUDIO),
        (STR_SPEECH, SELF_BIG_SPEECH),
    ] {
        big_if_exists(c, path, self_lo.wrapping_add(field))?;
    }

    // dnas_addOverlayArchive(); scdat.big; mdlps2.big.
    call_full(c, DNAS_ADD_OVERLAY, [0; 8])?;
    call_full(
        c,
        FILESYS_ADDBIGSYNC,
        [
            sx(STR_SCDAT),
            0,
            0x64,
            sx(self_lo.wrapping_add(SELF_BIG_SCDAT)),
            0,
            0,
            0,
            0,
        ],
    )?;
    let mdlps2 = rd32(c, gp_at(gp, GP_BIG_MDLPS2));
    call_full(
        c,
        FILESYS_ADDBIGSYNC,
        [
            sx(mdlps2),
            0,
            0x64,
            sx(self_lo.wrapping_add(SELF_BIG_MDLPS2)),
            0,
            0,
            0,
            0,
        ],
    )?;

    // The 11 character texture archives (D_00442100[i] -> self->fEC[i]).
    for i in 0..TEXTURE_COUNT {
        let path = rd32(c, TEXTURE_NAMES.wrapping_add(4 * i));
        call_full(
            c,
            FILESYS_ADDBIGSYNC,
            [
                sx(path),
                0,
                0x64,
                sx(self_lo.wrapping_add(SELF_BIG_TEX).wrapping_add(4 * i)),
                0,
                0,
                0,
                0,
            ],
        )?;
    }

    // rwrdps2.big.
    let rwrdps2 = rd32(c, gp_at(gp, GP_BIG_RWRDPS2));
    call_full(
        c,
        FILESYS_ADDBIGSYNC,
        [
            sx(rwrdps2),
            0,
            0x64,
            sx(self_lo.wrapping_add(SELF_BIG_RWRDPS2)),
            0,
            0,
            0,
            0,
        ],
    )?;

    // ScriptEngine: allocate, construct, publish and initialise once.
    let sm_alloc = call_full(
        c,
        MEM_ALLOC_NAMED,
        [
            SCRIPT_ENGINE_BYTES as u64,
            sx(TAG_SCRIPT_ENGINE),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let script_engine = call_full(c, SCRIPT_ENGINE_CTOR, [sm_alloc, 0, 0, 0, 0, 0, 0, 0])?;
    wr32(c, gp_at(gp, GP_SCRIPT_ENGINE), script_engine as u32);
    call_full(c, SCRIPT_ENGINE_INIT, [script_engine, 0, 0, 0, 0, 0, 0, 0])?;

    // input.map and input2.map into the two input maps.
    let input_map0 = call_full(
        c,
        INPUT_MAP_LOAD_FROM_FILE,
        [this_full, sx(STR_INPUT_MAP), 0, 0, 0, 0, 0, 0],
    )?;
    wr32(c, self_lo.wrapping_add(SELF_INPUT_MAPS), input_map0 as u32);
    let input_map1 = call_full(
        c,
        INPUT_MAP_LOAD_FROM_FILE,
        [this_full, sx(STR_INPUT2_MAP), 0, 0, 0, 0, 0, 0],
    )?;
    wr32(
        c,
        self_lo.wrapping_add(SELF_INPUT_MAPS + 4),
        input_map1 as u32,
    );

    // Two cInputs (setPad, setMap) on self->fB0[j], reading the first pad and input map.
    for j in 0..2u32 {
        let input = call_full(
            c,
            MEM_ALLOC_NAMED,
            [INPUT_BYTES as u64, sx(TAG_INPUT), 0, 0, 0, 0, 0, 0],
        )?;
        if input as u32 != 0 {
            c.object::<Input>(input as u32);
        }
        let pad = rd32(c, self_lo.wrapping_add(SELF_PADS).wrapping_add(4 * j));
        let map = rd32(c, self_lo.wrapping_add(SELF_INPUT_MAPS));
        call_full(c, INPUT_SET_PAD, [input, sx(pad), 0, 0, 0, 0, 0, 0])?;
        call_full(c, INPUT_SET_MAP, [input, sx(map), 0, 0, 0, 0, 0, 0])?;
        wr32(
            c,
            self_lo.wrapping_add(SELF_PLAYERS).wrapping_add(4 * j),
            input as u32,
        );
    }

    // Font interface: allocate, zero the first word and the four 0xc-byte entries, then its
    // flag and counters.
    let fonts_full = call_full(
        c,
        MEM_ALLOC_NAMED,
        [
            FONT_INTERFACE_BYTES as u64,
            sx(TAG_FONT_INTERFACE),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let fonts = fonts_full as u32;
    wr32(c, fonts, 0);
    for k in 0..FONT_ENTRY_WORDS {
        wr32(c, fonts.wrapping_add(4 + 4 * k), 0);
    }
    wr32(c, self_lo.wrapping_add(SELF_FONTS), fonts);
    c.sb(fonts.wrapping_add(FONT_FLAG), 0);
    wr32(c, fonts.wrapping_add(FONT_F38), 0);
    wr32(c, fonts.wrapping_add(FONT_F3C), 0);
    wr32(c, fonts.wrapping_add(FONT_F40), 0);

    // The two font entries and loadFonts.
    let fefont_hash = call_full(c, STR_HASH, [sx(STR_FEFONT_NAME), 0, 0, 0, 0, 0, 0, 0])?;
    let fonts_now = rd32(c, self_lo.wrapping_add(SELF_FONTS));
    call_full(
        c,
        FONT_ADD_ENTRY,
        [
            sx(fonts_now),
            0,
            sx(STR_FEFONT_ENTRY),
            fefont_hash,
            0,
            0,
            0,
            0,
        ],
    )?;
    let hudfont_hash = call_full(c, STR_HASH, [sx(STR_HUDFONT_NAME), 0, 0, 0, 0, 0, 0, 0])?;
    let fonts_now = rd32(c, self_lo.wrapping_add(SELF_FONTS));
    call_full(
        c,
        FONT_ADD_ENTRY,
        [
            sx(fonts_now),
            1,
            sx(STR_HUDFONT_ENTRY),
            hudfont_hash,
            0,
            0,
            0,
            0,
        ],
    )?;
    let fonts_now = rd32(c, self_lo.wrapping_add(SELF_FONTS));
    call_full(c, FONT_LOAD_FONTS, [sx(fonts_now), 0, 0, 0, 0, 0, 0, 0])?;

    // The BE object, display options, locale, animation data.
    let be = call_full(c, BE_GET_BE, [0; 8])?;
    wr32(c, self_lo.wrapping_add(SELF_BE), be as u32);
    call_full(c, APPLY_DISPLAY_OPTIONS, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, LOAD_LOCALE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, ANIM_EVENT_MAP_INIT, [0; 8])?;

    let anim_map_alloc = call_full(
        c,
        MEM_ALLOC_NAMED,
        [ANIM_MAP_BYTES as u64, sx(TAG_ANIM_MAP), 0, 0, 0, 0, 0, 0],
    )?;
    let anim_map = call_full(c, ANIM_MAP_CTOR, [anim_map_alloc, 0, 0, 0, 0, 0, 0, 0])?;
    wr32(c, self_lo.wrapping_add(SELF_ANIM_MAP), anim_map as u32);
    call_full(c, ANIM_MAP_INIT, [anim_map, 0, 0, 0, 0, 0, 0, 0])?;
    let anim_db_alloc = call_full(
        c,
        MEM_ALLOC_NAMED,
        [ANIM_DB_BYTES as u64, sx(TAG_ANIM_DB), 0, 0, 0, 0, 0, 0],
    )?;
    let anim_db = call_full(c, ANIM_DB_CTOR, [anim_db_alloc, 0, 0, 0, 0, 0, 0, 0])?;
    wr32(c, self_lo.wrapping_add(SELF_ANIM_DB), anim_db as u32);

    let be = call_full(c, BE_GET_BE, [0; 8])?;
    call_full(c, BE_GET_INTERFACE, [be, 4, 0, 0, 0, 0, 0, 0])?;

    // Audio: SSXAUDIO_Init with the saved output mode, then the saved volumes. Each Cfg_82D0()
    // copy reads the option record after the preceding bxAudio call (the typed body reads the
    // record's first word directly at that point instead of copying the 0x288 bytes to the stack).
    let audio = call_full(c, BX_AUDIO, [0; 8])?;
    let options = rd32(c, OPTIONS);
    let mode = (options >> OPTIONS_MODE_SHIFT) & OPTIONS_MODE_MASK;
    let converted = call_full(c, AUDIO_MODE_FROM_BE, [audio, sx(mode), 0, 0, 0, 0, 0, 0])?;
    call_full(c, SSX_AUDIO_INIT, [converted, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, SET_LOADER_PRIORITY, [0; 8])?;

    let audio = call_full(c, BX_AUDIO, [0; 8])?;
    let options = rd32(c, OPTIONS);
    let sfx_volume = options & OPTIONS_SFX_VOLUME_MASK;
    call_full(
        c,
        AUDIO_APPLY_SFX_VOLUME,
        [audio, sfx_volume as u64, 0, 0, 0, 0, 0, 0],
    )?;

    let audio = call_full(c, BX_AUDIO, [0; 8])?;
    let options = rd32(c, OPTIONS);
    let speech_volume = (options >> OPTIONS_SPEECH_VOLUME_SHIFT) & OPTIONS_SFX_VOLUME_MASK;
    call_full(
        c,
        AUDIO_SET_SPEECH_VOLUME,
        [audio, speech_volume as u64, 0, 0, 0, 0, 0, 0],
    )?;

    let audio = call_full(c, BX_AUDIO, [0; 8])?;
    let options = rd32(c, OPTIONS);
    let music_volume = (options >> OPTIONS_MUSIC_VOLUME_SHIFT) & OPTIONS_SFX_VOLUME_MASK;
    call_full(
        c,
        AUDIO_APPLY_MUSIC_VOLUME,
        [audio, music_volume as u64, 0, 0, 0, 0, 0, 0],
    )?;

    let audio = call_full(c, BX_AUDIO, [0; 8])?;
    let options = rd32(c, OPTIONS);
    let use_dj_speech = (options >> OPTIONS_USE_DJ_SPEECH_SHIFT) & OPTIONS_FLAG_MASK;
    call_full(
        c,
        AUDIO_SET_DJ_SPEECH,
        [audio, use_dj_speech as u64, 0, 0, 0, 0, 0, 0],
    )?;

    let audio = call_full(c, BX_AUDIO, [0; 8])?;
    let options = rd32(c, OPTIONS);
    let use_arcade_sfx = (options >> OPTIONS_USE_ARCADE_SFX_SHIFT) & OPTIONS_FLAG_MASK;
    call_full(
        c,
        AUDIO_SET_ARCADE_SFX,
        [audio, use_arcade_sfx as u64, 0, 0, 0, 0, 0, 0],
    )?;

    // WORLDTRIGGERMANAGER_Init, then the command-line track.
    call_full(c, WORLD_TRIGGER_MANAGER_INIT, [0; 8])?;
    let track = rd32(c, self_lo.wrapping_add(SELF_CMDLINE_TRACK));
    let differs = call_full(
        c,
        TRACK_STRCMP,
        [sx(track), sx(STR_EMPTY_TRACK), 0, 0, 0, 0, 0, 0],
    )?;
    if differs != 0 {
        let be = call_full(c, BE_GET_BE, [0; 8])?;
        call_full(c, BE_GET_INTERFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
        let track = rd32(c, self_lo.wrapping_add(SELF_CMDLINE_TRACK));
        let bxstring = gp_at(gp, GP_BXSTRING_TRACK);
        call_full(
            c,
            BXSTRING_ASSIGN_TRACK,
            [sx(bxstring), sx(track), 0, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_ssxapp_boot_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssxapp_boot_load(c, arg64(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(0x0022_82d0, a_ssxapp_boot_load, "SSXApp_BootLoad")];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, GP, RA, V0};

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row `ssxapp_6`).
    const GATE: u32 = DATA + 0x3610;
    const MAGIC: u32 = 0x5e24_0032;

    /// This module's private fixture range: `DATA + 0x134_0000 .. DATA + 0x138_0000`.
    const F: u32 = DATA + 0x134_0000;
    const RESULT: u32 = F;
    const FINAL_PC: u32 = F + 0x100;
    const CTRL: u32 = F + 0x200;
    const CTRL_EXISTS_MASK: u32 = CTRL + 0x00;
    const CTRL_EXISTS_COUNT: u32 = CTRL + 0x04;
    const CTRL_STRCMP: u32 = CTRL + 0x08;
    const CTRL_AUDIO_COUNT: u32 = CTRL + 0x0c;
    const CTRL_SEED: u32 = CTRL + 0x10;
    const SELF: u32 = F + 0x1000;
    const ENTRY: u32 = 0x0022_82d0;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    // --- Gated fake callees. ------------------------------------------------------------------

    macro_rules! gated_fake {
        ($name:ident, $target:expr, $shard:ident, $generated:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::$shard::$generated);
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $target, ra);
            }
        };
    }

    gated_fake!(
        fake_ssx_load_net_modules,
        SSX_LOAD_NET_MODULES,
        s05,
        f_00228ee0__generated
    );
    gated_fake!(
        fake_filesys_addbigsync,
        FILESYS_ADDBIGSYNC,
        s14,
        f_003ded50__generated
    );
    gated_fake!(
        fake_dnas_add_overlay,
        DNAS_ADD_OVERLAY,
        s06,
        f_00256188__generated
    );
    gated_fake!(
        fake_mem_alloc_named,
        MEM_ALLOC_NAMED,
        s10,
        f_00317d70__generated
    );
    gated_fake!(
        fake_script_engine_ctor,
        SCRIPT_ENGINE_CTOR,
        s07,
        f_00277f20__generated
    );
    gated_fake!(
        fake_script_engine_init,
        SCRIPT_ENGINE_INIT,
        s07,
        f_00278210__generated
    );
    gated_fake!(
        fake_input_map_load,
        INPUT_MAP_LOAD_FROM_FILE,
        s05,
        f_00226b60__generated
    );
    gated_fake!(
        fake_input_set_pad,
        INPUT_SET_PAD,
        s06,
        f_00244400__generated
    );
    gated_fake!(
        fake_input_set_map,
        INPUT_SET_MAP,
        s06,
        f_00244408__generated
    );
    gated_fake!(fake_str_hash, STR_HASH, s10, f_00317670__generated);
    gated_fake!(
        fake_font_add_entry,
        FONT_ADD_ENTRY,
        s13,
        f_003984b0__generated
    );
    gated_fake!(
        fake_font_load_fonts,
        FONT_LOAD_FONTS,
        s13,
        f_00398568__generated
    );
    gated_fake!(fake_be_get_be, BE_GET_BE, s01, f_0014dc80__generated);
    gated_fake!(
        fake_be_get_interface,
        BE_GET_INTERFACE,
        s01,
        f_0014dd58__generated
    );
    gated_fake!(
        fake_apply_display_options,
        APPLY_DISPLAY_OPTIONS,
        s05,
        f_00228c08__generated
    );
    gated_fake!(fake_load_locale, LOAD_LOCALE, s05, f_00228a78__generated);
    gated_fake!(
        fake_anim_event_map_init,
        ANIM_EVENT_MAP_INIT,
        s10,
        f_00311870__generated
    );
    gated_fake!(
        fake_anim_map_ctor,
        ANIM_MAP_CTOR,
        s10,
        f_00314d98__generated
    );
    gated_fake!(
        fake_anim_map_init,
        ANIM_MAP_INIT,
        s10,
        f_00314dd8__generated
    );
    gated_fake!(fake_anim_db_ctor, ANIM_DB_CTOR, s10, f_00311048__generated);
    gated_fake!(
        fake_audio_mode,
        AUDIO_MODE_FROM_BE,
        s07,
        f_00289d08__generated
    );
    gated_fake!(fake_audio_init, SSX_AUDIO_INIT, s07, f_00284bb0__generated);
    gated_fake!(
        fake_loader_priority,
        SET_LOADER_PRIORITY,
        s10,
        f_0031a6b8__generated
    );
    gated_fake!(
        fake_audio_sfx_volume,
        AUDIO_APPLY_SFX_VOLUME,
        s07,
        f_00287410__generated
    );
    gated_fake!(
        fake_audio_speech_volume,
        AUDIO_SET_SPEECH_VOLUME,
        s07,
        f_00287488__generated
    );
    gated_fake!(
        fake_audio_music_volume,
        AUDIO_APPLY_MUSIC_VOLUME,
        s07,
        f_00287520__generated
    );
    gated_fake!(
        fake_audio_dj_speech,
        AUDIO_SET_DJ_SPEECH,
        s07,
        f_00287558__generated
    );
    gated_fake!(
        fake_audio_arcade_sfx,
        AUDIO_SET_ARCADE_SFX,
        s07,
        f_002875d0__generated
    );
    gated_fake!(
        fake_world_trigger_init,
        WORLD_TRIGGER_MANAGER_INIT,
        s08,
        f_002b4b08__generated
    );
    gated_fake!(
        fake_bxstring_assign_track,
        BXSTRING_ASSIGN_TRACK,
        s10,
        f_003184e8__generated
    );

    /// `BXFILE_exists`: answers the next bit of the fixture mask (so each of the four audio big
    /// files can exist or not), logging the call first.
    fn fake_bxfile_exists(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_bxfile_exists),
                ssx3_ee::s10::f_00317f38__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, BXFILE_EXISTS, ra);
        if c.pc == ra {
            let n = c.bus.read32(CTRL_EXISTS_COUNT);
            c.bus.write32(CTRL_EXISTS_COUNT, n + 1);
            let mask = c.bus.read32(CTRL_EXISTS_MASK);
            c.g[V0][0] = ((mask >> (n & 31)) & 1) as u64;
        }
    }

    /// `cAudioInterface_bxAudio`: answers a deterministic pointer and updates the option record's
    /// first word after every call, so each `Cfg_82D0()` read must happen after its own call.
    fn fake_bx_audio(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_bx_audio),
                ssx3_ee::s07::f_0028b180__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, BX_AUDIO, ra);
        if c.pc == ra {
            let n = c.bus.read32(CTRL_AUDIO_COUNT);
            c.bus.write32(CTRL_AUDIO_COUNT, n + 1);
            let seed = c.bus.read32(CTRL_SEED) as u64;
            let word = fakes::mix((n as u64) << 32 ^ seed) as u32;
            c.bus.write32(OPTIONS, word);
            c.g[V0][0] =
                0x0080_0000 + ((fakes::mix(n as u64 ^ seed << 16) as u32) & 0x3fff0) as u64;
        }
    }

    /// `strcmp(track, "")`: answers 0 (same) or 1 (different) from the fixture control, logging
    /// the call first.
    fn fake_track_strcmp(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_track_strcmp),
                ssx3_ee::s15::f_004165a8__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, TRACK_STRCMP, ra);
        if c.pc == ra {
            c.g[V0][0] = (c.bus.read32(CTRL_STRCMP) != 0) as u64;
        }
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_00228EE0),
                fake_ssx_load_net_modules,
                prev_cell(fake_ssx_load_net_modules),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317F38),
                fake_bxfile_exists,
                prev_cell(fake_bxfile_exists),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003DED50),
                fake_filesys_addbigsync,
                prev_cell(fake_filesys_addbigsync),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00256188),
                fake_dnas_add_overlay,
                prev_cell(fake_dnas_add_overlay),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
                fake_mem_alloc_named,
                prev_cell(fake_mem_alloc_named),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00277F20),
                fake_script_engine_ctor,
                prev_cell(fake_script_engine_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00278210),
                fake_script_engine_init,
                prev_cell(fake_script_engine_init),
            );
            hook(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_00226B60),
                fake_input_map_load,
                prev_cell(fake_input_map_load),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00244400),
                fake_input_set_pad,
                prev_cell(fake_input_set_pad),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00244408),
                fake_input_set_map,
                prev_cell(fake_input_set_map),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317670),
                fake_str_hash,
                prev_cell(fake_str_hash),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003984B0),
                fake_font_add_entry,
                prev_cell(fake_font_add_entry),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00398568),
                fake_font_load_fonts,
                prev_cell(fake_font_load_fonts),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DC80),
                fake_be_get_be,
                prev_cell(fake_be_get_be),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DD58),
                fake_be_get_interface,
                prev_cell(fake_be_get_interface),
            );
            hook(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_00228C08),
                fake_apply_display_options,
                prev_cell(fake_apply_display_options),
            );
            hook(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_00228A78),
                fake_load_locale,
                prev_cell(fake_load_locale),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00311870),
                fake_anim_event_map_init,
                prev_cell(fake_anim_event_map_init),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00314D98),
                fake_anim_map_ctor,
                prev_cell(fake_anim_map_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00314DD8),
                fake_anim_map_init,
                prev_cell(fake_anim_map_init),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00311048),
                fake_anim_db_ctor,
                prev_cell(fake_anim_db_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_0028B180),
                fake_bx_audio,
                prev_cell(fake_bx_audio),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00289D08),
                fake_audio_mode,
                prev_cell(fake_audio_mode),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00284BB0),
                fake_audio_init,
                prev_cell(fake_audio_init),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0031A6B8),
                fake_loader_priority,
                prev_cell(fake_loader_priority),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00287410),
                fake_audio_sfx_volume,
                prev_cell(fake_audio_sfx_volume),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00287488),
                fake_audio_speech_volume,
                prev_cell(fake_audio_speech_volume),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00287520),
                fake_audio_music_volume,
                prev_cell(fake_audio_music_volume),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00287558),
                fake_audio_dj_speech,
                prev_cell(fake_audio_dj_speech),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_002875D0),
                fake_audio_arcade_sfx,
                prev_cell(fake_audio_arcade_sfx),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B4B08),
                fake_world_trigger_init,
                prev_cell(fake_world_trigger_init),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004165A8),
                fake_track_strcmp,
                prev_cell(fake_track_strcmp),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_003184E8),
                fake_bxstring_assign_track,
                prev_cell(fake_bxstring_assign_track),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
        c.pc = ENTRY;
        c.g[GP][0] = GAME_GP as u64;
        put64(c, RESULT, 0);
        put32(c, FINAL_PC, 0);
        arm(c);
        r
    }

    fn old(c: &mut Cpu) {
        ssx3_ee::s05::f_002282d0__generated(c);
        let v = c.g[V0][0];
        put64(c, RESULT, v);
        put32(c, FINAL_PC, c.pc);
    }

    fn new(c: &mut Cpu) {
        a_ssxapp_boot_load(c);
        let v = c.g[V0][0];
        put64(c, RESULT, v);
        put32(c, FINAL_PC, c.pc);
    }

    /// The fixture:
    /// - the four `BXFILE_exists` bits cover all 16 find/absent combinations over the seeds (each
    ///   present file calls `FILESYS_addbigsync` with its `self` field; each absent one skips it);
    /// - `strcmp` returns both 0 (same track: no BE/cBXString calls) and 1 (different track: the
    ///   whole BE interface and cBXString chain runs);
    /// - `bxAudio` rewrites the option record's first word on every call, so each of the six
    ///   mode/volume reads sees a different word and must follow its call; every nibble, the
    ///   two flag bits and all output modes vary;
    /// - the 11 texture mounts, 2 input bindings, font zeroing and both font entries run;
    /// - noncanonical upper self bits and high-bit pointers exercise whole 64-bit lanes.
    /// Not reached: callee unwinds (`fake_det` always returns to `ra`), event back-edge delivery
    /// (no event is due in the 60 Hz boundary fixture), the old unaligned `Cfg_82D0()` copy branch
    /// (`0x535610` is 8-aligned), and the old resume entries (adapter runs at the function entry).
    fn setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed);
        c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;

        // Fixture controls and real live state.
        put32(c, CTRL_EXISTS_MASK, (seed >> 1) & 0xf);
        put32(c, CTRL_EXISTS_COUNT, 0);
        put32(c, CTRL_STRCMP, (seed >> 5) & 1);
        put32(c, CTRL_AUDIO_COUNT, 0);
        put32(c, CTRL_SEED, r.next_u32());

        fill(c, &mut r, SELF, 0x120 / 4);
        fill(c, &mut r, TEXTURE_NAMES, TEXTURE_COUNT);
        fill(c, &mut r, OPTIONS, 0x288 / 4);
        put32(c, OPTIONS, r.next_u32());

        let gp = GAME_GP;
        put32(
            c,
            gp_at(gp, GP_BIG_MDLPS2),
            F + 0x10000 + (r.next_u32() & 0x3c),
        );
        put32(
            c,
            gp_at(gp, GP_BIG_RWRDPS2),
            F + 0x10100 + (r.next_u32() & 0x3c),
        );
        put32(c, gp_at(gp, GP_SCRIPT_ENGINE), r.next_u32());
        put32(c, gp_at(gp, GP_BXSTRING_TRACK), r.next_u32());
        put32(
            c,
            SELF.wrapping_add(SELF_CMDLINE_TRACK),
            if seed & 1 == 0 {
                F + 0x10200
            } else {
                0x8000_0400
            },
        );
        put32(c, SELF.wrapping_add(SELF_PADS), F + 0x10300);
        put32(c, SELF.wrapping_add(SELF_PADS + 4), F + 0x10340);
    }

    #[test]
    fn ssxapp_boot_load_boundary() {
        fakes::boundary(old, new, 96, &|c, seed| setup(c, seed));
    }

    fakes::child_callees! {
        boot_callees:
        (0x0022_6b60, s05, OVERRIDE_00226B60, f_00226b60),
        (0x0022_8a78, s05, OVERRIDE_00228A78, f_00228a78),
        (0x0022_8c08, s05, OVERRIDE_00228C08, f_00228c08),
        (0x0022_8ee0, s05, OVERRIDE_00228EE0, f_00228ee0),
        // `BXFILE_exists`: bit n of the control word answers call n.
        (0x0031_7f38, s10, OVERRIDE_00317F38, f_00317f38 => |c| {
            let ra = c.g[RA][0] as u32;
            let n = c.bus.read32(CTRL_EXISTS_COUNT);
            put32(c, CTRL_EXISTS_COUNT, n + 1);
            fakes::fake_call(c, 0x0031_7f38);
            if c.pc == ra {
                c.g[V0][0] = (c.bus.read32(CTRL_EXISTS_MASK) >> (n & 31) & 1) as u64;
            }
        }),
        // `strcmp`: 0 (same track) or 1.
        (0x0041_65a8, s15, OVERRIDE_004165A8, f_004165a8 => |c| {
            let ra = c.g[RA][0] as u32;
            fakes::fake_call(c, 0x0041_65a8);
            if c.pc == ra {
                c.g[V0][0] = c.bus.read32(CTRL_STRCMP) as u64;
            }
        }),
    }

    /// Which of the four big files exist, the same track or another, random volumes and modes in
    /// the option snapshot. In the even seeds a call unwinds, each of them in turn.
    #[test]
    fn ssxapp_boot_load_unwinds() {
        fakes::in_child(module_path!(), "ssxapp_boot_load_unwinds", || {
            fakes::boundary_unwinding(old, new, 160, &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x22_82d0, 0);
                if seed % 2 == 0 {
                    put32(c, fakes::LOG_UNWIND_AT, seed / 2);
                }
                boot_callees();
                c.pc = ENTRY;
                let (this, track) = (DATA + 0x1000, DATA + 0x2000);
                c.g[A0][0] = this as u64;
                put32(c, CTRL_EXISTS_MASK, r.next_u32());
                put32(c, CTRL_EXISTS_COUNT, 0);
                put32(c, CTRL_STRCMP, (r.next_u32() & 1) | (seed & 1));
                put32(c, this + 0xcc, track);
                put32(c, this + 0xb8, r.next_u32());
                for off in [GP_BIG_MDLPS2, GP_BIG_RWRDPS2] {
                    put32(c, gp_at(GAME_GP, off), r.next_u32());
                }
                fill(c, &mut r, OPTIONS, 0x288 / 4);
            });
        });
    }
}
