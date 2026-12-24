//! `bankmonitor_11` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-bankmonitor-11`):
//! `MusicPlayer_ctor` (0x002b28c0, `cMusicSys_cMusicSys`).
//!
//! The music system stays in guest RAM at its address and layout because other areas are still
//! register-level; its fields are accessed through the named offsets below. Calls to every other
//! function stay `gcall`s by address so the call logs match the generated body's.
//!
//! The music ini is read through the owned `IniParser` value (`soundsys_7`; `open` in
//! `ssxaudio_2`, `close` in `bankmonitor`): keys, section names and values are Rust strings, and
//! the old frame's int/float out-records and string buffer are Rust locals that keep their last
//! value across keys, as the old frame words did (zero/empty before the first read; the old
//! frame was uninitialised there). The stack copies of the sound-system and bank-manager vtables
//! (`frame + 0x00..0x58`) that the not-in-charge path fills from `.rodata` (0x483928/0x483948)
//! and stores in the bases are the accepted stack-vtable bridge (the frame keeps the old size, so
//! the stored pointers are the old frame addresses). The legacy `cMusicSys`/`cSongConfiguration`
//! fields stay in guest RAM at their offsets because other code still reads them.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the vtable scratch frame above), register leftovers for ignored argument lanes, and
//! FPU residue (`f0` from the BPM bit copy; the 32-bit float is copied verbatim, no FPU
//! arithmetic runs). Kernel services: none.

use crate::abi::arg64;
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use crate::events::back_edge_unwinds;
use crate::soundsys_7::IniParser;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SOUNDSYS_CTOR: u32 = 0x002a_de88;
const BANK_MANAGER_CTOR: u32 = 0x0028_b9b8;
const STREAM_SYS_CTOR: u32 = 0x002a_a490;
const SONG_CONFIG_CTOR: u32 = 0x002b_1a98;
const OPERATOR_NEW: u32 = 0x0031_7e30;
const C_MEMMAN_ALLOC: u32 = 0x0031_7d70;

// --- Guest data and offsets. -------------------------------------------------------------------

const FRAME_SIZE: u32 = 0x940;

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

/// The NUL-terminated guest string at `at`.
fn guest_cstr(c: &mut Cpu, at: u32) -> Vec<u8> {
    let mut out = Vec::new();
    let mut p = at;
    loop {
        let b = c.lbu(p) as u8;
        if b == 0 || out.len() >= 0x1_0000 {
            return out;
        }
        out.push(b);
        p = p.wrapping_add(1);
    }
}

/// Store `bytes` and a NUL at `at`.
fn put_cstr(c: &mut Cpu, at: u32, bytes: &[u8]) {
    for (i, b) in bytes.iter().enumerate() {
        c.sb(at.wrapping_add(i as u32), *b as u64);
    }
    c.sb(at.wrapping_add(bytes.len() as u32), 0);
}

/// What a song key of the music ini sets.
#[derive(Clone, Copy)]
enum SongKey {
    /// A display string at this `cMusicSys` array base.
    Display(u32),
    AddToFe,
    Category,
    PathData,
    MusData,
    LoopData,
    /// An int of the song configuration at this offset.
    Int(u32),
    Bpm,
}

/// The song keys in the order the constructor tests them (the first match wins).
const SONG_KEYS: [(u32, SongKey); 25] = [
    (STR_TITLE, SongKey::Display(MUSIC_DISPLAY_NAME)),
    (STR_ARTIST, SongKey::Display(MUSIC_DISPLAY_ARTIST)),
    (STR_ALBUM, SongKey::Display(MUSIC_DISPLAY_ALBUM)),
    (STR_ADDTOFE, SongKey::AddToFe),
    (STR_CATEGORY, SongKey::Category),
    (STR_PATHDATA, SongKey::PathData),
    (STR_MUSDATA, SongKey::MusData),
    (STR_LOOPDATA, SongKey::LoopData),
    (STR_BEATS_PER_MEASURE, SongKey::Int(SONG_BEATS_PER_MEASURE)),
    (STR_MEASURES_PER_BAR, SongKey::Int(SONG_MEASURES_PER_BAR)),
    (STR_PHRASES_PER_BANK, SongKey::Int(SONG_PHRASES_PER_BANK)),
    (STR_BEATS_PER_PHRASE, SongKey::Int(SONG_BEATS_PER_PHRASE)),
    (STR_PHRASE_ALIGN, SongKey::Int(SONG_PHRASE_ALIGN)),
    (STR_DELAY_COUNT, SongKey::Int(SONG_DELAY_COUNT)),
    (STR_DELAY_FEEDBACK, SongKey::Int(SONG_DELAY_FEEDBACK)),
    (STR_DELAY_TIME, SongKey::Int(SONG_DELAY_TIME)),
    (STR_DELAY_LEVEL, SongKey::Int(SONG_DELAY_LEVEL)),
    (STR_PATHLEVEL, SongKey::Int(SONG_PATHLEVEL)),
    (STR_ASYNCELEVEL, SongKey::Int(SONG_ASYNCELEVEL)),
    (STR_BPM, SongKey::Bpm),
    (STR_SEDVALUE, SongKey::Int(SONG_SED_VALUE)),
    (STR_LOWPASS, SongKey::Int(SONG_LOW_PASS)),
    (STR_DUCKTOLOOPS, SongKey::Int(SONG_DUCK_TO_LOOPS)),
    (STR_PREVIEW, SongKey::Int(SONG_PREVIEW)),
    (STR_SONGBIG, SongKey::Int(SONG_SONG_BIG)),
];

/// `cMusicSys* cMusicSys_cMusicSys(cMusicSys* self, int inchrg, int maxBanks, int maxStreams,
/// int heap)` (0x002b28c0): when in charge, builds the sound-system/bank-manager/stream-system
/// virtual bases; installs the compatible vtables (stack copies when not in charge); clears the
/// counts, categories and display strings, allocates the MPF buffer, points `gMusicSys` at self;
/// then parses the music ini (`GLOBAL/BASEPATH` and up to 64 song sections with all their
/// configuration keys) and frees the parser's file. Returns `self`.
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

        // 0x002b2b54..0x002b2bb0: open the ini parser (an owned value), read the GLOBAL BASEPATH
        // keys.
        let path_addr = gp(c, GP_MUSIC_INF_PATH);
        let path = rd32(c, path_addr);
        let mut parser = IniParser::open(c, path, 0x100)?;
        let global = guest_cstr(c, STR_GLOBAL);
        if parser.find_section(c, &global) {
            let base_key = guest_cstr(c, STR_BASEPATH);
            loop {
                if parser.at_section_end(c) {
                    break;
                }
                back_edge(c, 0x002b_2b88)?;
                parser.read_token(c);
                if let Some(v) = parser.get_string(c, &base_key) {
                    put_cstr(c, this.wrapping_add(MUSIC_BASE_PATH), &v);
                }
            }
        }
        wr32(c, this.wrapping_add(MUSIC_NUM_SONGS), 0);
        parser.ptr = parser.base;
        wr32(c, this.wrapping_add(MUSIC_NUM_FE_SONGS), 0);

        // The old frame's out-records and string buffer persist across keys (a failed read left
        // the previous value): owned values here, zero/empty before the first read.
        let mut out_addtofe = 0u32;
        let mut out_category = 0u32;
        let mut out_int = 0u32;
        let mut out_float = 0u32;
        let mut buf_text: Vec<u8> = Vec::new();

        // 0x002b3330..0x002b3360: parse up to 64 song sections.
        loop {
            if !((rd32s(c, this.wrapping_add(MUSIC_NUM_SONGS)) as i64) < 64) {
                break;
            }
            let Some(section) = parser.next_section(c) else {
                break;
            };
            back_edge(c, 0x002b_2bd0)?;
            if section.eq_ignore_ascii_case(&global) {
                continue;
            }
            let n = rd32(c, this.wrapping_add(MUSIC_NUM_SONGS));
            let bit = 1u64 << (n & 63);
            let map = c.ld(this.wrapping_add(MUSIC_ACTIVE_MAP)) | bit;
            c.sd(this.wrapping_add(MUSIC_ACTIVE_MAP), map);
            let name = this
                .wrapping_add(MUSIC_SONG_NAME)
                .wrapping_add(n.wrapping_mul(MUSIC_SONG_NAME_STRIDE));
            put_cstr(c, name, &section);
            let alloc = gcall(c, C_MEMMAN_ALLOC, [SONG_CONFIG_SIZE, SONG_CONFIG_TAG, 0, 0])?;
            let config = gcall(c, SONG_CONFIG_CTOR, [alloc])?;
            let n = rd32(c, this.wrapping_add(MUSIC_NUM_SONGS));
            let slot = this
                .wrapping_add(MUSIC_SONG_CONFIG)
                .wrapping_add(n.wrapping_mul(4));
            wr32(c, slot, config);

            // 0x002b3314..0x002b3324: each key of the song until the section ends.
            loop {
                if parser.at_section_end(c) {
                    break;
                }
                back_edge(c, 0x002b_2c48)?;
                let key = parser.read_token(c).to_vec();
                for (addr, kind) in SONG_KEYS {
                    let name = guest_cstr(c, addr);
                    if !key.eq_ignore_ascii_case(&name) {
                        continue;
                    }
                    match kind {
                        SongKey::Display(field) => {
                            if let Some(v) = parser.get_string(c, &name) {
                                let dest = display_dest(c, this, field);
                                put_cstr(c, dest, &v);
                            }
                        }
                        SongKey::AddToFe => {
                            if let Some(v) = parser.get_int(c, &name) {
                                out_addtofe = v as u32;
                            }
                            if out_addtofe as i32 == 1 {
                                let n = rd32(c, this.wrapping_add(MUSIC_NUM_FE_SONGS));
                                wr32(c, this.wrapping_add(MUSIC_NUM_FE_SONGS), n.wrapping_add(1));
                            }
                        }
                        SongKey::Category => {
                            if let Some(v) = parser.get_int(c, &name) {
                                out_category = v as u32;
                            }
                            if (out_category as i32 as i64) < 5 {
                                let n = rd32(c, this.wrapping_add(MUSIC_NUM_SONGS));
                                let at = this
                                    .wrapping_add(MUSIC_CATEGORY)
                                    .wrapping_add(n.wrapping_mul(20))
                                    .wrapping_add(out_category.wrapping_shl(2));
                                wr32(c, at, 1);
                            }
                        }
                        SongKey::PathData | SongKey::MusData => {
                            if let Some(v) = parser.get_string(c, &name) {
                                buf_text = v;
                            }
                            let cfg = song_config(c, this);
                            let field = if matches!(kind, SongKey::PathData) {
                                SONG_PATH_DATA
                            } else {
                                SONG_MUS_DATA
                            };
                            put_cstr(c, cfg.wrapping_add(field), &buf_text);
                        }
                        SongKey::LoopData => {
                            if let Some(v) = parser.get_string(c, &name) {
                                buf_text = v;
                            }
                            let cfg = song_config(c, this);
                            let count = rd32(c, cfg.wrapping_add(SONG_NUM_BANK_DATA));
                            let dest = cfg
                                .wrapping_add(SONG_BANK_DATA)
                                .wrapping_add(count.wrapping_shl(5));
                            put_cstr(c, dest, &buf_text);
                            let cfg = song_config(c, this);
                            let count = rd32(c, cfg.wrapping_add(SONG_NUM_BANK_DATA));
                            wr32(
                                c,
                                cfg.wrapping_add(SONG_NUM_BANK_DATA),
                                count.wrapping_add(1),
                            );
                        }
                        SongKey::Int(field) => {
                            if let Some(v) = parser.get_int(c, &name) {
                                out_int = v as u32;
                            }
                            let cfg = song_config(c, this);
                            wr32(c, cfg.wrapping_add(field), out_int);
                        }
                        SongKey::Bpm => {
                            if let Some(v) = parser.get_float(c, &name) {
                                out_float = v.0;
                            }
                            let cfg = song_config(c, this);
                            wr32(c, cfg.wrapping_add(SONG_BPM), out_float);
                        }
                    }
                    break;
                }
            }
            let n = rd32(c, this.wrapping_add(MUSIC_NUM_SONGS));
            wr32(c, this.wrapping_add(MUSIC_NUM_SONGS), n.wrapping_add(1));
        }
        parser.close(c)?;
        Ok(())
    })
}

// --- Register adapter. -------------------------------------------------------------------------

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
pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x002b_28c0, a_music_player_ctor, "MusicPlayer_ctor")];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{elf_image, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;

    const GATE: u32 = DATA + 0x2fe0;
    const MAGIC: u32 = 0x5e20_00a2;
    const ENTRY: u32 = 0x002b_28c0;
    const SEEDS: u32 = 120;

    const CFG: u32 = DATA + 0x10000;
    const CFG_ALLOC_IDX: u32 = 0x00;
    const CFG_INI_SIZE: u32 = 0x04;
    const J_T0: u32 = DATA + 0x12000;
    const J_MEM_FREE: u32 = DATA + 0x12010;
    const RESULT: u32 = DATA + 0x12020;

    const INI_TEXT: u32 = DATA + 0x2_0000;
    const INI_BUF: u32 = DATA + 0x3_0000;
    const SELF: u32 = DATA + 0x14000;
    const CONFIGS: u32 = DATA + 0x20000;
    const CONFIG_STRIDE: u32 = 0x200;
    const STR_INF_PATH: u32 = DATA + 0x28080;
    const NEW_PTR: u32 = DATA + 0x29000;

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

    fn text_at(c: &mut Cpu, at: u32) -> String {
        let mut out = String::new();
        let mut p = at;
        loop {
            let b = c.bus.read8(p);
            if b == 0 {
                return out;
            }
            out.push(b as char);
            p = p.wrapping_add(1);
        }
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
    // The MPF buffer (tagged `MPF_ALLOC_TAG`) and the ini file buffer.
    gated_fake!(
        fake_operator_new,
        s10::OVERRIDE_00317E30 / f_00317e30__generated,
        |c| {
            let v = if c.g[A1][0] as u32 == MPF_ALLOC_TAG {
                NEW_PTR
            } else {
                INI_BUF
            };
            ret_v0(c, v);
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
        fake_bxfile_size,
        s10::OVERRIDE_00317F98 / f_00317f98__generated,
        |c| {
            let v = c.bus.read32(CFG + CFG_INI_SIZE);
            ret_v0(c, v);
        }
    );
    gated_fake!(
        fake_file_loadat,
        s14::OVERRIDE_003E1B68 / f_003e1b68__generated,
        |c| {
            let dst = c.g[A1][0] as u32;
            let n = c.bus.read32(CFG + CFG_INI_SIZE);
            for i in 0..n {
                let b = c.bus.read8(INI_TEXT.wrapping_add(i));
                c.bus.write8(dst.wrapping_add(i), b);
            }
            ret_v0(c, 0);
        }
    );
    gated_fake!(
        fake_mem_free,
        s10::OVERRIDE_00317E98 / f_00317e98__generated,
        |c| {
            let n = c.bus.read32(J_MEM_FREE);
            c.bus.write32(J_MEM_FREE, n.wrapping_add(1));
            let p = c.g[A0][0] as u32;
            c.bus.write32(J_MEM_FREE + 4, p);
            ret_v0(c, 0);
        }
    );

    // The old body's parser methods and libc leaves run for real, folded (nothing inside is
    // recorded, which also keeps the trace under its 4096-call cap): the typed side does the
    // same work in Rust with an owned `IniParser`. A producer reached inside a folded one runs
    // its body directly. The constructor and destructor are not folded: `music_map` drops their
    // entries, so their file, alloc and free calls still compare with `open` and `close`.
    const IN_FOLD: u32 = DATA + 0x12040;

    fn folded(c: &mut Cpu, body: fn(&mut Cpu)) {
        c.bus.write32(IN_FOLD, 1);
        fakes::fold(c, body);
        c.bus.write32(IN_FOLD, 0);
    }

    macro_rules! fold_fakes {
        ($(($fake:ident, $shard:ident, $slot:ident, $gen:ident)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($fake), ssx3_ee::$shard::$gen);
                    }
                    if c.bus.read32(IN_FOLD) != 0 {
                        return ssx3_ee::$shard::$gen(c);
                    }
                    folded(c, ssx3_ee::$shard::$gen);
                }
            )*
            fn hook_folds() {
                $(
                    hook(
                        std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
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
            f_002a7b08__generated
        ),
        (
            fold_find_section,
            s08,
            OVERRIDE_002A7BF8,
            f_002a7bf8__generated
        ),
        (
            fold_read_token,
            s08,
            OVERRIDE_002A7DA0,
            f_002a7da0__generated
        ),
        (
            fold_at_section_end,
            s08,
            OVERRIDE_002A7F90,
            f_002a7f90__generated
        ),
        (
            fold_get_string,
            s08,
            OVERRIDE_002A7FF8,
            f_002a7ff8__generated
        ),
        (
            fold_get_float,
            s08,
            OVERRIDE_002A8070,
            f_002a8070__generated
        ),
        (fold_get_int, s08, OVERRIDE_002A80D8, f_002a80d8__generated),
        (
            fold_strcasecmp,
            s15,
            OVERRIDE_0041AA88,
            f_0041aa88__generated
        ),
        (fold_strcpy, s15, OVERRIDE_004166F4, f_004166f4__generated),
    );

    fn arm(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
        macro_rules! h {
            ($shard:ident :: $slot:ident, $fake:ident) => {
                hook(
                    addr_of_mut!(ssx3_ee::$shard::$slot),
                    $fake,
                    prev_cell($fake),
                );
            };
        }
        h!(s08::OVERRIDE_002ADE88, fake_soundsys_ctor);
        h!(s07::OVERRIDE_0028B9B8, fake_bankmanager_ctor);
        h!(s08::OVERRIDE_002AA490, fake_streamsys_ctor);
        h!(s10::OVERRIDE_00317D70, fake_memman_alloc);
        h!(s10::OVERRIDE_00317E30, fake_operator_new);
        h!(s08::OVERRIDE_002B1A98, fake_song_config_ctor);
        h!(s10::OVERRIDE_00317F98, fake_bxfile_size);
        h!(s14::OVERRIDE_003E1B68, fake_file_loadat);
        h!(s10::OVERRIDE_00317E98, fake_mem_free);
        hook_folds();
        c.bus.write32(GATE, MAGIC);
    }

    /// The parser, libc and ini-file work the typed side does in Rust (not compared); the file
    /// size, allocation, load and free calls under the parser's constructor and destructor are.
    fn music_map(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        let t = r[0] as u32;
        if (0x0041_0000..0x0044_0000).contains(&t) || (0x002a_77f8..0x002a_8200).contains(&t) {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    /// `key = "value"` lines for the song keys, in the given order.
    fn song_lines(c: &mut Cpu, keys: &[u32], seed: u32) -> String {
        let mut out = String::new();
        for (i, k) in keys.iter().enumerate() {
            let name = text_at(c, *k);
            let n = seed.wrapping_add(i as u32);
            let value = if *k == STR_BPM {
                "120.5".to_string()
            } else if *k == STR_ADDTOFE {
                (1 + n % 2).to_string()
            } else if *k == STR_CATEGORY {
                ["0", "3", "4", "5", "7", "-1"][(n % 6) as usize].to_string()
            } else if [
                STR_TITLE,
                STR_ARTIST,
                STR_ALBUM,
                STR_PATHDATA,
                STR_MUSDATA,
                STR_LOOPDATA,
            ]
            .contains(k)
            {
                format!("\"v{n}\"")
            } else {
                (n * 7 % 90).to_string()
            };
            out.push_str(&format!("{name} = {value}\r\n"));
        }
        out
    }

    const SONG_KEY_ADDRS: [u32; 25] = [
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

    fn ini_text(c: &mut Cpu, seed: u32) -> String {
        let global = text_at(c, STR_GLOBAL);
        let base = text_at(c, STR_BASEPATH);
        let mut out = String::from("; music\r\n");
        if seed % 2 == 0 {
            out.push_str(&format!("[{global}]\r\n{base} = \"audio\\music\\\"\r\n"));
        }
        let all = SONG_KEY_ADDRS;
        let mut reversed = all;
        reversed.reverse();
        match seed % 8 {
            0 => {
                out.push_str("[SONG_A]\r\n");
                out.push_str(&song_lines(c, &all, seed));
            }
            1 => {
                out.push_str("[SONG_B]\r\n");
                out.push_str(&song_lines(c, &reversed, seed));
            }
            2 => {
                // The 64-song cap.
                for i in 0..66 {
                    out.push_str(&format!("[SONG_{i}]\r\n"));
                }
            }
            3 => {}
            4 => {
                out.push_str("[SONG_A]\r\n");
                out.push_str(&song_lines(c, &all[..5], seed));
                out.push_str("[SONG_B]\r\n");
                out.push_str(&song_lines(c, &all[5..], seed + 1));
            }
            5 => {
                // A second GLOBAL section is skipped by the outer loop.
                out.push_str(&format!("[{global}]\r\n"));
                out.push_str("[SONG_A]\r\n");
                out.push_str(&song_lines(c, &all, seed));
            }
            6 => {
                out.push_str("[SONG_A]\r\nFOO = 1\r\n");
            }
            _ => {
                let mut keys = all.to_vec();
                keys.push(STR_LOOPDATA);
                out.push_str("[SONG_A]\r\n");
                out.push_str(&song_lines(c, &keys, seed));
                out.push_str("FOO = 1\r\n");
            }
        }
        out
    }

    fn fixture(c: &mut Cpu, seed: u32) {
        let mut r: Rng = fakes::machine(c, seed, MAGIC as u64, 0);
        elf_image(c);
        c.pc = ENTRY;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * (seed & 0x1ff)));
        arm(c);
        put64(c, RESULT, 0);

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

        put32(c, CFG + CFG_ALLOC_IDX, 0);
        put64(c, J_T0, 0);
        put32(c, J_MEM_FREE, 0);
        put32(c, J_MEM_FREE + 4, 0);
        let text = ini_text(c, seed);
        write_cstr(c, INI_TEXT, text.as_bytes());
        put32(c, CFG + CFG_INI_SIZE, text.len() as u32);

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

    // The old body parses a real ini text (the ini constructor, readers and destructor run as
    // generated code; their entries and the libc calls under them are not compared, the file
    // size/alloc/load/free calls are). Branches: in-charge and not-in-charge (stack vtable copies
    // and this-adjust deltas), in-charge nonzero with low word zero; the GLOBAL section present
    // and absent (BASEPATH read); no sections, the 64-song cap, a repeated GLOBAL
    // section, one and two songs; every key (TITLE/ARTIST/ALBUM, ADDTOFE 1 and 2, CATEGORY
    // below, at and above 5 and negative, PATHDATA, MUSDATA, LOOPDATA once and twice, the 11 int
    // config keys, BPM, SEDVALUE, LOWPASS, DUCKTOLOOPS, PREVIEW, SONGBIG) and an unknown one;
    // return value. Not covered: a key whose value fails to read before the first success
    // (the old frame words were uninitialised there).
    #[test]
    fn music_player_ctor_boundary() {
        fakes::boundary_mapped(
            old_ctor,
            new_ctor,
            SEEDS,
            &|c, seed| fixture(c, seed),
            music_map,
            // The old `sscanf` (under `GetInt`/`GetFloat`) initialises newlib's stdio/reent
            // statics, which the owned-value parser never touches.
            &[0x0045_4000..0x0045_5000],
        );
    }
}
