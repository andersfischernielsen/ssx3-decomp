//! `soundsys_27` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-27`):
//! `CrowdAudio_ParseConfig`, `IniParser_ReadToken`, `PS2SoundManager_SetOutputMode`,
//! `SSXAudioSystem_OnCountdownEnter`, `Audio_OnDelayedSound` and
//! `SSXAudioSystem_RestartHandleSound`.
//!
//! The parser/audio-system/bank-monitor state stays in guest RAM at its address and layout
//! because other areas are still register-level; fields are accessed through named offsets.
//! Calls to every other function stay `gcall`s by address, so the call logs match the old
//! bodies' (same-unit calls included).
//!
//! `CrowdAudio_ParseConfig` (`0x002a7040`) is native: the ini reader is the owned
//! [`IniParser`] value (`soundsys_7`), the formatted keys (`TRICK%d`, ...) are Rust byte strings
//! from the owned `sprintf` and compared with `eq_ignore_ascii_case`, and each sample path is a
//! Rust byte string handed to `CrowdAudio_AddSampleFile`'s owned core
//! (`soundsys_25::crowd_audio_add_sample_file_value`, which lends the one `EAFile_LoadFile`
//! call its path). [`crowd_audio_parse_config_value`] is the core over an owned parser (what
//! `CrowdAudio_Load` calls); the installed adapter loads the guest parser object it is given and
//! stores it back. Where `IniParser_GetString` fails (no `=` after the key) the old body passed
//! its stale stack buffer on to `CrowdAudio_AddSampleFile`; the native code passes the last
//! string a successful read produced (empty at first), and the boundary test keeps off that path.
//!
//! `PS2SoundManager_SetOutputMode` (`0x002a8d90`) is native: the options record is an owned
//! `ssx3_game_sys::snd::SndOptions` from `snd::get_config_value`, patched in Rust and applied
//! with `snd::set_config_value` (no scratch frame, no `SND_GetConfig`/`SND_SetConfig` guest
//! calls); mode 3 also calls `SNDENC_InstallDts`.
//!
//! The other installed functions use no guest-stack scratch. Floats: none of the installed
//! functions performs FPU arithmetic; `SSXAudioSystem_RestartHandleSound` preserves the old
//! `clear f12` (`mtc1 $0,$f12`) on the non-playing `BankMonitor_StopHandle` path and leaves
//! f12/f13 untouched elsewhere. Not reproduced on purpose: cycle charges, stack frames and
//! saved registers, event delivery at the parser loop back edge, the stale argument/FPU register lanes left for callees that do
//! not read them, and `v0` leftovers of void functions. Kernel services: none (the sound-lock
//! calls are guest calls by address).

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use crate::guest::Addr;
use crate::soundsys_25::crowd_audio_add_sample_file_value;
use crate::soundsys_7::IniParser;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_sys::printf::{sprintf_guest_format, Arg};
use ssx3_game_sys::snd::{get_config_value, set_config_value};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const INI_SKIP_WHITESPACE: u32 = 0x002a_78f8;
const INI_GET_CHAR: u32 = 0x002a_78e0;
const SNDENC_INSTALL_DTS: u32 = 0x003b_c930;
const SND_LOCK: u32 = 0x003b_58a0;
const SND_HANDLE_IS_DONE: u32 = 0x003b_8ab8;
const SND_UNLOCK: u32 = 0x003b_58d8;
const BANK_MONITOR_STOP_HANDLE: u32 = 0x002a_d5f0;
const SSX_AUDIO_SYSTEM_GET_CHANNEL_GAIN_PTR: u32 = 0x0028_7968;
const AUDIO_PLAY_PUSHED_SOUND: u32 = 0x0029_06b8;
const MEMSET: u32 = 0x0041_6210;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `IniParser`: the current cursor pointer (`+8`) and the token buffer (`+0xc`).
const INI_CURSOR: u32 = 0x8;
const INI_TOKEN: u32 = 0xc;

/// `CrowdAudio_ParseConfig`: the crowd system's per-source tables start at `+0x1c`; entries
/// are 0x54 bytes apart. The legacy format strings/keys (`.rodata`).
const CROWD_SFX_BASE: u32 = 0x1c;
const CROWD_SAMPLE_STRIDE: u32 = 0x54;
const CROWD_F_34: u32 = 0x34;
const CROWD_F_4C: u32 = 0x4c;
const CROWD_F_64: u32 = 0x64;
const CROWD_F_68: u32 = 0x68;
const CROWD_F_6C: u32 = 0x6c;
const CROWD_FMT_1C: u32 = 0x004a_3708;
const CROWD_FMT_34: u32 = 0x004a_3710;
const CROWD_FMT_4C: u32 = 0x0048_3118;
const CROWD_FMT_64: u32 = 0x0048_3128;
const CROWD_FMT_68: u32 = 0x004a_3718;
const CROWD_FMT_6C: u32 = 0x0048_3138;

/// `SSXAudioSystem` / global bank system (`gp+0x574`): the monitor (`+0`), push-bank array
/// (`+4`), push-sample array (`+8`), the sound-root holder (`+0x118`) whose first word is the
/// root monitor, and the restart handle (`+0x5fcc`).
const GP_BANK_SYS: u32 = 0x574;
const SYS_MONITOR: u32 = 0x0;
const SYS_PUSH_BANK: u32 = 0x4;
const SYS_PUSH_SAMPLE: u32 = 0x8;
const SYS_SND_ROOT: u32 = 0x118;
const SYS_HANDLE_SOUND: u32 = 0x5fcc;

/// `BankMonitor` / `cSndPlayOpts` queue layout (`queue = monitor + 0x1d8`).
const MON_QUEUE: u32 = 0x1d8;
const MON_TEMPLATE: u32 = 0x1dc;
const MON_COUNT: u32 = 0x1f4;
const MON_HANDLES: u32 = 0x1fc;
const MON_GAINS: u32 = 0x214;
const Q_RECORDS: u32 = 0x20;
const Q_COUNT: u32 = 0x1c;
const Q_TABLE_34: u32 = 0x34;
const Q_TABLE_38: u32 = 0x38;
const Q_TABLE_3C: u32 = 0x3c;
const Q_TABLE_60: u32 = 0x60;
const Q_TABLE_64: u32 = 0x64;
const Q_TABLE_68: u32 = 0x68;
const Q_TABLE_6C: u32 = 0x6c;
const Q_TABLE_70: u32 = 0x70;
const Q_TABLE_74: u32 = 0x74;
const Q_TABLE_78: u32 = 0x78;
const Q_TABLE_7C: u32 = 0x7c;
const Q_TABLE_80: u32 = 0x80;
const Q_TABLE_84: u32 = 0x84;

/// `Audio_OnDelayedSound` request fields (`req` in a1): gain (`+0x18`), bank (`+0x1c`),
/// sample (`+0x20`), volume (`+0x24`).
const REQ_GAIN: u32 = 0x18;
const REQ_BANK: u32 = 0x1c;
const REQ_SAMPLE: u32 = 0x20;
const REQ_VOLUME: u32 = 0x24;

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
fn gp32(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

/// Call `target` with the eight argument registers prepared directly as 64-bit words
/// (`a0..a3`, `t0..t3`) and return its whole 64-bit `v0`; unspecified lanes are zero.
fn call_words(c: &mut Cpu, target: u32, args: &[u64]) -> R<u64> {
    for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
        c.g[reg][0] = args.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// `table[count] = value` with a fresh count/pointer read (and the 16-byte `0x70` table's
/// extra word offset), as each old store does.
fn queue_store(
    c: &mut Cpu,
    monitor: u32,
    queue: u32,
    table: u32,
    shift: u32,
    extra: u32,
    value: u32,
) {
    let count = rd32(c, monitor.wrapping_add(MON_COUNT));
    let ptr = rd32(c, queue.wrapping_add(table));
    let at = count
        .wrapping_shl(shift)
        .wrapping_add(ptr)
        .wrapping_add(extra);
    wr32(c, at, value);
}

/// The shared push-entry prologue of `Audio_OnDelayedSound` and
/// `SSXAudioSystem_RestartHandleSound`: bump the monitor count, copy the 24-byte template
/// into the new record, clear its side tables, `memset` its key slot and fill the option
/// words (`0x60`..`0x7c`).
fn push_common_entry(c: &mut Cpu, monitor: u32) -> R<()> {
    let queue = monitor.wrapping_add(MON_QUEUE);
    let bumped = rd32(c, monitor.wrapping_add(MON_COUNT)).wrapping_add(1);
    wr32(c, monitor.wrapping_add(MON_COUNT), bumped);
    let count = rd32(c, monitor.wrapping_add(MON_COUNT));
    let records = rd32(c, queue.wrapping_add(Q_RECORDS));
    let dest = records.wrapping_add(count.wrapping_mul(0x18));
    // Load the whole template before storing any of it (old ldl/ldr then sdl/sdr pairs).
    let q0 = Addr(monitor.wrapping_add(MON_TEMPLATE)).read_u64_unaligned(c);
    let q1 = Addr(monitor.wrapping_add(MON_TEMPLATE + 8)).read_u64_unaligned(c);
    let q2 = Addr(monitor.wrapping_add(MON_TEMPLATE + 0x10)).read_u64_unaligned(c);
    Addr(dest).write_u64_unaligned(c, q0);
    Addr(dest.wrapping_add(8)).write_u64_unaligned(c, q1);
    Addr(dest.wrapping_add(0x10)).write_u64_unaligned(c, q2);
    // Inline handle array entry = 0.
    let count = rd32(c, monitor.wrapping_add(MON_COUNT));
    wr32(
        c,
        monitor
            .wrapping_add(count.wrapping_shl(2))
            .wrapping_add(MON_HANDLES),
        0,
    );
    // Table 0x34 entry = 0.
    let count = rd32(c, monitor.wrapping_add(MON_COUNT));
    let t34 = rd32(c, queue.wrapping_add(Q_TABLE_34));
    wr32(c, t34.wrapping_add(count.wrapping_shl(2)), 0);
    // Table 0x38 entry = sign-extended first byte of the new record.
    let count_a = rd32(c, monitor.wrapping_add(MON_COUNT));
    let count_b = rd32(c, monitor.wrapping_add(MON_COUNT));
    let records_38 = rd32(c, queue.wrapping_add(Q_RECORDS));
    let idx4 = count_a.wrapping_shl(2);
    let rec_off = count_b.wrapping_mul(0x18);
    let t38 = rd32(c, queue.wrapping_add(Q_TABLE_38));
    let first = c.lb(records_38.wrapping_add(rec_off)) as u32;
    wr32(c, t38.wrapping_add(idx4), first);
    // Table 0x3c entry = 0.
    let count = rd32(c, monitor.wrapping_add(MON_COUNT));
    let t3c = rd32(c, queue.wrapping_add(Q_TABLE_3C));
    wr32(c, t3c.wrapping_add(count.wrapping_shl(2)), 0);
    // memset(monitor + 0x218 + 8 * count, 0, 8).
    let count = rd32(c, monitor.wrapping_add(MON_COUNT));
    let slot = queue.wrapping_add(count.wrapping_shl(3)).wrapping_add(0x40);
    gcall(c, MEMSET, [slot, 0, 8])?;
    for off in [Q_TABLE_60, Q_TABLE_64, Q_TABLE_68, Q_TABLE_6C] {
        queue_store(c, monitor, queue, off, 2, 0, 0);
    }
    queue_store(c, monitor, queue, Q_TABLE_70, 4, 4, 0);
    queue_store(c, monitor, queue, Q_TABLE_70, 4, 0, 0x64);
    queue_store(c, monitor, queue, Q_TABLE_70, 4, 8, 0x5a);
    queue_store(c, monitor, queue, Q_TABLE_70, 4, 0xc, 0x32);
    queue_store(c, monitor, queue, Q_TABLE_74, 2, 0, 0);
    queue_store(c, monitor, queue, Q_TABLE_80, 2, 0, 0);
    queue_store(c, monitor, queue, Q_TABLE_84, 2, 0, 0);
    queue_store(c, monitor, queue, Q_TABLE_78, 2, 0, 0x7f);
    queue_store(c, monitor, queue, Q_TABLE_7C, 2, 0, 1);
    Ok(())
}

/// The clamped-volume tail (`b_290630`): reload the volume word at `table38[queue_count]`;
/// below 127 return its unsigned low byte, otherwise 127.
fn clamp_tail(c: &mut Cpu, queue: u32, table38: u32) -> u32 {
    let qc = rd32(c, queue.wrapping_add(Q_COUNT));
    let at = table38.wrapping_add(qc.wrapping_shl(2));
    let value = c.lw(at);
    if (value as i64) < 127 {
        let qc2 = rd32(c, queue.wrapping_add(Q_COUNT));
        let at2 = table38.wrapping_add(qc2.wrapping_shl(2));
        c.lbu(at2) as u32
    } else {
        0x7f
    }
}

/// The monitor's record-byte clamp: compute the new record address and the clamped
/// volume byte (negative -> 0, 0..126 -> low byte, >=127 -> 127), with the old fresh
/// count/pointer reads.
fn clamp_record(c: &mut Cpu, monitor: u32, queue: u32) -> (u32, u32) {
    let count_a = rd32(c, monitor.wrapping_add(MON_COUNT));
    let qc = rd32(c, queue.wrapping_add(Q_COUNT));
    let table38 = rd32(c, queue.wrapping_add(Q_TABLE_38));
    let rec_off = count_a.wrapping_mul(0x18);
    let records = rd32(c, queue.wrapping_add(Q_RECORDS));
    let at = table38.wrapping_add(qc.wrapping_shl(2));
    let value = c.lw(at);
    let record = rec_off.wrapping_add(records);
    let byte = if (value as i64) < 127 {
        let qc2 = rd32(c, queue.wrapping_add(Q_COUNT));
        let at2 = table38.wrapping_add(qc2.wrapping_shl(2));
        let value2 = c.lw(at2);
        if (value2 as i64) < 0 {
            0
        } else {
            clamp_tail(c, queue, table38)
        }
    } else {
        clamp_tail(c, queue, table38)
    };
    (record, byte)
}

// --- CrowdAudio_ParseConfig. -------------------------------------------------------------------

/// `void CrowdAudio_ParseConfig(CrowdAudio* self, IniParser* parser)` (0x2a7040): the parser
/// object at `parser` read into an owned [`IniParser`], parsed by
/// [`crowd_audio_parse_config_value`] and stored back.
pub fn crowd_audio_parse_config(c: &mut Cpu, this: u32, parser: u32) -> R<()> {
    let mut ini = IniParser::load(c, parser);
    crowd_audio_parse_config_value(c, this, &mut ini)?;
    ini.store(c, parser);
    Ok(())
}

/// `CrowdAudio_ParseConfig` over an owned parser: read the per-index keys `TRICK<n>`, `FALL<n>`,
/// `ANTICIPATE<n>` (sample paths, `+0x1c`, `+0x34`, `+0x4c` of source `n - 1`) and `ATTACK<n>`,
/// `DECAY<n>`, `MAXBEND<n>` (floats, `+0x64`, `+0x68`, `+0x6c`), `n` in 1..=3, until the section
/// ends. Keys that match no index are skipped (their value tokens are read as keys, as the old
/// body did).
pub fn crowd_audio_parse_config_value(c: &mut Cpu, this: u32, parser: &mut IniParser) -> R<()> {
    let formats = [
        CROWD_FMT_1C,
        CROWD_FMT_34,
        CROWD_FMT_4C,
        CROWD_FMT_64,
        CROWD_FMT_68,
        CROWD_FMT_6C,
    ];
    // The old frame's string buffer: the last path `IniParser_GetString` produced.
    let mut path: Vec<u8> = Vec::new();
    while !parser.at_section_end(c) {
        let token = parser.read_token(c).to_vec();
        for index in 0..3u32 {
            let mut matched = None;
            for (which, &format) in formats.iter().enumerate() {
                let key = sprintf_guest_format(c, format, &[Arg::Int(u64::from(index + 1))]);
                if token.eq_ignore_ascii_case(&key) {
                    matched = Some(which);
                    break;
                }
            }
            let Some(which) = matched else { continue };
            let source = this.wrapping_add(index.wrapping_mul(CROWD_SAMPLE_STRIDE));
            match which {
                0..=2 => {
                    let field = [CROWD_SFX_BASE, CROWD_F_34, CROWD_F_4C][which];
                    if let Some(read) = parser.get_string(c, &token) {
                        path = read;
                    }
                    crowd_audio_add_sample_file_value(c, source.wrapping_add(field), &path, 0)?;
                }
                _ => {
                    let field = [CROWD_F_64, CROWD_F_68, CROWD_F_6C][which - 3];
                    if let Some(value) = parser.get_float(c, &token) {
                        wr32(c, source.wrapping_add(field), value.0);
                    }
                }
            }
            break;
        }
    }
    Ok(())
}

// --- IniParser_ReadToken. ----------------------------------------------------------------------

/// `char* IniParser_ReadToken(IniParser* self)` (0x2a7da0): skip whitespace, then copy
/// characters up to NUL, space, tab, LF or CR into `self+0xc`, NUL-terminate and return
/// `self+0xc`.
pub fn ini_parser_read_token(c: &mut Cpu, parser: u32) -> R<u32> {
    let _ = gcall(c, INI_SKIP_WHITESPACE, [parser])?;
    let buffer = parser.wrapping_add(INI_TOKEN);
    let mut count: u32 = 0;
    loop {
        let cursor = rd32(c, parser.wrapping_add(INI_CURSOR));
        let ch = c.lb(cursor) as i64;
        if ch == 0 || ch == 0x20 || ch == 9 || ch == 10 || ch == 13 {
            break;
        }
        let v = gcall(c, INI_GET_CHAR, [parser])?;
        c.sb(buffer.wrapping_add(count), v as u64);
        count = count.wrapping_add(1);
    }
    c.sb(buffer.wrapping_add(count), 0);
    Ok(buffer)
}

// --- PS2SoundManager_SetOutputMode. ------------------------------------------------------------

/// Option record fields `PS2SoundManager_SetOutputMode` writes (byte offsets in `SndOptions`).
mod opt {
    pub const SAMPLES_28: usize = 0x28;
    pub const RATE_2A: usize = 0x2a;
    pub const RATE_2C: usize = 0x2c;
    pub const FORMAT_2E: usize = 0x2e;
    pub const FORMAT_2F: usize = 0x2f;
    pub const FORMAT_30: usize = 0x30;
    pub const FLAG_3F: usize = 0x3f;
    pub const FLAG_40: usize = 0x40;
    pub const FLAG_41: usize = 0x41;
    pub const MODE_47: usize = 0x47;
    pub const MODE_49: usize = 0x49;
    pub const MODE_4C: usize = 0x4c;
    pub const LEVEL_4E: usize = 0x4e;
    pub const LEVEL_50: usize = 0x50;
    pub const LEVEL_52: usize = 0x52;
    pub const LEVEL_54: usize = 0x54;
    pub const LEVEL_56: usize = 0x56;
    pub const LEVEL_58: usize = 0x58;
}

/// `int PS2SoundManager_SetOutputMode(PS2SoundManager* self, int mode)` (0x2a8d90): read the
/// sound config, fill the output-mode option fields for `mode` (0..3), install DTS on mode 3
/// and write the config back; store the mode at `self+8` and return 1 (unchanged) or 2
/// (reconfigured). The options record is an owned value (module note).
pub fn ps2_sound_manager_set_output_mode(c: &mut Cpu, this: u32, mode: u64) -> R<u32> {
    let (mut o, _caps) = get_config_value(c)?;
    // Initial option fields (written before the mode branch).
    o.set_u16(opt::RATE_2A, 0x8ca0);
    o.set_u16(opt::RATE_2C, 0x5dc0);
    o.set_u8(opt::FLAG_41, 0x32);
    o.set_u16(opt::SAMPLES_28, 0x14);
    o.set_u8(opt::FLAG_3F, 0);
    o.set_u8(opt::FLAG_40, 0x32);
    if mode == 2 {
        // 0x2a8e5c
        let stored = c.lw(this.wrapping_add(8));
        if stored != mode {
            // 0x2a8e70: switch to mode 1
            wr32(c, this.wrapping_add(8), 1);
            o.set_u8(opt::FORMAT_2E, 0x10);
            o.set_u8(opt::FORMAT_2F, 0x08);
            o.set_u8(opt::FORMAT_30, 0x30);
            o.set_u8(opt::MODE_49, 0x01);
            o.set_u8(opt::MODE_47, mode as u8);
            o.set_u8(opt::MODE_4C, 0x06);
            o.set_u16(opt::LEVEL_4E, 0x48);
            o.set_u16(opt::LEVEL_50, 0x140);
            o.set_u16(opt::LEVEL_52, 0x44);
            o.set_u16(opt::LEVEL_54, 0x28);
            o.set_u16(opt::LEVEL_56, 0x120);
            o.set_u16(opt::LEVEL_58, 0x24);
            set_config_value(c, &o)?;
            return Ok(2);
        }
        return Ok(1);
    }
    // 0x2a8de4: signed 64-bit comparisons on the full mode register.
    if (mode as i64) < 3 {
        if (mode as i64) < 0 {
            set_config_value(c, &o)?;
            return Ok(2);
        }
        // 0x2a8df8 / 0x2a8ed4
        let stored_word = c.lw(this.wrapping_add(8));
        if stored_word == 2 {
            return Ok(1);
        }
        // 0x2a8ee0: mode 0/1 (or any other <3 value with stored != 2)
        o.set_u8(opt::FORMAT_2E, 0x10);
        wr32(c, this.wrapping_add(8), 1);
        o.set_u8(opt::FORMAT_2F, 0x08);
        o.set_u8(opt::FORMAT_30, 0x30);
        o.set_u8(opt::MODE_49, 0x01);
        o.set_u8(opt::MODE_47, 0x02);
        o.set_u8(opt::MODE_4C, 0x03);
        o.set_u16(opt::LEVEL_4E, 0x28);
        o.set_u16(opt::LEVEL_50, 0x120);
        o.set_u16(opt::LEVEL_52, 0x24);
        set_config_value(c, &o)?;
        return Ok(2);
    }
    // 0x2a8e00: mode >= 3
    if mode != 3 {
        set_config_value(c, &o)?;
        return Ok(2);
    }
    // mode == 3
    let stored_word = c.lw(this.wrapping_add(8));
    if stored_word == 1 {
        return Ok(1);
    }
    // 0x2a8e14
    o.set_u8(opt::FORMAT_2E, 0x10);
    o.set_u8(opt::FORMAT_2F, 0x08);
    o.set_u8(opt::FORMAT_30, 0x18);
    o.set_u8(opt::MODE_47, 0x04);
    o.set_u8(opt::MODE_4C, mode as u8);
    o.set_u16(opt::LEVEL_4E, 0x28);
    o.set_u16(opt::LEVEL_50, 0x120);
    o.set_u16(opt::LEVEL_52, 0x24);
    o.set_u8(opt::MODE_49, 0x02);
    let _ = call_words(c, SNDENC_INSTALL_DTS, &[0x18])?;
    wr32(c, this.wrapping_add(8), 2);
    set_config_value(c, &o)?;
    Ok(2)
}

// --- SSXAudioSystem_OnCountdownEnter. ----------------------------------------------------------

/// `void SSXAudioSystem_OnCountdownEnter(void* arg)` (0x29c418): empty hook.
pub fn oc817_ssx_audio_system_on_countdown_enter(c: &mut Cpu) {
    ret(c);
}

// --- Audio_OnDelayedSound. ---------------------------------------------------------------------

/// `bool Audio_OnDelayedSound(void* ev, Request* req)` (0x290018): claim the next
/// bank-monitor voice slot through the global bank system (`gp+0x574`), copy the play-option
/// template, fill the push tables from the request (bank `+0x1c`, sample `+0x20`, gain
/// `+0x18`, volume `+0x24`), clamp the volume into the new record's byte and play the
/// pushed sound. Returns 1.
pub fn audio_on_delayed_sound(c: &mut Cpu, req64: u64) -> R<u32> {
    let req = req64 as u32;
    let gp = gp32(c);
    let bank_sys = rd32(c, gp.wrapping_add(GP_BANK_SYS));
    let monitor = rd32(c, bank_sys.wrapping_add(SYS_MONITOR));
    let req_bank = rd32(c, req.wrapping_add(REQ_BANK));
    let req_sample = rd32(c, req.wrapping_add(REQ_SAMPLE));
    push_common_entry(c, monitor)?;
    // pushBank[count] and pushSample[count] through the captured bank system.
    let monitor_b = rd32(c, bank_sys.wrapping_add(SYS_MONITOR));
    let push_bank = rd32(c, bank_sys.wrapping_add(SYS_PUSH_BANK));
    let count = rd32(c, monitor_b.wrapping_add(MON_COUNT));
    wr32(c, push_bank.wrapping_add(count.wrapping_shl(2)), req_bank);
    let monitor_s = rd32(c, bank_sys.wrapping_add(SYS_MONITOR));
    let push_sample = rd32(c, bank_sys.wrapping_add(SYS_PUSH_SAMPLE));
    let count = rd32(c, monitor_s.wrapping_add(MON_COUNT));
    wr32(
        c,
        push_sample.wrapping_add(count.wrapping_shl(2)),
        req_sample,
    );
    // gains[count] = req->+0x18 through the fresh global pointer.
    let gp = gp32(c);
    let bank_sys_gain = rd32(c, gp.wrapping_add(GP_BANK_SYS));
    let gain_value = rd32(c, req.wrapping_add(REQ_GAIN));
    let monitor_g = rd32(c, bank_sys_gain.wrapping_add(SYS_MONITOR));
    let count = rd32(c, monitor_g.wrapping_add(MON_COUNT));
    let gains = rd32(c, monitor_g.wrapping_add(MON_GAINS));
    wr32(c, gains.wrapping_add(count.wrapping_shl(2)), gain_value);
    // table38[count] = req->+0x24 (raw volume word), then clamp it into the record byte.
    let gp = gp32(c);
    let bank_sys_vol = rd32(c, gp.wrapping_add(GP_BANK_SYS));
    let req_vol = rd32(c, req.wrapping_add(REQ_VOLUME));
    let monitor_v = rd32(c, bank_sys_vol.wrapping_add(SYS_MONITOR));
    let count = rd32(c, monitor_v.wrapping_add(MON_COUNT));
    let queue_v = monitor_v.wrapping_add(MON_QUEUE);
    let t38 = rd32(c, queue_v.wrapping_add(Q_TABLE_38));
    wr32(c, t38.wrapping_add(count.wrapping_shl(2)), req_vol);
    let (record, byte) = clamp_record(c, monitor_v, queue_v);
    c.sb(record, byte as u64);
    // Play through the fresh global pointer.
    let gp = gp32(c);
    let bank_sys_play = rd32(c, gp.wrapping_add(GP_BANK_SYS));
    let _ = gcall(c, AUDIO_PLAY_PUSHED_SOUND, [bank_sys_play])?;
    Ok(1)
}

// --- SSXAudioSystem_RestartHandleSound. --------------------------------------------------------

/// `void SSXAudioSystem_RestartHandleSound(SSXAudioSystem* self)` (0x291438): if the held
/// handle is done, restart the thunder sound: push bank 8 / sample 16 into the monitor
/// queue, attach the channel-5 gain to the root monitor's record, play and store the new
/// handle at `self+0x5fcc`.
pub fn ssx_audio_system_restart_handle_sound(c: &mut Cpu, this64: u64) -> R<u64> {
    let this = this64 as u32;
    let _ = call_words(c, SND_LOCK, &[this64])?;
    let handle_word = c.lw(this.wrapping_add(SYS_HANDLE_SOUND));
    let _ = call_words(c, SND_HANDLE_IS_DONE, &[handle_word])?;
    let done = c.g[V0][0] != 0;
    let _ = call_words(c, SND_UNLOCK, &[])?;
    if !done {
        // 0x291474: stop the old handle on the root monitor queue, clearing f12.
        let holder = rd32(c, this.wrapping_add(SYS_SND_ROOT));
        let handle2 = c.lw(this.wrapping_add(SYS_HANDLE_SOUND));
        let root_mon = rd32(c, holder);
        let queue = root_mon.wrapping_add(MON_QUEUE);
        c.f[12] = 0;
        let _ = call_words(c, BANK_MONITOR_STOP_HANDLE, &[sx(queue), handle2, 1])?;
    }
    let monitor = rd32(c, this.wrapping_add(SYS_MONITOR));
    push_common_entry(c, monitor)?;
    // pushBank[count] = 8; pushSample[count] = 0x10.
    let monitor_b = rd32(c, this.wrapping_add(SYS_MONITOR));
    let push_bank = rd32(c, this.wrapping_add(SYS_PUSH_BANK));
    let count = rd32(c, monitor_b.wrapping_add(MON_COUNT));
    wr32(c, push_bank.wrapping_add(count.wrapping_shl(2)), 8);
    let monitor_s = rd32(c, this.wrapping_add(SYS_MONITOR));
    let push_sample = rd32(c, this.wrapping_add(SYS_PUSH_SAMPLE));
    let count = rd32(c, monitor_s.wrapping_add(MON_COUNT));
    wr32(c, push_sample.wrapping_add(count.wrapping_shl(2)), 0x10);
    // The root holder is read before the gain call (the old delay-slot load).
    let holder = rd32(c, this.wrapping_add(SYS_SND_ROOT));
    let gain = call_words(c, SSX_AUDIO_SYSTEM_GET_CHANNEL_GAIN_PTR, &[this64, 5, 0])?;
    let root_mon = rd32(c, holder);
    let count = rd32(c, root_mon.wrapping_add(MON_COUNT));
    let gains = rd32(c, root_mon.wrapping_add(MON_GAINS));
    wr32(c, gains.wrapping_add(count.wrapping_shl(2)), gain as u32);
    let played = call_words(c, AUDIO_PLAY_PUSHED_SOUND, &[this64])?;
    wr32(c, this.wrapping_add(SYS_HANDLE_SOUND), played as u32);
    Ok(played)
}

// --- Register adapters. ------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_crowd_audio_parse_config(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_audio_parse_config(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_ini_parser_read_token(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ini_parser_read_token(c, arg(c, 0));
    done_u32(c, ra, r);
}

fn a_ps2_sound_manager_set_output_mode(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_sound_manager_set_output_mode(c, arg(c, 0), arg64(c, 1));
    done_u32(c, ra, r);
}

fn a_oc817_ssx_audio_system_on_countdown_enter(c: &mut Cpu) {
    oc817_ssx_audio_system_on_countdown_enter(c);
}

fn a_audio_on_delayed_sound(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = audio_on_delayed_sound(c, arg64(c, 1));
    done_u32(c, ra, r);
}

fn a_ssx_audio_system_restart_handle_sound(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_restart_handle_sound(c, arg64(c, 0));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002a_7040,
        a_crowd_audio_parse_config,
        "CrowdAudio_ParseConfig",
    ),
    (0x002a_7da0, a_ini_parser_read_token, "IniParser_ReadToken"),
    (
        0x002a_8d90,
        a_ps2_sound_manager_set_output_mode,
        "PS2SoundManager_SetOutputMode",
    ),
    (
        0x0029_c418,
        a_oc817_ssx_audio_system_on_countdown_enter,
        "SSXAudioSystem_OnCountdownEnter",
    ),
    (
        0x0029_0018,
        a_audio_on_delayed_sound,
        "Audio_OnDelayedSound",
    ),
    (
        0x0029_1438,
        a_ssx_audio_system_restart_handle_sound,
        "SSXAudioSystem_RestartHandleSound",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    const GATE: u32 = DATA + 0x2480;
    const MAGIC: u32 = 0x5e20_0039;
    const RES: u32 = DATA + 0x3f000;

    // General fake configuration / journals (DATA + 0x10000 .. 0x14000).
    const CFG: u32 = DATA + 0x10000;
    const CFG_DONE64: u32 = CFG;
    const CFG_GAIN: u32 = CFG + 0x08;
    const CFG_PLAY64: u32 = CFG + 0x10;
    const CFG_GAIN_MUTATE: u32 = CFG + 0x18;
    const CFG_EA_CTR: u32 = CFG + 0x20;
    const CFG_DEFAULT_CAPS: u32 = CFG + 0x24;
    /// The names `EAFile_LoadFile` was asked for (0x40 bytes each, NUL included).
    const J_LOAD: u32 = DATA + 0x14000;
    /// The gate of the folded parser callees (the old side runs them for real, unlogged).
    const FGATE: u32 = DATA + 0x2488;
    const FMAGIC: u32 = 0x5e20_0049;
    const MON_TABLE_238: u32 = 0x238;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn answer64(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*
        };
    }

    gated_fakes! {
        // --- IniParser_ReadToken fixtures. ---
        fake_ini_skip_whitespace s08 OVERRIDE_002A78F8 f_002a78f8__generated |c| {
            answer(c, 1)
        };
        fake_ini_get_char s08 OVERRIDE_002A78E0 f_002a78e0__generated |c| {
            let parser = c.g[A0][0] as u32;
            let cur = c.bus.read32(parser.wrapping_add(INI_CURSOR));
            let ch = c.lb(cur);
            c.bus.write32(parser.wrapping_add(INI_CURSOR), cur.wrapping_add(1));
            answer64(c, ch)
        };
        // --- PS2SoundManager_SetOutputMode / CrowdAudio_ParseConfig fixtures. ---
        fake_snd_default_config s13 OVERRIDE_003C0C90 f_003c0c90__generated |c| {
            let v = c.bus.read32(CFG_DEFAULT_CAPS);
            answer(c, v)
        };
        fake_snd_apply_config s13 OVERRIDE_003C0E28 f_003c0e28__generated |c| {
            answer(c, 0)
        };
        fake_sndenc_install_dts s13 OVERRIDE_003BC930 f_003bc930__generated |c| {
            answer(c, 0)
        };
        // --- Audio_OnDelayedSound / RestartHandleSound fixtures. ---
        fake_memset s15 OVERRIDE_00416210 f_00416210__generated |c| {
            let dest = c.g[A0][0] as u32;
            let val = c.g[A1][0] as u32 as u8;
            let len = c.g[A2][0] as u32;
            for i in 0..len.min(0x100) {
                c.bus.write8(dest.wrapping_add(i), val);
            }
            answer(c, dest)
        };
        fake_audio_play_pushed_sound s07 OVERRIDE_002906B8 f_002906b8__generated |c| {
            let v = c.bus.read64(CFG_PLAY64);
            answer64(c, v)
        };
        fake_snd_lock s13 OVERRIDE_003B58A0 f_003b58a0__generated |c| {
            answer(c, 0)
        };
        fake_snd_handle_is_done s13 OVERRIDE_003B8AB8 f_003b8ab8__generated |c| {
            let v = c.bus.read64(CFG_DONE64);
            answer64(c, v)
        };
        fake_snd_unlock s13 OVERRIDE_003B58D8 f_003b58d8__generated |c| {
            answer(c, 0)
        };
        fake_bank_monitor_stop_handle s08 OVERRIDE_002AD5F0 f_002ad5f0__generated |c| {
            answer(c, 0)
        };
        fake_get_channel_gain_ptr s07 OVERRIDE_00287968 f_00287968__generated |c| {
            let this = c.g[A0][0] as u32;
            let mutate = c.bus.read32(CFG_GAIN_MUTATE);
            if mutate != 0 {
                c.bus.write32(this.wrapping_add(SYS_SND_ROOT), mutate);
            }
            let v = c.bus.read32(CFG_GAIN);
            answer(c, v)
        };
    }

    thread_local! {
        static FOLD_DEPTH: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }

    /// `fakes::fold`, except inside a fold already (a folded producer calling another one: the
    /// inner call is part of the outer one's unlogged subtree and runs as it is).
    fn fold_once(c: &mut Cpu, body: fn(&mut Cpu)) {
        if FOLD_DEPTH.with(|d| d.get()) > 0 {
            return body(c);
        }
        FOLD_DEPTH.with(|d| d.set(1));
        fakes::fold(c, body);
        FOLD_DEPTH.with(|d| d.set(0));
    }

    /// Producers the typed side folds into Rust (the owned parser, `sprintf`, `strcasecmp`): the
    /// old body runs them for real and they are left out of the call comparison.
    macro_rules! fold_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(FGATE) != FMAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    fold_once(c, ssx3_ee::$shard::$gen)
                }
            )*

            fn hook_folds() {
                $(hook(
                    std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                    $name,
                    prev_cell($name),
                );)*
            }
        };
    }

    fold_fakes! {
        fold_read_token s08 OVERRIDE_002A7DA0 f_002a7da0__generated;
        fold_get_string s08 OVERRIDE_002A7FF8 f_002a7ff8__generated;
        fold_get_float s08 OVERRIDE_002A8070 f_002a8070__generated;
        fold_at_section_end s08 OVERRIDE_002A7F90 f_002a7f90__generated;
        fold_find_section s08 OVERRIDE_002A7BF8 f_002a7bf8__generated;
        fold_sprintf s15 OVERRIDE_00417828 f_00417828__generated;
        fold_strcasecmp s15 OVERRIDE_0041AA88 f_0041aa88__generated;
    }

    /// `EAFile_LoadFile(name, flags)` for the parse tests: journal the name text; every third
    /// call fails (answers 0).
    fn fold_ea_load_file(c: &mut Cpu) {
        if c.bus.read32(FGATE) != FMAGIC {
            return fall_back(
                c,
                prev_cell(fold_ea_load_file),
                ssx3_ee::s14::f_003e1908__generated,
            );
        }
        let n = c.bus.read32(CFG_EA_CTR);
        c.bus.write32(CFG_EA_CTR, n.wrapping_add(1));
        let name = c.g[A0][0] as u32;
        let at = J_LOAD.wrapping_add(0x40 * (n % 32));
        for i in 0..0x3fu32 {
            let b = c.bus.read8(name.wrapping_add(i));
            c.bus.write8(at.wrapping_add(i), b);
            if b == 0 {
                break;
            }
        }
        let v = if n % 3 == 2 { 0 } else { 0x0100_0000 + n };
        answer(c, v)
    }

    /// Run the parse fixtures' old side with the parser producers folded; the new side needs no
    /// fakes but `EAFile_LoadFile`.
    pub(crate) fn arm_fold(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook_folds();
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E1908),
                fold_ea_load_file,
                prev_cell(fold_ea_load_file),
            );
        });
        c.bus.write32(FGATE, FMAGIC);
        c.bus.write32(CFG_EA_CTR, 0);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A78F8),
                fake_ini_skip_whitespace,
                prev_cell(fake_ini_skip_whitespace),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A78E0),
                fake_ini_get_char,
                prev_cell(fake_ini_get_char),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003C0C90),
                fake_snd_default_config,
                prev_cell(fake_snd_default_config),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003C0E28),
                fake_snd_apply_config,
                prev_cell(fake_snd_apply_config),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003BC930),
                fake_sndenc_install_dts,
                prev_cell(fake_sndenc_install_dts),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416210),
                fake_memset,
                prev_cell(fake_memset),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s07::OVERRIDE_002906B8),
                fake_audio_play_pushed_sound,
                prev_cell(fake_audio_play_pushed_sound),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B58A0),
                fake_snd_lock,
                prev_cell(fake_snd_lock),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B8AB8),
                fake_snd_handle_is_done,
                prev_cell(fake_snd_handle_is_done),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B58D8),
                fake_snd_unlock,
                prev_cell(fake_snd_unlock),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AD5F0),
                fake_bank_monitor_stop_handle,
                prev_cell(fake_bank_monitor_stop_handle),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s07::OVERRIDE_00287968),
                fake_get_channel_gain_ptr,
                prev_cell(fake_get_channel_gain_ptr),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn base(c: &mut Cpu, seed: u32, salt: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ salt as u64, 0);
        arm(c);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        r
    }

    /// Wrap an old/new pair storing the 64-bit result register into `RES`.
    macro_rules! v0_pair {
        ($old:ident, $new:ident, $oldf:path, $newf:path) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
            }
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
            }
        };
    }

    // --- IniParser_ReadToken (0x2a7da0). --------------------------------------------------------
    //
    // Branches: NUL, space, tab, LF, CR delimiters; a non-empty token copied through
    // GetChar (including a negative signed byte) then NUL terminator; empty token (no
    // GetChar); returns self+0xc.

    const I_PARSER: u32 = DATA + 0x20000;
    const I_STR: u32 = DATA + 0x21000;

    fn setup_read_token(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x002a_7da0, 0x002a_7da0);
        let cases: [&[u8]; 9] = [
            &b""[..],
            &b" "[..],
            &b"\tfoo"[..],
            &b"\nfoo"[..],
            &b"\rfoo"[..],
            &b"abc"[..],
            &b"ab cd"[..],
            &b"hello\tworld"[..],
            &b"\x80\xffZ"[..],
        ];
        let bytes = cases[(seed as usize) % cases.len()];
        fill(c, &mut r, I_PARSER, 0x40 / 4);
        for i in 0..bytes.len() {
            c.bus.write8(I_STR.wrapping_add(i as u32), bytes[i]);
        }
        c.bus.write8(I_STR.wrapping_add(bytes.len() as u32), 0);
        put32(c, I_PARSER + INI_CURSOR, I_STR);
        c.g[A0][0] = sx(I_PARSER);
        c.g[A1][0] = sx(r.next_u32());
        c.bus.write64(RES, 0);
    }

    v0_pair!(
        old_read_token,
        new_read_token,
        ssx3_ee::s08::f_002a7da0__generated,
        a_ini_parser_read_token
    );

    #[test]
    fn ini_parser_read_token_boundary() {
        fakes::boundary(old_read_token, new_read_token, 72, &|c, seed| {
            setup_read_token(c, seed)
        });
    }

    // --- CrowdAudio_ParseConfig (0x2a7040). -------------------------------------------------------
    //
    // The old body runs against the real parser: `IniParser_ReadToken`/`GetString`/`GetFloat`/
    // `AtSectionEnd`, `sprintf` and `strcasecmp` run for real and unlogged (`fold_fakes!`: the
    // typed side owns them), `CrowdAudio_AddSampleFile` runs for real with its own entry dropped
    // from the comparison, so the `EAFile_LoadFile` call inside it (journalling the path text,
    // every third call failing) is what both sides are compared on, with the sample lists in RAM.
    //
    // Branches: keys of all six kinds for every index 1..3 (paths: GetString + AddSampleFile;
    // floats: GetFloat store), mixed case, keys that match no index (`BOGUS`, `TRICK4`: all
    // 3 x 6 formats tried, the value tokens then read as keys), the section ending at `[`, at the
    // NUL and at the file size (an empty section: no key at all), repeated path keys until the
    // 5-entry sample list is full (no call), and a failing/succeeding `EAFile_LoadFile`.
    // Kept off: a path key without `=` (the old body passed a stale stack buffer on).

    const C_THIS: u32 = DATA + 0x20000;
    const C_PARSER: u32 = DATA + 0x2f000;
    const C_TEXT: u32 = DATA + 0x30000;

    /// The ini text of a parse fixture: a few `key = value` lines picked by the seed.
    fn parse_text(seed: u32) -> Vec<u8> {
        let lines: [&str; 14] = [
            "TRICK1 = \"trick_a.wav\"",
            "FALL2 = \"fall_b\"",
            "ANTICIPATE3 = \"anticipate_c.wav\"",
            "ATTACK1 = 1.5",
            "DECAY2 = 0.25",
            "MAXBEND3 = 30",
            "trick2 = \"lower_case\"",
            "Attack3 = 7",
            "TRICK1 = \"again\"",
            "BOGUS = 1",
            "TRICK4 = \"nothing\"",
            "DECAY1 = 12.75",
            "FALL3 = \"fall_c\"",
            "MAXBEND1 = -2.5",
        ];
        let mut text = String::new();
        let count = 1 + (seed % 7) as usize;
        for i in 0..count {
            let pick = (seed as usize / 3 + i * 5 + (seed as usize % 11) * i) % lines.len();
            text.push_str(lines[pick]);
            text.push_str(if i % 2 == 0 { "\r\n" } else { "\n" });
        }
        // Repeat one path key past the sample list's capacity on some seeds.
        if seed % 5 == 0 {
            for _ in 0..6 {
                text.push_str("TRICK1 = \"filler\"\n");
            }
        }
        match seed % 4 {
            0 => text.push_str("[NEXT]\nTRICK2 = \"other\"\n"),
            1 => text.push_str("; comment\n"),
            _ => {}
        }
        text.into_bytes()
    }

    fn put_bytes(c: &mut Cpu, at: u32, bytes: &[u8]) {
        for (i, b) in bytes.iter().enumerate() {
            c.bus.write8(at.wrapping_add(i as u32), *b);
        }
        c.bus.write8(at.wrapping_add(bytes.len() as u32), 0);
    }

    fn setup_parse(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, FMAGIC as u64 ^ 0x002a_7040, 0);
        crate::difftest::elf_image(c);
        arm_fold(c);
        for i in 0..0x300u32 / 4 {
            put32(c, C_THIS + 4 * i, 0);
        }
        // The parser object: random token bytes, the text behind it.
        fill(c, &mut r, C_PARSER, 0x810 / 4);
        let text = if seed % 13 == 12 {
            Vec::new()
        } else {
            parse_text(seed)
        };
        put_bytes(c, C_TEXT, &text);
        put32(c, C_PARSER, text.len() as u32);
        put32(c, C_PARSER + 4, C_TEXT);
        put32(c, C_PARSER + 8, C_TEXT);
        put32(c, CFG_EA_CTR, 0);
        c.pc = 0x002a_7040;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.g[A0][0] = sx(C_THIS);
        c.g[A1][0] = sx(C_PARSER);
        c.bus.write64(RES, 0);
    }

    /// The old side's calls to `CrowdAudio_AddSampleFile` itself (typed side: a Rust call).
    fn parse_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == 0x002a_4c28 {
            fakes::Map::Drop(0)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    #[test]
    fn crowd_audio_parse_config_boundary() {
        fakes::boundary_mapped(
            // `void` function: the leftover `v0` is not compared.
            ssx3_ee::s08::f_002a7040__generated,
            a_crowd_audio_parse_config,
            192,
            &|c, seed| setup_parse(c, seed),
            parse_map,
            // newlib's stdio/reent statics the old body's `sscanf` initialises (see soundsys_22).
            &[0x0045_4000..0x0045_5000],
        );
    }

    // --- PS2SoundManager_SetOutputMode (0x2a8d90). ---------------------------------
    //
    // Branches: mode 2 stored==2 (return 1) / stored!=2 (switch to 1, apply, return 2);
    // mode 0/1 stored==2 (return 1) / stored!=2 (write 0x64.. fields, store 1, apply, 2);
    // negative mode (apply initial record, 2); mode>=3 and !=3 (apply initial record, 2);
    // mode 3 stored==1 (return 1) / stored!=1 (write mode-3 fields, install DTS, store 2,
    // apply, 2); noncanonical 64-bit mode values. `SND_GetConfig`/`SND_SetConfig` run for real on
    // the old side over a random SND state block (the capabilities cache loaded or not), so the
    // whole applied record is compared through the state block in RAM; the typed side's owned
    // cores must leave the same state and make the same inner `SND_SetDefaultConfig`/
    // `SND_ApplyConfig` calls.

    const O_THIS: u32 = DATA + 0x20000;
    /// The SND state block, the capabilities cache and its flag (`ssx3_game_sys::snd`).
    const SND_STATE: u32 = 0x0050_a8e8;
    const SND_CAPS_SEEN: u32 = 0x0044_c45c;
    const SND_CAPS: u32 = 0x0044_c460;

    /// The old body's `SND_GetConfig`/`SND_SetConfig` calls (typed side: owned cores); their
    /// inner `SND_SetDefaultConfig`/`SND_ApplyConfig` calls stay compared.
    fn outmode_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x003b_4dd8 | 0x003b_4fc0 => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    fn setup_outmode(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x002a_8d90, 0x002a_8d90);
        fill(c, &mut r, O_THIS, 0x20 / 4);
        // The SND state block `SND_GetConfig`/`SND_SetConfig` read and write (they run for
        // real): random words, the capabilities cache loaded or not (the first-call defaults).
        fill(c, &mut r, SND_STATE, 0x1a0 / 4);
        put32(c, SND_CAPS_SEEN, (seed / 3) % 2);
        put32(c, SND_CAPS, r.next_u32());
        put32(c, CFG_DEFAULT_CAPS, r.next_u32());
        let stored_vals = [0u32, 1, 2, 3, 4, 0xffff_ffff, 0x8000_0000, 0x7fff_ffff];
        put32(
            c,
            O_THIS + 8,
            stored_vals[(seed as usize / 16) % stored_vals.len()],
        );
        let modes: [u64; 16] = [
            2,
            2,
            0,
            1,
            3,
            3,
            4,
            5,
            u64::MAX,
            (-1i64) as u64,
            0x0000_0001_0000_0002,
            0x0000_0001_0000_0003,
            0xffff_ffff_0000_0002,
            0x7fff_ffff_ffff_ffff,
            0x0000_0001_0000_0004,
            2,
        ];
        let mode = modes[(seed as usize) % modes.len()];
        c.g[A0][0] = sx(O_THIS);
        c.g[A1][0] = mode;
        c.g[A2][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
        c.g[A3][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
        c.bus.write64(RES, 0);
    }

    v0_pair!(
        old_outmode,
        new_outmode,
        ssx3_ee::s08::f_002a8d90__generated,
        a_ps2_sound_manager_set_output_mode
    );

    #[test]
    fn ps2_sound_manager_set_output_mode_boundary() {
        fakes::boundary_mapped(
            old_outmode,
            new_outmode,
            160,
            &|c, seed| setup_outmode(c, seed),
            outmode_map,
            &[],
        );
    }

    // --- SSXAudioSystem_OnCountdownEnter (0x29c418). --------------------------------------------
    //
    // Leaf: returns to ra, leaves v0/registers alone (boundary_mapped because there are no calls).

    fn old_on_countdown_enter(c: &mut Cpu) {
        ssx3_ee::s08::f_0029c418__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RES, v);
    }

    fn new_on_countdown_enter(c: &mut Cpu) {
        a_oc817_ssx_audio_system_on_countdown_enter(c);
        let v = c.g[V0][0];
        c.bus.write64(RES, v);
    }

    #[test]
    fn oc817_ssx_audio_system_on_countdown_enter_boundary() {
        fakes::boundary_mapped(
            old_on_countdown_enter,
            new_on_countdown_enter,
            16,
            &|c, seed| {
                let _r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0029_c418, 0);
                arm(c);
                c.pc = 0x0029_c418;
                c.bus.write64(RES, 0);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Audio_OnDelayedSound (0x290018). -------------------------------------------------------
    //
    // Branches: push template copy, side tables 0x34/0x38/0x3c/0x60..0x7c, memset slot,
    // pushBank/pushSample from the captured bank system, gain/volume through fresh gp reads,
    // volume clamp negative/0..126/127+/0x80000000, play, return 1. Also noncanonical req64
    // high word.

    const D_REQ: u32 = DATA + 0x20000;
    const D_BANK_SYS: u32 = DATA + 0x20100;
    const D_MON: u32 = DATA + 0x20200;
    const D_RECORDS: u32 = DATA + 0x20800;
    const D_TABLES: u32 = DATA + 0x21000;
    const D_PUSH_BANK: u32 = DATA + 0x23000;
    const D_PUSH_SAMPLE: u32 = DATA + 0x23100;

    fn setup_delayed(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x0029_0018, 0x0029_0018);
        fill(c, &mut r, D_REQ, 0x80 / 4);
        fill(c, &mut r, D_BANK_SYS, 0x40 / 4);
        fill(c, &mut r, D_MON, 0x400 / 4);
        fill(c, &mut r, D_RECORDS, 0x400 / 4);
        fill(c, &mut r, D_TABLES, 0x1000 / 4);
        fill(c, &mut r, D_PUSH_BANK, 0x40 / 4);
        fill(c, &mut r, D_PUSH_SAMPLE, 0x40 / 4);
        put32(c, D_BANK_SYS + SYS_MONITOR, D_MON);
        put32(c, D_BANK_SYS + SYS_PUSH_BANK, D_PUSH_BANK);
        put32(c, D_BANK_SYS + SYS_PUSH_SAMPLE, D_PUSH_SAMPLE);
        put32(c, GAME_GP + GP_BANK_SYS, D_BANK_SYS);
        let count = seed % 4;
        put32(c, D_MON + MON_COUNT, count);
        let q = D_MON + MON_QUEUE;
        put32(c, q + Q_RECORDS, D_RECORDS);
        put32(c, D_MON + MON_GAINS, D_TABLES + 0x880);
        put32(c, q + Q_TABLE_34, D_TABLES + 0x100);
        put32(c, q + Q_TABLE_38, D_TABLES + 0x80);
        put32(c, q + Q_TABLE_3C, D_TABLES + 0x180);
        put32(c, q + Q_TABLE_60, D_TABLES + 0x200);
        put32(c, q + Q_TABLE_64, D_TABLES + 0x280);
        put32(c, q + Q_TABLE_68, D_TABLES + 0x300);
        put32(c, q + Q_TABLE_6C, D_TABLES + 0x380);
        put32(c, q + Q_TABLE_70, D_TABLES + 0x400);
        put32(c, q + Q_TABLE_74, D_TABLES + 0x500);
        put32(c, q + Q_TABLE_78, D_TABLES + 0x580);
        put32(c, q + Q_TABLE_7C, D_TABLES + 0x600);
        put32(c, q + Q_TABLE_80, D_TABLES + 0x680);
        put32(c, q + Q_TABLE_84, D_TABLES + 0x700);
        put32(c, D_REQ + REQ_GAIN, r.next_u32());
        put32(c, D_REQ + REQ_BANK, r.next_u32());
        put32(c, D_REQ + REQ_SAMPLE, r.next_u32());
        let vol = match seed % 8 {
            0 => 0xffff_fffd,
            1 => 0,
            2 => 50,
            3 => 126,
            4 => 127,
            5 => 300,
            6 => 0x8000_0000,
            _ => r.next_u32(),
        };
        put32(c, D_REQ + REQ_VOLUME, vol);
        put32(c, CFG_PLAY64, 0);
        put32(c, CFG_PLAY64 + 4, 0);
        c.g[A0][0] = sx(r.next_u32());
        let req64 = if seed % 3 == 0 {
            (0x2u64 << 32) | D_REQ as u64
        } else {
            sx(D_REQ)
        };
        c.g[A1][0] = req64;
        c.bus.write64(RES, 0);
    }

    v0_pair!(
        old_delayed_sound,
        new_delayed_sound,
        ssx3_ee::s07::f_00290018__generated,
        a_audio_on_delayed_sound
    );

    #[test]
    fn audio_on_delayed_sound_boundary() {
        fakes::boundary(old_delayed_sound, new_delayed_sound, 120, &|c, seed| {
            setup_delayed(c, seed)
        });
    }

    // --- SSXAudioSystem_RestartHandleSound (0x291438). ------------------------------------------
    //
    // Branches: SND_LOCK; handle-is-done true (0, nonzero, noncanonical high-word true) skips
    // the stop; false clears f12 and calls BankMonitor_StopHandle(queue, handle, 1); push
    // entry bank 8 / sample 16; root holder read BEFORE GetChannelGainPtr (the fake can
    // repoint this+0x118 there to catch rereading); gain into root monitor; play and store
    // the full 64-bit played value in the handle and return register.

    const R_THIS: u32 = DATA + 0x20000;
    const R_MON: u32 = DATA + 0x28000;
    const R_ROOT_HOLDER: u32 = DATA + 0x29000;
    const R_ROOT_MON: u32 = DATA + 0x29100;
    const R_PUSH_BANK: u32 = DATA + 0x2a000;
    const R_PUSH_SAMPLE: u32 = DATA + 0x2a100;
    const R_TABLES: u32 = DATA + 0x2b000;
    const R_RECORDS: u32 = DATA + 0x2c000;
    const R_ALT_HOLDER: u32 = DATA + 0x2d000;
    const R_ALT_MON: u32 = DATA + 0x2d100;

    fn setup_restart(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x0029_1438, 0x0029_1438);
        fill(c, &mut r, R_THIS, 0x6000 / 4);
        fill(c, &mut r, R_MON, 0x400 / 4);
        fill(c, &mut r, R_ROOT_HOLDER, 0x40 / 4);
        fill(c, &mut r, R_ROOT_MON, 0x400 / 4);
        fill(c, &mut r, R_PUSH_BANK, 0x40 / 4);
        fill(c, &mut r, R_PUSH_SAMPLE, 0x40 / 4);
        fill(c, &mut r, R_TABLES, 0x1000 / 4);
        fill(c, &mut r, R_RECORDS, 0x400 / 4);
        fill(c, &mut r, R_ALT_HOLDER, 0x40 / 4);
        fill(c, &mut r, R_ALT_MON, 0x400 / 4);
        put32(c, R_THIS + SYS_MONITOR, R_MON);
        put32(c, R_THIS + SYS_PUSH_BANK, R_PUSH_BANK);
        put32(c, R_THIS + SYS_PUSH_SAMPLE, R_PUSH_SAMPLE);
        put32(c, R_THIS + SYS_SND_ROOT, R_ROOT_HOLDER);
        put32(c, R_ROOT_HOLDER, R_ROOT_MON);
        put32(c, R_ALT_HOLDER, R_ALT_MON);
        let count = seed % 4;
        put32(c, R_MON + MON_COUNT, count);
        let q = R_MON + MON_QUEUE;
        put32(c, q + Q_RECORDS, R_RECORDS);
        put32(c, q + Q_TABLE_34, R_TABLES + 0x100);
        put32(c, q + Q_TABLE_38, R_TABLES + 0x140);
        put32(c, q + Q_TABLE_3C, R_TABLES + 0x180);
        put32(c, q + Q_TABLE_60, R_TABLES + 0x1c0);
        put32(c, q + Q_TABLE_64, R_TABLES + 0x200);
        put32(c, q + Q_TABLE_68, R_TABLES + 0x240);
        put32(c, q + Q_TABLE_6C, R_TABLES + 0x280);
        put32(c, q + Q_TABLE_70, R_TABLES + 0x2c0);
        put32(c, q + Q_TABLE_74, R_TABLES + 0x340);
        put32(c, q + Q_TABLE_78, R_TABLES + 0x380);
        put32(c, q + Q_TABLE_7C, R_TABLES + 0x3c0);
        put32(c, q + Q_TABLE_80, R_TABLES + 0x400);
        put32(c, q + Q_TABLE_84, R_TABLES + 0x440);
        put32(c, R_ROOT_MON + MON_COUNT, count);
        put32(c, R_ROOT_MON + MON_GAINS, R_TABLES + 0x480);
        put32(c, R_ROOT_MON + MON_TABLE_238, R_TABLES + 0x4c0);
        let done_vals = [
            0u64,
            0,
            1,
            0x0000_0001_0000_0000,
            0xffff_ffff_0000_0000,
            0x0000_0002_0000_0001,
        ];
        let done = done_vals[(seed as usize / 2) % done_vals.len()];
        c.bus.write64(CFG_DONE64, done);
        let handle_val = r.next_u32();
        put32(c, R_THIS + SYS_HANDLE_SOUND, handle_val);
        put32(c, CFG_GAIN, r.next_u32());
        let mutate = if seed % 3 == 0 { R_ALT_HOLDER } else { 0 };
        put32(c, CFG_GAIN_MUTATE, mutate);
        let play64 = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
        c.bus.write64(CFG_PLAY64, play64);
        c.f[12] = r.next_u32();
        c.f[13] = r.next_u32();
        c.g[A0][0] = if seed % 5 == 0 {
            (0x1u64 << 32) | R_THIS as u64
        } else {
            sx(R_THIS)
        };
        c.bus.write64(RES, 0);
    }

    v0_pair!(
        old_restart_handle_sound,
        new_restart_handle_sound,
        ssx3_ee::s07::f_00291438__generated,
        a_ssx_audio_system_restart_handle_sound
    );

    #[test]
    fn ssx_audio_system_restart_handle_sound_boundary() {
        fakes::boundary(
            old_restart_handle_sound,
            new_restart_handle_sound,
            160,
            &|c, seed| setup_restart(c, seed),
        );
    }
}
