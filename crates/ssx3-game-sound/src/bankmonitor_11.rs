//! `bankmonitor_11` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-bankmonitor-11`):
//! `MusicPlayer_ctor` (0x002b28c0, `cMusicSys_cMusicSys`).
//!
//! The music system stays in guest RAM at its address and layout because other areas are still
//! register-level; its fields are accessed through the named offsets below. Calls to every other
//! function stay `gcall`s by address so the call logs match the generated body's.
//!
//! Held out of `TYPED` under Rule 4 (`docs/porting/native-brief.md`): the constructor owns the
//! legacy `FileParser` (`IniParser`) object on its private guest stack at frame `sp - 0x940`:
//!
//! - parser object at `frame + 0x60` (0x810 bytes): `IniParser_ctor` constructs it, the parser
//!   methods mutate it, the typed code copies its `base` word (`+4`) to its `cursor` word (`+8`)
//!   twice and lends the parser pointer to `FindSection`/`ReadToken`/`GetString`/`GetInt`/
//!   `GetFloat`/`AtSectionEnd`/`NextSection`/`dtor` across the whole function;
//! - string scratch buffer at `frame + 0x870` (0x20 bytes): `IniParser_GetString` writes the
//!   path/key value there and the typed code passes it on to `strcpy` in the same loop body;
//! - out-records at `frame + 0x890` (`int` ADDTOFE), `+0x894` (`int` CATEGORY), `+0x898`
//!   (`int` BeatsPerMeasure .. SONGBIG) and `+0x89c` (`float` BPM): legacy `IniParser_GetInt`/
//!   `GetFloat` write them and typed code reads them back to update the music system/song config.
//!
//! The stack copies of the sound-system and bank-manager vtables (`frame + 0x00..0x58`) that the
//! not-in-charge path fills from `.rodata` (0x483928/0x483948) and stores in the bases are the
//! accepted stack-vtable bridge. The legacy `cMusicSys`/`cSongConfiguration` fields stay in
//! guest RAM at their offsets because other code still reads them.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the parser/out-record scratch above), register leftovers for ignored argument lanes, and
//! FPU residue (`f0` from the BPM bit copy; the 32-bit float is copied verbatim, no FPU
//! arithmetic runs). Kernel services: none.

use crate::abi::arg64;
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use crate::events::back_edge_unwinds;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SOUNDSYS_CTOR: u32 = 0x002a_de88;
const BANK_MANAGER_CTOR: u32 = 0x0028_b9b8;
const STREAM_SYS_CTOR: u32 = 0x002a_a490;
const INI_CTOR: u32 = 0x002a_77f8;
const INI_FIND_SECTION: u32 = 0x002a_7bf8;
const INI_READ_TOKEN: u32 = 0x002a_7da0;
const INI_GET_STRING: u32 = 0x002a_7ff8;
const INI_AT_SECTION_END: u32 = 0x002a_7f90;
const INI_GET_INT: u32 = 0x002a_80d8;
const INI_GET_FLOAT: u32 = 0x002a_8070;
const INI_NEXT_SECTION: u32 = 0x002a_7b08;
const INI_DTOR: u32 = 0x002a_7890;
const SONG_CONFIG_CTOR: u32 = 0x002b_1a98;
const OPERATOR_NEW: u32 = 0x0031_7e30;
const C_MEMMAN_ALLOC: u32 = 0x0031_7d70;
const STRCPY: u32 = 0x0041_66f4;
const STRCASECMP: u32 = 0x0041_aa88;

// --- Guest data and offsets. -------------------------------------------------------------------

const FRAME_SIZE: u32 = 0x940;
const PARSER_OFFSET: u32 = 0x60;
const BUF_OFFSET: u32 = 0x870;
const OUT_ADDTOFE: u32 = 0x890;
const OUT_CATEGORY: u32 = 0x894;
const OUT_INT: u32 = 0x898;
const OUT_FLOAT: u32 = 0x89c;

/// `cMusicSys` fields (`include/sound/musicsys.h`).
const MUSIC_SONG_CONFIG: u32 = 0x4;
const MUSIC_BASE_PATH: u32 = 0x104;
const MUSIC_SONG_NAME: u32 = 0x124;
const MUSIC_SONG_NAME_STRIDE: u32 = 11;
const MUSIC_NUM_SONGS: u32 = 0x3e4;
const MUSIC_NUM_ACTIVE_SONGS: u32 = 0x3e8;
const MUSIC_NUM_FE_SONGS: u32 = 0x3ec;
const MUSIC_CURRENT_SONG: u32 = 0x3f0;
const MUSIC_ACTIVE_MAP: u32 = 0x3f8;
const MUSIC_SONG_INSTANCE: u32 = 0x408;
const MUSIC_SONG_PLAYING: u32 = 0x418;
const MUSIC_CATEGORY: u32 = 0x420;
const MUSIC_CATEGORY_COUNT: u32 = 0x920;
const MUSIC_DISPLAY_NAME: u32 = 0x934;
const MUSIC_DISPLAY_ARTIST: u32 = 0x2234;
const MUSIC_DISPLAY_ALBUM: u32 = 0x3b34;
const MUSIC_DISPLAY_STRIDE: u32 = 100;
const MUSIC_MPF_FILE: u32 = 0x5434;
const MUSIC_MPF_HANDLE: u32 = 0x5438;
const MUSIC_SHORTCUT: u32 = 0x543c;
const MUSIC_VPTR: u32 = 0x5440;
const MUSIC_SOUNDSYS: u32 = 0x5448;
const MUSIC_BANKMANAGER: u32 = 0x5450;
const MUSIC_SOUNDSYS_SLOT: u32 = 0x5628;
const MUSIC_STREAMSYS: u32 = 0x5f20;

/// `cSongConfiguration` fields (`include/sound/songinstance.h`).
const SONG_PATH_DATA: u32 = 0x00;
const SONG_MUS_DATA: u32 = 0x20;
const SONG_NUM_BANK_DATA: u32 = 0x40;
const SONG_BANK_DATA: u32 = 0x44;
const SONG_BEATS_PER_MEASURE: u32 = 0x64;
const SONG_MEASURES_PER_BAR: u32 = 0x68;
const SONG_PHRASES_PER_BANK: u32 = 0x6c;
const SONG_BEATS_PER_PHRASE: u32 = 0x70;
const SONG_PHRASE_ALIGN: u32 = 0x74;
const SONG_DELAY_COUNT: u32 = 0x78;
const SONG_DELAY_FEEDBACK: u32 = 0x7c;
const SONG_DELAY_TIME: u32 = 0x80;
const SONG_DELAY_LEVEL: u32 = 0x84;
const SONG_PATHLEVEL: u32 = 0x88;
const SONG_ASYNCELEVEL: u32 = 0x8c;
const SONG_BPM: u32 = 0x90;
const SONG_DUCK_TO_LOOPS: u32 = 0x94;
const SONG_SED_VALUE: u32 = 0x98;
const SONG_LOW_PASS: u32 = 0x9c;
const SONG_PREVIEW: u32 = 0xa0;
const SONG_SONG_BIG: u32 = 0xa4;
const SONG_CONFIG_SIZE: u32 = 0xac;

/// `gMusicSys` (`gp + 0x6fc`) and the music.inf path pointer (`gp + 0x6f8`).
const GP_MUSIC_INF_PATH: u32 = 0x6f8;
const GP_MUSIC_SYS: u32 = 0x6fc;

/// `.rodata` vtables and the constants the constructor stores in them.
const VTABLE_SOUNDSYS: u32 = 0x0048_3928;
const VTABLE_BANKMANAGER: u32 = 0x0048_3948;
const VTABLE_MONITOR: u32 = 0x0048_3b48;
const VTABLE_MUSICSYS: u32 = 0x0048_38f8;
const MPF_ALLOC_TAG: u32 = 0x0048_3448;
const SONG_CONFIG_TAG: u32 = 0x0048_3458;
const EMPTY_STRING: u32 = 0x004a_35a8;

/// Music ini section/key strings (`.rodata`/`.sdata`).
const STR_GLOBAL: u32 = 0x004a_3570;
const STR_BASEPATH: u32 = 0x0048_28c0;
const STR_TITLE: u32 = 0x004a_37f0;
const STR_ARTIST: u32 = 0x004a_37f8;
const STR_ALBUM: u32 = 0x004a_3800;
const STR_ADDTOFE: u32 = 0x004a_3808;
const STR_CATEGORY: u32 = 0x0048_3470;
const STR_PATHDATA: u32 = 0x0048_3480;
const STR_MUSDATA: u32 = 0x004a_3810;
const STR_LOOPDATA: u32 = 0x0048_3490;
const STR_BEATS_PER_MEASURE: u32 = 0x0048_34a0;
const STR_MEASURES_PER_BAR: u32 = 0x0048_34b0;
const STR_PHRASES_PER_BANK: u32 = 0x0048_34c0;
const STR_BEATS_PER_PHRASE: u32 = 0x0048_34d0;
const STR_PHRASE_ALIGN: u32 = 0x0048_34e0;
const STR_DELAY_COUNT: u32 = 0x0048_34f0;
const STR_DELAY_FEEDBACK: u32 = 0x0048_3500;
const STR_DELAY_TIME: u32 = 0x0048_3510;
const STR_DELAY_LEVEL: u32 = 0x0048_3520;
const STR_PATHLEVEL: u32 = 0x0048_3530;
const STR_ASYNCELEVEL: u32 = 0x0048_3540;
const STR_BPM: u32 = 0x004a_3818;
const STR_SEDVALUE: u32 = 0x0048_3550;
const STR_LOWPASS: u32 = 0x004a_3820;
const STR_DUCKTOLOOPS: u32 = 0x0048_3560;
const STR_PREVIEW: u32 = 0x004a_3828;
const STR_SONGBIG: u32 = 0x004a_3830;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn rd32s(c: &mut Cpu, a: u32) -> i32 {
    c.lw(a) as i32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn gp(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

/// Sign-extend a 32-bit pointer/word into a 64-bit register, as a `lw`/`addiu` result.
#[inline]
fn ptx(v: u32) -> u64 {
    sx(v)
}

/// Call a guest function with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`).
fn gcall_full(c: &mut Cpu, f: u32, a: &[u64]) -> R<u32> {
    for i in 0..4 {
        c.g[A0 + i][0] = a.get(i).copied().unwrap_or(0);
    }
    for i in 0..4 {
        c.g[T0 + i][0] = a.get(4 + i).copied().unwrap_or(0);
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0] as u32)
}

/// Run `f` with the old constructor's scratch frame below `sp`; restore `sp` on success.
fn with_frame<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let frame = (stack as u32).wrapping_sub(size);
    c.g[SP][0] = sx(frame);
    let r = f(c, frame);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

/// Dispatcher-shaped loop back edge: deliver a due event at `head`, unwinding when asked.
#[inline]
fn back_edge(c: &mut Cpu, head: u32) -> R<()> {
    if back_edge_unwinds(c, head) {
        Err(Unwound)
    } else {
        Ok(())
    }
}

fn song_config(c: &mut Cpu, this: u32) -> u32 {
    let n = rd32(c, this.wrapping_add(MUSIC_NUM_SONGS));
    let slot = this
        .wrapping_add(MUSIC_SONG_CONFIG)
        .wrapping_add(n.wrapping_mul(4));
    rd32(c, slot)
}

fn display_dest(c: &mut Cpu, this: u32, field: u32) -> u32 {
    let n = rd32(c, this.wrapping_add(MUSIC_NUM_SONGS));
    this.wrapping_add(field)
        .wrapping_add(n.wrapping_mul(MUSIC_DISPLAY_STRIDE))
}

fn set_config_int_from_parser(
    c: &mut Cpu,
    parser: u32,
    key: u32,
    out: u32,
    this: u32,
    field: u32,
) -> R<()> {
    gcall(c, INI_GET_INT, [parser, key, out])?;
    let value = rd32(c, out);
    let cfg = song_config(c, this);
    wr32(c, cfg.wrapping_add(field), value);
    Ok(())
}

/// `cMusicSys* cMusicSys_cMusicSys(cMusicSys* self, int inchrg, int maxBanks, int maxStreams,
/// int heap)` (0x002b28c0): when in charge, builds the sound-system/bank-manager/stream-system
/// virtual bases; installs the compatible vtables (stack copies when not in charge); clears the
/// counts, categories and display strings, allocates the MPF buffer, points `gMusicSys` at self;
/// then parses the music ini (`GLOBAL/BASEPATH` and up to 64 song sections with all their
/// configuration keys) and destroys the parser. Returns `self`.
///
/// Held out of `TYPED` under Rule 4: the legacy parser object, its string buffer and its
/// int/float out-records live on the private guest stack (see the module comment).
pub fn music_player_ctor(
    c: &mut Cpu,
    this: u32,
    in_charge: u64,
    max_banks: u64,
    max_streams: u64,
    heap: u64,
) -> R<()> {
    with_frame(c, FRAME_SIZE, |c, frame| -> R<()> {
        // 0x002b28c0 / 0x002b2904: the in-charge construction of the virtual bases.
        if in_charge != 0 {
            let vb = this.wrapping_add(MUSIC_SOUNDSYS);
            let stream_base = this.wrapping_add(MUSIC_STREAMSYS);
            let bank_base = this.wrapping_add(MUSIC_BANKMANAGER);
            wr32(c, stream_base, bank_base);
            wr32(c, this, stream_base);
            wr32(c, this.wrapping_add(MUSIC_SOUNDSYS_SLOT), vb);
            gcall_full(c, SOUNDSYS_CTOR, &[ptx(vb), heap])?;
            let bm = rd32(c, this.wrapping_add(MUSIC_STREAMSYS));
            gcall_full(c, BANK_MANAGER_CTOR, &[ptx(bm), 0, max_banks, heap])?;
            let ss = rd32(c, this);
            gcall_full(
                c,
                STREAM_SYS_CTOR,
                &[ptx(ss), 0, max_banks, max_streams, heap],
            )?;
        }

        // 0x002b2954: the fixed the vptrs of the sound-system and bank-manager bases.
        let stream = rd32(c, this);
        let bm = rd32(c, stream);
        let sound = rd32(c, bm.wrapping_add(0x1d8));
        wr32(c, sound.wrapping_add(4), VTABLE_SOUNDSYS);
        let stream = rd32(c, this);
        let bm = rd32(c, stream);
        wr32(c, bm.wrapping_add(0xab0), VTABLE_MONITOR);
        let stream = rd32(c, this);
        let bm = rd32(c, stream);
        wr32(c, bm.wrapping_add(0x1d4), VTABLE_BANKMANAGER);

        if in_charge == 0 {
            // 0x002b2998: not-in-charge construction copies the two vtables from .rodata to the
            // stack, applies the this-adjust deltas and points the bases at the stack copies.
            let snd_vt = c.ld(VTABLE_SOUNDSYS.wrapping_add(0x10));
            let t4 = frame.wrapping_add(0x20);
            let a0q = c.ld(VTABLE_SOUNDSYS.wrapping_add(0x18));
            let a1q = c.ld(VTABLE_SOUNDSYS);
            let v0q = c.ld(VTABLE_SOUNDSYS.wrapping_add(0x8));
            c.sd(frame, a1q);
            c.sd(frame.wrapping_add(0x18), a0q);
            c.sd(frame.wrapping_add(0x10), snd_vt);
            c.sd(frame.wrapping_add(0x8), v0q);

            let stream = rd32(c, this);
            let t1 = c.ld(VTABLE_BANKMANAGER);
            let bm = rd32(c, stream);
            let delta0 = c.lhu(VTABLE_SOUNDSYS.wrapping_add(0x8)) as u32;
            let sound = rd32(c, bm.wrapping_add(0x1d8));
            let t2 = c.ld(VTABLE_BANKMANAGER.wrapping_add(0x8));
            wr32(c, sound.wrapping_add(4), frame);
            let t3 = c.ld(VTABLE_BANKMANAGER.wrapping_add(0x10));
            let stream2 = rd32(c, this);
            let t0 = c.ld(VTABLE_BANKMANAGER.wrapping_add(0x18));
            let bm2 = rd32(c, stream2);
            let a2q = c.ld(VTABLE_BANKMANAGER.wrapping_add(0x20));
            let sound2 = rd32(c, bm2.wrapping_add(0x1d8));
            let v1q = c.ld(VTABLE_BANKMANAGER.wrapping_add(0x30));
            let sound_delta = this.wrapping_sub(sound2.wrapping_sub(MUSIC_SOUNDSYS));
            let a1q = c.ld(VTABLE_BANKMANAGER.wrapping_add(0x28));
            c.sd(frame.wrapping_add(0x50), v1q);
            let patched = delta0.wrapping_add(sound_delta);
            c.sd(frame.wrapping_add(0x20), t1);
            c.sh(frame.wrapping_add(0x8), patched as u64);
            c.sd(frame.wrapping_add(0x28), t2);
            c.sd(frame.wrapping_add(0x30), t3);
            c.sd(frame.wrapping_add(0x38), t0);
            c.sd(frame.wrapping_add(0x40), a2q);
            c.sd(frame.wrapping_add(0x48), a1q);

            let delta1 = c.lhu(VTABLE_BANKMANAGER.wrapping_add(0x8)) as u32;
            let bm3 = rd32(c, stream2);
            wr32(c, bm3.wrapping_add(0x1d4), t4);
            let stream3 = rd32(c, this);
            let bm4 = rd32(c, stream3);
            let bank_delta = this.wrapping_sub(bm4.wrapping_sub(MUSIC_BANKMANAGER));
            let patched = delta1.wrapping_add(bank_delta);
            c.sh(frame.wrapping_add(0x28), patched as u64);
        }

        // 0x002b2a48: clear the song state, install the music-system vptr, allocate the MPF
        // buffer and remember the singleton.
        wr32(c, this.wrapping_add(MUSIC_NUM_SONGS), 0);
        wr32(c, this.wrapping_add(MUSIC_NUM_ACTIVE_SONGS), 0);
        wr32(c, this.wrapping_add(MUSIC_VPTR), VTABLE_MUSICSYS);
        wr32(c, this.wrapping_add(MUSIC_NUM_FE_SONGS), 0);
        wr32(c, this.wrapping_add(MUSIC_CURRENT_SONG), 0);
        c.sd(this.wrapping_add(MUSIC_ACTIVE_MAP), 0);
        wr32(c, this.wrapping_add(MUSIC_SONG_INSTANCE), 0);
        wr32(c, this.wrapping_add(MUSIC_SONG_PLAYING), 0);
        wr32(c, this.wrapping_add(MUSIC_MPF_HANDLE), 0);
        wr32(c, this.wrapping_add(MUSIC_SHORTCUT), 0);
        let gps = gp(c, GP_MUSIC_SYS);
        wr32(c, gps, this);
        let mpf = gcall(c, OPERATOR_NEW, [0x6400, MPF_ALLOC_TAG, 0, 0])?;
        wr32(c, this.wrapping_add(MUSIC_MPF_FILE), mpf);

        // 0x002b2ab8..0x002b2b1c: clear mCategory[64][5] and mCategoryCount[5].
        let category = this.wrapping_add(MUSIC_CATEGORY);
        for i in 0..64u32 {
            let row = category.wrapping_add(i.wrapping_mul(20));
            for j in (0..5u32).rev() {
                wr32(c, row.wrapping_add(j.wrapping_mul(4)), 0);
                if j != 0 {
                    back_edge(c, 0x002b_2ac8)?;
                }
            }
            if i + 1 < 64 {
                back_edge(c, 0x002b_2ab8)?;
            }
        }
        let counts = this.wrapping_add(MUSIC_CATEGORY_COUNT);
        for j in (0..5u32).rev() {
            wr32(c, counts.wrapping_add(j.wrapping_mul(4)), 0);
            if j != 0 {
                back_edge(c, 0x002b_2b00)?;
            }
        }

        // 0x002b2b1c..0x002b2b54: empty the first byte of every display name/artist/album.
        let end = this.wrapping_add(64 * MUSIC_DISPLAY_STRIDE);
        let mut a0 = this;
        loop {
            let v0 = c.lbu(EMPTY_STRING);
            c.sb(a0.wrapping_add(MUSIC_DISPLAY_NAME), v0);
            let v1 = c.lbu(EMPTY_STRING);
            c.sb(a0.wrapping_add(MUSIC_DISPLAY_ARTIST), v1);
            let v0 = c.lbu(EMPTY_STRING);
            c.sb(a0.wrapping_add(MUSIC_DISPLAY_ALBUM), v0);
            a0 = a0.wrapping_add(MUSIC_DISPLAY_STRIDE);
            if !((a0 as i32) < (end as i32)) {
                break;
            }
            back_edge(c, 0x002b_2b30)?;
        }

        // 0x002b2b54..0x002b2bb0: open the ini parser, read the GLOBAL BASEPATH keys.
        let parser = frame.wrapping_add(PARSER_OFFSET);
        let buf = frame.wrapping_add(BUF_OFFSET);
        let path_addr = gp(c, GP_MUSIC_INF_PATH);
        let path = rd32(c, path_addr);
        gcall(c, INI_CTOR, [parser, path, 0x100])?;
        let base = rd32(c, frame.wrapping_add(PARSER_OFFSET + 4));
        wr32(c, frame.wrapping_add(PARSER_OFFSET + 8), base);
        let found = gcall(c, INI_FIND_SECTION, [parser, STR_GLOBAL])?;
        if found != 0 {
            loop {
                let ended = gcall(c, INI_AT_SECTION_END, [parser])?;
                if ended != 0 {
                    break;
                }
                back_edge(c, 0x002b_2b88)?;
                gcall(c, INI_READ_TOKEN, [parser])?;
                gcall(
                    c,
                    INI_GET_STRING,
                    [parser, STR_BASEPATH, this.wrapping_add(MUSIC_BASE_PATH)],
                )?;
            }
        }
        let base = rd32(c, frame.wrapping_add(PARSER_OFFSET + 4));
        wr32(c, this.wrapping_add(MUSIC_NUM_SONGS), 0);
        wr32(c, frame.wrapping_add(PARSER_OFFSET + 8), base);
        wr32(c, this.wrapping_add(MUSIC_NUM_FE_SONGS), 0);

        // 0x002b3330..0x002b3360: parse up to 64 song sections.
        loop {
            if !((rd32s(c, this.wrapping_add(MUSIC_NUM_SONGS)) as i64) < 64) {
                break;
            }
            let section = gcall(c, INI_NEXT_SECTION, [parser])?;
            if section == 0 {
                break;
            }
            back_edge(c, 0x002b_2bd0)?;
            if gcall(c, STRCASECMP, [section, STR_GLOBAL])? == 0 {
                continue;
            }
            let n = rd32(c, this.wrapping_add(MUSIC_NUM_SONGS));
            let bit = 1u64 << (n & 63);
            let map = c.ld(this.wrapping_add(MUSIC_ACTIVE_MAP)) | bit;
            c.sd(this.wrapping_add(MUSIC_ACTIVE_MAP), map);
            let name = this
                .wrapping_add(MUSIC_SONG_NAME)
                .wrapping_add(n.wrapping_mul(MUSIC_SONG_NAME_STRIDE));
            gcall(c, STRCPY, [name, section])?;
            let alloc = gcall(c, C_MEMMAN_ALLOC, [SONG_CONFIG_SIZE, SONG_CONFIG_TAG, 0, 0])?;
            let config = gcall(c, SONG_CONFIG_CTOR, [alloc])?;
            let n = rd32(c, this.wrapping_add(MUSIC_NUM_SONGS));
            let slot = this
                .wrapping_add(MUSIC_SONG_CONFIG)
                .wrapping_add(n.wrapping_mul(4));
            wr32(c, slot, config);

            // 0x002b3314..0x002b3324: each key of the song until the section ends.
            loop {
                let ended = gcall(c, INI_AT_SECTION_END, [parser])?;
                if ended != 0 {
                    break;
                }
                back_edge(c, 0x002b_2c48)?;
                let key = gcall(c, INI_READ_TOKEN, [parser])?;
                if gcall(c, STRCASECMP, [key, STR_TITLE])? == 0 {
                    let dest = display_dest(c, this, MUSIC_DISPLAY_NAME);
                    gcall(c, INI_GET_STRING, [parser, STR_TITLE, dest])?;
                } else if gcall(c, STRCASECMP, [key, STR_ARTIST])? == 0 {
                    let dest = display_dest(c, this, MUSIC_DISPLAY_ARTIST);
                    gcall(c, INI_GET_STRING, [parser, STR_ARTIST, dest])?;
                } else if gcall(c, STRCASECMP, [key, STR_ALBUM])? == 0 {
                    let dest = display_dest(c, this, MUSIC_DISPLAY_ALBUM);
                    gcall(c, INI_GET_STRING, [parser, STR_ALBUM, dest])?;
                } else if gcall(c, STRCASECMP, [key, STR_ADDTOFE])? == 0 {
                    let out = frame.wrapping_add(OUT_ADDTOFE);
                    gcall(c, INI_GET_INT, [parser, STR_ADDTOFE, out])?;
                    if rd32s(c, out) == 1 {
                        let n = rd32(c, this.wrapping_add(MUSIC_NUM_FE_SONGS));
                        wr32(c, this.wrapping_add(MUSIC_NUM_FE_SONGS), n.wrapping_add(1));
                    }
                } else if gcall(c, STRCASECMP, [key, STR_CATEGORY])? == 0 {
                    let out = frame.wrapping_add(OUT_CATEGORY);
                    gcall(c, INI_GET_INT, [parser, STR_CATEGORY, out])?;
                    let cat = rd32(c, out);
                    if (cat as i32 as i64) < 5 {
                        let n = rd32(c, this.wrapping_add(MUSIC_NUM_SONGS));
                        let at = this
                            .wrapping_add(MUSIC_CATEGORY)
                            .wrapping_add(n.wrapping_mul(20))
                            .wrapping_add(cat.wrapping_shl(2));
                        wr32(c, at, 1);
                    }
                } else if gcall(c, STRCASECMP, [key, STR_PATHDATA])? == 0 {
                    gcall(c, INI_GET_STRING, [parser, STR_PATHDATA, buf])?;
                    let cfg = song_config(c, this);
                    gcall(c, STRCPY, [cfg.wrapping_add(SONG_PATH_DATA), buf])?;
                } else if gcall(c, STRCASECMP, [key, STR_MUSDATA])? == 0 {
                    gcall(c, INI_GET_STRING, [parser, STR_MUSDATA, buf])?;
                    let cfg = song_config(c, this);
                    gcall(c, STRCPY, [cfg.wrapping_add(SONG_MUS_DATA), buf])?;
                } else if gcall(c, STRCASECMP, [key, STR_LOOPDATA])? == 0 {
                    gcall(c, INI_GET_STRING, [parser, STR_LOOPDATA, buf])?;
                    let cfg = song_config(c, this);
                    let count = rd32(c, cfg.wrapping_add(SONG_NUM_BANK_DATA));
                    let dest = cfg
                        .wrapping_add(SONG_BANK_DATA)
                        .wrapping_add(count.wrapping_shl(5));
                    gcall(c, STRCPY, [dest, buf])?;
                    let cfg = song_config(c, this);
                    let count = rd32(c, cfg.wrapping_add(SONG_NUM_BANK_DATA));
                    wr32(
                        c,
                        cfg.wrapping_add(SONG_NUM_BANK_DATA),
                        count.wrapping_add(1),
                    );
                } else if gcall(c, STRCASECMP, [key, STR_BEATS_PER_MEASURE])? == 0 {
                    let out = frame.wrapping_add(OUT_INT);
                    set_config_int_from_parser(
                        c,
                        parser,
                        STR_BEATS_PER_MEASURE,
                        out,
                        this,
                        SONG_BEATS_PER_MEASURE,
                    )?;
                } else if gcall(c, STRCASECMP, [key, STR_MEASURES_PER_BAR])? == 0 {
                    let out = frame.wrapping_add(OUT_INT);
                    set_config_int_from_parser(
                        c,
                        parser,
                        STR_MEASURES_PER_BAR,
                        out,
                        this,
                        SONG_MEASURES_PER_BAR,
                    )?;
                } else if gcall(c, STRCASECMP, [key, STR_PHRASES_PER_BANK])? == 0 {
                    let out = frame.wrapping_add(OUT_INT);
                    set_config_int_from_parser(
                        c,
                        parser,
                        STR_PHRASES_PER_BANK,
                        out,
                        this,
                        SONG_PHRASES_PER_BANK,
                    )?;
                } else if gcall(c, STRCASECMP, [key, STR_BEATS_PER_PHRASE])? == 0 {
                    let out = frame.wrapping_add(OUT_INT);
                    set_config_int_from_parser(
                        c,
                        parser,
                        STR_BEATS_PER_PHRASE,
                        out,
                        this,
                        SONG_BEATS_PER_PHRASE,
                    )?;
                } else if gcall(c, STRCASECMP, [key, STR_PHRASE_ALIGN])? == 0 {
                    let out = frame.wrapping_add(OUT_INT);
                    set_config_int_from_parser(
                        c,
                        parser,
                        STR_PHRASE_ALIGN,
                        out,
                        this,
                        SONG_PHRASE_ALIGN,
                    )?;
                } else if gcall(c, STRCASECMP, [key, STR_DELAY_COUNT])? == 0 {
                    let out = frame.wrapping_add(OUT_INT);
                    set_config_int_from_parser(
                        c,
                        parser,
                        STR_DELAY_COUNT,
                        out,
                        this,
                        SONG_DELAY_COUNT,
                    )?;
                } else if gcall(c, STRCASECMP, [key, STR_DELAY_FEEDBACK])? == 0 {
                    let out = frame.wrapping_add(OUT_INT);
                    set_config_int_from_parser(
                        c,
                        parser,
                        STR_DELAY_FEEDBACK,
                        out,
                        this,
                        SONG_DELAY_FEEDBACK,
                    )?;
                } else if gcall(c, STRCASECMP, [key, STR_DELAY_TIME])? == 0 {
                    let out = frame.wrapping_add(OUT_INT);
                    set_config_int_from_parser(
                        c,
                        parser,
                        STR_DELAY_TIME,
                        out,
                        this,
                        SONG_DELAY_TIME,
                    )?;
                } else if gcall(c, STRCASECMP, [key, STR_DELAY_LEVEL])? == 0 {
                    let out = frame.wrapping_add(OUT_INT);
                    set_config_int_from_parser(
                        c,
                        parser,
                        STR_DELAY_LEVEL,
                        out,
                        this,
                        SONG_DELAY_LEVEL,
                    )?;
                } else if gcall(c, STRCASECMP, [key, STR_PATHLEVEL])? == 0 {
                    let out = frame.wrapping_add(OUT_INT);
                    set_config_int_from_parser(
                        c,
                        parser,
                        STR_PATHLEVEL,
                        out,
                        this,
                        SONG_PATHLEVEL,
                    )?;
                } else if gcall(c, STRCASECMP, [key, STR_ASYNCELEVEL])? == 0 {
                    let out = frame.wrapping_add(OUT_INT);
                    set_config_int_from_parser(
                        c,
                        parser,
                        STR_ASYNCELEVEL,
                        out,
                        this,
                        SONG_ASYNCELEVEL,
                    )?;
                } else if gcall(c, STRCASECMP, [key, STR_BPM])? == 0 {
                    let out = frame.wrapping_add(OUT_FLOAT);
                    gcall(c, INI_GET_FLOAT, [parser, STR_BPM, out])?;
                    let bits = rd32(c, out);
                    let cfg = song_config(c, this);
                    wr32(c, cfg.wrapping_add(SONG_BPM), bits);
                } else if gcall(c, STRCASECMP, [key, STR_SEDVALUE])? == 0 {
                    let out = frame.wrapping_add(OUT_INT);
                    set_config_int_from_parser(c, parser, STR_SEDVALUE, out, this, SONG_SED_VALUE)?;
                } else if gcall(c, STRCASECMP, [key, STR_LOWPASS])? == 0 {
                    let out = frame.wrapping_add(OUT_INT);
                    set_config_int_from_parser(c, parser, STR_LOWPASS, out, this, SONG_LOW_PASS)?;
                } else if gcall(c, STRCASECMP, [key, STR_DUCKTOLOOPS])? == 0 {
                    let out = frame.wrapping_add(OUT_INT);
                    set_config_int_from_parser(
                        c,
                        parser,
                        STR_DUCKTOLOOPS,
                        out,
                        this,
                        SONG_DUCK_TO_LOOPS,
                    )?;
                } else if gcall(c, STRCASECMP, [key, STR_PREVIEW])? == 0 {
                    let out = frame.wrapping_add(OUT_INT);
                    set_config_int_from_parser(c, parser, STR_PREVIEW, out, this, SONG_PREVIEW)?;
                } else if gcall(c, STRCASECMP, [key, STR_SONGBIG])? == 0 {
                    let out = frame.wrapping_add(OUT_INT);
                    set_config_int_from_parser(c, parser, STR_SONGBIG, out, this, SONG_SONG_BIG)?;
                }
            }
            let n = rd32(c, this.wrapping_add(MUSIC_NUM_SONGS));
            wr32(c, this.wrapping_add(MUSIC_NUM_SONGS), n.wrapping_add(1));
        }
        gcall(c, INI_DTOR, [parser, 2])?;
        Ok(())
    })
}

// --- Register adapter. -------------------------------------------------------------------------

#[allow(dead_code)]
fn a_music_player_ctor(c: &mut Cpu) {
    let this64 = arg64(c, 0);
    let this = this64 as u32;
    let ra = c.g[RA][0];
    let r = music_player_ctor(c, this, arg64(c, 1), arg64(c, 2), arg64(c, 3), arg64(c, 4));
    if r.is_ok() {
        c.g[V0][0] = this64;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
///
/// `MusicPlayer_ctor` is held out of this table under Rule 4 (private guest-stack parser
/// object, string buffer and int/float out-records written by legacy callees and read back /
/// passed on by typed code); the old body stays installed.
pub const TYPED: &[(u32, GuestFn, &str)] = &[];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{elf_image, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;

    const GATE: u32 = DATA + 0x2230;
    const MAGIC: u32 = 0x5e20_0014;
    const ENTRY: u32 = 0x002b_28c0;
    const SEEDS: u32 = 120;

    const CFG: u32 = DATA + 0x10000;
    const CFG_FIND: u32 = 0x00;
    const CFG_ADDTOFE: u32 = 0x04;
    const CFG_CATEGORY: u32 = 0x08;
    const CFG_BPM: u32 = 0x0c;
    const CFG_SALT: u32 = 0x10;
    const CFG_INI_BASE: u32 = 0x14;
    const CFG_GETSTR_IDX: u32 = 0x18;
    const CFG_ALLOC_IDX: u32 = 0x1c;

    const SCRIPT_ATC: u32 = DATA + 0x10200;
    const SCRIPT_TOKEN: u32 = DATA + 0x10a00;
    const SCRIPT_NEXT: u32 = DATA + 0x11200;

    const JOURNALS: u32 = DATA + 0x12000;
    const J_T0: u32 = JOURNALS;
    const J_PARSER: u32 = JOURNALS + 8;
    const RESULT: u32 = JOURNALS + 0x20;

    const SELF: u32 = DATA + 0x14000;
    const CONFIGS: u32 = DATA + 0x20000;
    const CONFIG_STRIDE: u32 = 0x200;
    const STR_UNKNOWN: u32 = DATA + 0x28000;
    const STR_SONG_A: u32 = DATA + 0x28020;
    const STR_SONG_B: u32 = DATA + 0x28040;
    const STR_TOKEN: u32 = DATA + 0x28060;
    const STR_INF_PATH: u32 = DATA + 0x28080;
    const NEW_PTR: u32 = DATA + 0x29000;

    const ALL_KEYS: [u32; 25] = [
        STR_TITLE,
        STR_ARTIST,
        STR_ALBUM,
        STR_ADDTOFE,
        STR_CATEGORY,
        STR_PATHDATA,
        STR_MUSDATA,
        STR_LOOPDATA,
        STR_BEATS_PER_MEASURE,
        STR_MEASURES_PER_BAR,
        STR_PHRASES_PER_BANK,
        STR_BEATS_PER_PHRASE,
        STR_PHRASE_ALIGN,
        STR_DELAY_COUNT,
        STR_DELAY_FEEDBACK,
        STR_DELAY_TIME,
        STR_DELAY_LEVEL,
        STR_PATHLEVEL,
        STR_ASYNCELEVEL,
        STR_BPM,
        STR_SEDVALUE,
        STR_LOWPASS,
        STR_DUCKTOLOOPS,
        STR_PREVIEW,
        STR_SONGBIG,
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn write_cstr(c: &mut Cpu, at: u32, s: &[u8]) {
        for (i, b) in s.iter().enumerate() {
            c.bus.write8(at.wrapping_add(i as u32), *b);
        }
        c.bus.write8(at.wrapping_add(s.len() as u32), 0);
    }

    fn write_script(c: &mut Cpu, base: u32, vals: &[u32]) {
        put32(c, base, 0);
        put32(c, base + 4, vals.len() as u32);
        for (i, v) in vals.iter().enumerate() {
            put64(c, base + 8 + 8 * i as u32, *v as u64);
        }
    }

    fn script_next(c: &mut Cpu, base: u32) -> u32 {
        let i = c.bus.read32(base);
        let len = c.bus.read32(base + 4);
        let v = if len == 0 {
            0
        } else {
            let at = if i < len { i } else { len - 1 };
            c.bus.read64(base + 8 + 8 * at) as u32
        };
        c.bus.write32(base, i.wrapping_add(1));
        v
    }

    fn push_song(
        section: u32,
        keys: &[u32],
        atc: &mut Vec<u32>,
        toks: &mut Vec<u32>,
        nexts: &mut Vec<u32>,
    ) {
        nexts.push(section);
        for k in keys {
            atc.push(0);
            toks.push(*k);
        }
        atc.push(1);
    }

    fn ret_v0(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated_fake {
        ($name:ident, $shard:ident :: $slot:ident / $gen:ident, |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                }
                $body
            }
        };
    }

    gated_fake!(
        fake_soundsys_ctor,
        s08::OVERRIDE_002ADE88 / f_002ade88__generated,
        |c| {
            ret_v0(c, 0);
        }
    );
    gated_fake!(
        fake_bankmanager_ctor,
        s07::OVERRIDE_0028B9B8 / f_0028b9b8__generated,
        |c| {
            ret_v0(c, 0);
        }
    );
    gated_fake!(
        fake_streamsys_ctor,
        s08::OVERRIDE_002AA490 / f_002aa490__generated,
        |c| {
            c.bus.write64(J_T0, c.g[T0][0]);
            ret_v0(c, 0);
        }
    );
    gated_fake!(
        fake_ini_ctor,
        s08::OVERRIDE_002A77F8 / f_002a77f8__generated,
        |c| {
            let parser = c.g[A0][0] as u32;
            let base = c.bus.read32(CFG + CFG_INI_BASE);
            c.sw(parser.wrapping_add(4), sx(base));
            ret_v0(c, 0);
        }
    );
    gated_fake!(
        fake_ini_find_section,
        s08::OVERRIDE_002A7BF8 / f_002a7bf8__generated,
        |c| {
            let parser = c.g[A0][0] as u32;
            let base = c.bus.read32(parser.wrapping_add(8));
            c.bus.write32(J_PARSER, base);
            let v = c.bus.read32(CFG + CFG_FIND);
            ret_v0(c, v);
        }
    );
    gated_fake!(
        fake_ini_at_section_end,
        s08::OVERRIDE_002A7F90 / f_002a7f90__generated,
        |c| {
            let v = script_next(c, SCRIPT_ATC);
            ret_v0(c, v);
        }
    );
    gated_fake!(
        fake_ini_read_token,
        s08::OVERRIDE_002A7DA0 / f_002a7da0__generated,
        |c| {
            let v = script_next(c, SCRIPT_TOKEN);
            ret_v0(c, v);
        }
    );
    gated_fake!(
        fake_ini_get_string,
        s08::OVERRIDE_002A7FF8 / f_002a7ff8__generated,
        |c| {
            let dst = c.g[A2][0] as u32;
            let n = c.bus.read32(CFG + CFG_GETSTR_IDX);
            c.bus.write32(CFG + CFG_GETSTR_IDX, n.wrapping_add(1));
            let bytes = [
                b'T',
                b'x',
                b'0' + (n % 10) as u8,
                b'0' + ((n / 10) % 10) as u8,
                0,
            ];
            for (i, b) in bytes.iter().enumerate() {
                c.bus.write8(dst.wrapping_add(i as u32), *b);
            }
            ret_v0(c, 0);
        }
    );
    gated_fake!(
        fake_ini_get_int,
        s08::OVERRIDE_002A80D8 / f_002a80d8__generated,
        |c| {
            let key = c.g[A1][0] as u32;
            let out = c.g[A2][0] as u32;
            let v = if key == STR_ADDTOFE {
                c.bus.read32(CFG + CFG_ADDTOFE)
            } else if key == STR_CATEGORY {
                c.bus.read32(CFG + CFG_CATEGORY)
            } else {
                key ^ c.bus.read32(CFG + CFG_SALT) ^ 0x1000_0000
            };
            c.bus.write32(out, v);
            ret_v0(c, 0);
        }
    );
    gated_fake!(
        fake_ini_get_float,
        s08::OVERRIDE_002A8070 / f_002a8070__generated,
        |c| {
            let out = c.g[A2][0] as u32;
            let bits = c.bus.read32(CFG + CFG_BPM);
            c.bus.write32(out, bits);
            ret_v0(c, 0);
        }
    );
    gated_fake!(
        fake_ini_next_section,
        s08::OVERRIDE_002A7B08 / f_002a7b08__generated,
        |c| {
            let v = script_next(c, SCRIPT_NEXT);
            ret_v0(c, v);
        }
    );
    gated_fake!(
        fake_ini_dtor,
        s08::OVERRIDE_002A7890 / f_002a7890__generated,
        |c| {
            ret_v0(c, 0);
        }
    );
    gated_fake!(
        fake_memman_alloc,
        s10::OVERRIDE_00317D70 / f_00317d70__generated,
        |c| {
            let n = c.bus.read32(CFG + CFG_ALLOC_IDX);
            c.bus.write32(CFG + CFG_ALLOC_IDX, n.wrapping_add(1));
            let base = CONFIGS.wrapping_add((n % 64).wrapping_mul(CONFIG_STRIDE));
            for i in 0..(CONFIG_STRIDE / 4) {
                c.bus.write32(base.wrapping_add(4 * i), 0);
            }
            ret_v0(c, base);
        }
    );
    gated_fake!(
        fake_operator_new,
        s10::OVERRIDE_00317E30 / f_00317e30__generated,
        |c| {
            ret_v0(c, NEW_PTR);
        }
    );
    gated_fake!(
        fake_song_config_ctor,
        s08::OVERRIDE_002B1A98 / f_002b1a98__generated,
        |c| {
            let alloc = c.g[A0][0] as u32;
            let ret = alloc.wrapping_add(0x80);
            for i in 0..(SONG_CONFIG_SIZE / 4) {
                c.bus.write32(ret.wrapping_add(4 * i), 0);
            }
            ret_v0(c, ret);
        }
    );
    gated_fake!(
        fake_strcpy,
        s15::OVERRIDE_004166F4 / f_004166f4__generated,
        |c| {
            let dst = c.g[A0][0] as u32;
            let src = c.g[A1][0] as u32;
            let mut i = 0u32;
            loop {
                let b = c.bus.read8(src.wrapping_add(i));
                c.bus.write8(dst.wrapping_add(i), b);
                if b == 0 || i >= 255 {
                    break;
                }
                i += 1;
            }
            ret_v0(c, dst);
        }
    );
    gated_fake!(
        fake_strcasecmp,
        s15::OVERRIDE_0041AA88 / f_0041aa88__generated,
        |c| {
            let a = c.g[A0][0] as u32;
            let b = c.g[A1][0] as u32;
            let mut i = 0u32;
            let res: i32 = loop {
                let ca = c.bus.read8(a.wrapping_add(i)).to_ascii_lowercase();
                let cb = c.bus.read8(b.wrapping_add(i)).to_ascii_lowercase();
                if ca != cb {
                    break if ca < cb { -1 } else { 1 };
                }
                if ca == 0 {
                    break 0;
                }
                i += 1;
                if i >= 255 {
                    break 0;
                }
            };
            ret_v0(c, res as u32);
        }
    );

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002ADE88),
                fake_soundsys_ctor,
                prev_cell(fake_soundsys_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_0028B9B8),
                fake_bankmanager_ctor,
                prev_cell(fake_bankmanager_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AA490),
                fake_streamsys_ctor,
                prev_cell(fake_streamsys_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A77F8),
                fake_ini_ctor,
                prev_cell(fake_ini_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A7BF8),
                fake_ini_find_section,
                prev_cell(fake_ini_find_section),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A7F90),
                fake_ini_at_section_end,
                prev_cell(fake_ini_at_section_end),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A7DA0),
                fake_ini_read_token,
                prev_cell(fake_ini_read_token),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A7FF8),
                fake_ini_get_string,
                prev_cell(fake_ini_get_string),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A80D8),
                fake_ini_get_int,
                prev_cell(fake_ini_get_int),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A8070),
                fake_ini_get_float,
                prev_cell(fake_ini_get_float),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A7B08),
                fake_ini_next_section,
                prev_cell(fake_ini_next_section),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A7890),
                fake_ini_dtor,
                prev_cell(fake_ini_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
                fake_memman_alloc,
                prev_cell(fake_memman_alloc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_operator_new,
                prev_cell(fake_operator_new),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B1A98),
                fake_song_config_ctor,
                prev_cell(fake_song_config_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004166F4),
                fake_strcpy,
                prev_cell(fake_strcpy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_0041AA88),
                fake_strcasecmp,
                prev_cell(fake_strcasecmp),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn fixture(c: &mut Cpu, seed: u32) {
        let mut r: Rng = fakes::machine(c, seed, MAGIC as u64, 0);
        elf_image(c);
        c.pc = ENTRY;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * (seed & 0x1ff)));
        arm(c);
        put64(c, RESULT, 0);

        write_cstr(c, STR_UNKNOWN, b"NOPE_UNKNOWN");
        write_cstr(c, STR_SONG_A, b"SONG_A");
        write_cstr(c, STR_SONG_B, b"SONG_B");
        write_cstr(c, STR_TOKEN, b"TOK");
        write_cstr(c, STR_INF_PATH, b"MUSIC.INF");
        put32(c, GAME_GP + GP_MUSIC_INF_PATH, STR_INF_PATH);

        // The music system with its virtual-base chain seeded for the not-in-charge path.
        for i in 0..(0x6000 / 4) {
            put32(c, SELF + 4 * i, r.next_u32());
        }
        put32(c, SELF, SELF.wrapping_add(MUSIC_STREAMSYS));
        put32(
            c,
            SELF + MUSIC_STREAMSYS,
            SELF.wrapping_add(MUSIC_BANKMANAGER),
        );
        put32(
            c,
            SELF + MUSIC_SOUNDSYS_SLOT,
            SELF.wrapping_add(MUSIC_SOUNDSYS),
        );

        let find = if seed % 2 == 0 { 1 } else { 0 };
        put32(c, CFG + CFG_FIND, find);
        put32(
            c,
            CFG + CFG_ADDTOFE,
            if (seed / 2) % 2 == 0 {
                1
            } else {
                r.next_u32() | 2
            },
        );
        let cats = [0u32, 3, 4, 5, 0x7fff_ffff, 0xffff_ffff];
        put32(
            c,
            CFG + CFG_CATEGORY,
            cats[((seed / 3) as usize) % cats.len()],
        );
        put32(c, CFG + CFG_BPM, r.edge_f32());
        put32(c, CFG + CFG_SALT, r.next_u32());
        put32(c, CFG + CFG_INI_BASE, 0x1350_0000u32.wrapping_add(seed));
        put32(c, CFG + CFG_GETSTR_IDX, 0);
        put32(c, CFG + CFG_ALLOC_IDX, 0);
        put64(c, J_T0, 0);
        put32(c, J_PARSER, 0);

        let mut atc: Vec<u32> = Vec::new();
        let mut toks: Vec<u32> = Vec::new();
        let mut nexts: Vec<u32> = Vec::new();
        if find != 0 {
            let global_entries = (seed / 2) % 3;
            for _ in 0..global_entries {
                atc.push(0);
                toks.push(STR_TOKEN);
            }
            atc.push(1);
        }
        let mode = seed % 8;
        match mode {
            0 => {
                push_song(STR_SONG_A, &ALL_KEYS, &mut atc, &mut toks, &mut nexts);
                nexts.push(0);
            }
            1 => {
                let mut keys: Vec<u32> = ALL_KEYS.to_vec();
                keys.reverse();
                push_song(STR_SONG_B, &keys, &mut atc, &mut toks, &mut nexts);
                nexts.push(0);
            }
            2 => {
                // Hit the 64-song cap directly.
                for _ in 0..64 {
                    push_song(STR_SONG_A, &[], &mut atc, &mut toks, &mut nexts);
                }
            }
            3 => {
                nexts.push(0);
            }
            4 => {
                let k1 = [STR_TITLE, STR_ADDTOFE, STR_CATEGORY, STR_PATHDATA, STR_BPM];
                let k2 = [
                    STR_ARTIST,
                    STR_ALBUM,
                    STR_MUSDATA,
                    STR_LOOPDATA,
                    STR_SEDVALUE,
                    STR_LOWPASS,
                    STR_DUCKTOLOOPS,
                    STR_PREVIEW,
                    STR_SONGBIG,
                    STR_UNKNOWN,
                ];
                push_song(STR_SONG_A, &k1, &mut atc, &mut toks, &mut nexts);
                push_song(STR_SONG_B, &k2, &mut atc, &mut toks, &mut nexts);
                nexts.push(0);
            }
            5 => {
                // A GLOBAL section is skipped by the outer loop.
                nexts.push(STR_GLOBAL);
                push_song(STR_SONG_A, &ALL_KEYS, &mut atc, &mut toks, &mut nexts);
                nexts.push(0);
            }
            6 => {
                push_song(STR_SONG_A, &[STR_UNKNOWN], &mut atc, &mut toks, &mut nexts);
                nexts.push(0);
            }
            _ => {
                let mut keys: Vec<u32> = ALL_KEYS.to_vec();
                keys.push(STR_LOOPDATA);
                keys.push(STR_UNKNOWN);
                push_song(STR_SONG_A, &keys, &mut atc, &mut toks, &mut nexts);
                nexts.push(0);
            }
        }
        write_script(c, SCRIPT_ATC, &atc);
        write_script(c, SCRIPT_TOKEN, &toks);
        write_script(c, SCRIPT_NEXT, &nexts);

        let in_charge: u64 = if seed % 4 == 0 {
            0
        } else if seed % 7 == 0 {
            1u64 << 32
        } else {
            (r.next_u32() as u64) | 1
        };
        let max_banks = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
        let max_streams = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
        let heap = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
        c.g[A0][0] = sx(SELF);
        c.g[A1][0] = in_charge;
        c.g[A2][0] = max_banks;
        c.g[A3][0] = max_streams;
        c.g[T0][0] = heap;
    }

    fn old_ctor(c: &mut Cpu) {
        ssx3_ee::s08::f_002b28c0__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_ctor(c: &mut Cpu) {
        a_music_player_ctor(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    // Branches: in-charge and not-in-charge (stack vtable copies and this-adjust deltas),
    // in-charge nonzero with low word zero; FindSection found/absent; GLOBAL loop 0..2 entries;
    // NextSection early 0, GLOBAL skip, 1..2 songs and the 64-song cap; every key branch
    // (TITLE/ARTIST/ALBUM, ADDTOFE 1 and other, CATEGORY < 5 / >= 5 / negative, PATHDATA,
    // MUSDATA, LOOPDATA once and twice, the 11 int config keys, BPM float bits, SEDVALUE,
    // LOWPASS, DUCKTOLOOPS, PREVIEW, SONGBIG and an unknown key); parser dtor; return value.
    // The out-record reads are exercised because the fakes write through the stack pointers and
    // the resulting song-config/self writes are compared in RAM outside the stack window.
    #[test]
    fn music_player_ctor_boundary() {
        fakes::boundary(old_ctor, new_ctor, SEEDS, &|c, seed| fixture(c, seed));
    }
}
