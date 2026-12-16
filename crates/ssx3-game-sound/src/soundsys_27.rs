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
//! **Held (rule 4; not in `TYPED`).**
//!
//! - `CrowdAudio_ParseConfig` (`0x002a7040`): its old frame has two private guest-stack
//!   buffers. `IniParser_GetString` writes a C string into the buffer at `sp+0` and the
//!   returned buffer is passed on to `CrowdAudio_AddSampleFile`; `sprintf` writes the
//!   formatted key into the 0x200-byte buffer at `sp+0x200` and `strcasecmp` reads it back
//!   across calls. Until those legacy producers/consumers own the buffer/result as typed
//!   values, the old body stays installed and this entry stays out of `TYPED`. The exact
//!   frontier is the `sp+0` `IniParser_GetString` -> `CrowdAudio_AddSampleFile` buffer and
//!   the `sp+0x200` `sprintf` -> `strcasecmp` buffer; the only guest calls are those six
//!   parser/crowd/string routines.
//! - `PS2SoundManager_SetOutputMode` (`0x002a8d90`): `SND_GetConfig` (`0x003b4dd8`) fills the
//!   0xc0-byte config record in the old frame at `sp`; the typed code writes the mode fields
//!   into that legacy out-record and passes it on to `SND_SetConfig` (`0x003b4fc0`), and mode
//!   3 additionally calls `SNDENC_InstallDts` (`0x003bc930`). Until the SND config record is a
//!   typed value owned by the SND layer, the old body stays installed and this entry stays
//!   out of `TYPED`. Exact frontier: `SND_GetConfig(sp)` -> `SND_SetConfig(sp)` record (and
//!   the `SNDENC_InstallDts` call on the same mode-3 path).
//!
//! The four installed functions use no guest-stack scratch. Floats: none of the installed
//! functions performs FPU arithmetic; `SSXAudioSystem_RestartHandleSound` preserves the old
//! `clear f12` (`mtc1 $0,$f12`) on the non-playing `BankMonitor_StopHandle` path and leaves
//! f12/f13 untouched elsewhere. Not reproduced on purpose: cycle charges, stack frames and
//! saved registers (apart from the held entries' bridge frames above), event delivery at the
//! held parser loop back edge, the stale argument/FPU register lanes left for callees that do
//! not read them, and `v0` leftovers of void functions. Kernel services: none (the sound-lock
//! calls are guest calls by address).

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use crate::guest::Addr;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const INI_READ_TOKEN: u32 = 0x002a_7da0;
const INI_GET_STRING: u32 = 0x002a_7ff8;
const INI_GET_FLOAT: u32 = 0x002a_8070;
const INI_SKIP_WHITESPACE: u32 = 0x002a_78f8;
const INI_GET_CHAR: u32 = 0x002a_78e0;
const INI_AT_SECTION_END: u32 = 0x002a_7f90;
const CROWD_ADD_SAMPLE_FILE: u32 = 0x002a_4c28;
const SPRINTF: u32 = 0x0041_7828;
const STRCASECMP: u32 = 0x0041_aa88;
const SND_GET_CONFIG: u32 = 0x003b_4dd8;
const SND_SET_CONFIG: u32 = 0x003b_4fc0;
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

/// Run `f` in a scratch frame of `size` bytes below `sp`; restore `sp` on success.
fn with_stack<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(size);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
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

// --- CrowdAudio_ParseConfig (held, rule 4). ----------------------------------------------------

/// `void CrowdAudio_ParseConfig(CrowdAudio* self, IniParser* parser)` (0x2a7040): read the
/// per-index keys `name<1..4>` and fill the crowd source tables (`+0x1c`, `+0x34`, `+0x4c`
/// string paths and `+0x64/+0x68/+0x6c` float values) until the section ends. Held under
/// Rule 4: see the module note for the two legacy guest-stack buffers.
pub fn crowd_audio_parse_config(c: &mut Cpu, this: u32, parser: u32) -> R<()> {
    with_stack(c, 0x4a0, |c, frame| {
        let str_buf = frame;
        let fmt_buf = frame.wrapping_add(0x200);
        let formats = [
            CROWD_FMT_1C,
            CROWD_FMT_34,
            CROWD_FMT_4C,
            CROWD_FMT_64,
            CROWD_FMT_68,
            CROWD_FMT_6C,
        ];
        loop {
            let done = gcall(c, INI_AT_SECTION_END, [parser])?;
            if done != 0 {
                break;
            }
            let token = gcall(c, INI_READ_TOKEN, [parser])?;
            let mut index: u32 = 0;
            loop {
                let next = index.wrapping_add(1);
                if (index as i64) >= 3 {
                    break;
                }
                let mut matched = false;
                for (fi, &fmt) in formats.iter().enumerate() {
                    let _ = gcall(c, SPRINTF, [fmt_buf, fmt, next])?;
                    let cmp = gcall(c, STRCASECMP, [token, fmt_buf])?;
                    if cmp == 0 {
                        match fi {
                            0 | 1 | 2 => {
                                let base =
                                    this.wrapping_add(index.wrapping_mul(CROWD_SAMPLE_STRIDE));
                                let off = match fi {
                                    0 => CROWD_SFX_BASE,
                                    1 => CROWD_F_34,
                                    _ => CROWD_F_4C,
                                };
                                let _ = gcall(c, INI_GET_STRING, [parser, token, str_buf])?;
                                let _ = gcall(
                                    c,
                                    CROWD_ADD_SAMPLE_FILE,
                                    [base.wrapping_add(off), str_buf, 0],
                                )?;
                            }
                            3 | 4 | 5 => {
                                let base =
                                    this.wrapping_add(index.wrapping_mul(CROWD_SAMPLE_STRIDE));
                                let off = match fi {
                                    3 => CROWD_F_64,
                                    4 => CROWD_F_68,
                                    _ => CROWD_F_6C,
                                };
                                let _ = gcall(
                                    c,
                                    INI_GET_FLOAT,
                                    [parser, token, base.wrapping_add(off)],
                                )?;
                            }
                            _ => unreachable!(),
                        }
                        matched = true;
                        break;
                    }
                }
                if matched {
                    break;
                }
                index = next;
            }
        }
        Ok(())
    })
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

// --- PS2SoundManager_SetOutputMode (held, rule 4). ---------------------------------------------

const OUT_RECORD_SIZE: u32 = 0x120;

/// `int PS2SoundManager_SetOutputMode(PS2SoundManager* self, int mode)` (0x2a8d90): read the
/// sound config, fill the output-mode option fields for `mode` (0..3), install DTS on mode 3
/// and write the config back; store the mode at `self+8` and return 1 (unchanged) or 2
/// (reconfigured). Held under Rule 4: see the module note for the legacy config out-record.
pub fn ps2_sound_manager_set_output_mode(c: &mut Cpu, this64: u64, mode64: u64) -> R<u32> {
    let this = this64 as u32;
    let mode = mode64;
    let a2 = arg64(c, 2);
    let a3 = arg64(c, 3);
    with_stack(c, OUT_RECORD_SIZE, |c, frame| {
        let frame64 = sx(frame);
        // SND_GetConfig(frame); the old body leaves incoming a1..a3 untouched for the call.
        let _ = call_words(c, SND_GET_CONFIG, &[frame64, mode, a2, a3])?;
        // Initial option fields (written before the mode branch).
        c.sh(frame.wrapping_add(0x2a), 0x8ca0);
        c.sh(frame.wrapping_add(0x2c), 0x5dc0);
        c.sb(frame.wrapping_add(0x41), 0x32);
        c.sh(frame.wrapping_add(0x28), 0x14);
        c.sb(frame.wrapping_add(0x3f), 0);
        c.sb(frame.wrapping_add(0x40), 0x32);
        if mode == 2 {
            // 0x2a8e5c
            let stored = c.lw(this.wrapping_add(8));
            if stored != mode {
                // 0x2a8e70: switch to mode 1
                wr32(c, this.wrapping_add(8), 1);
                c.sb(frame.wrapping_add(0x2e), 0x10);
                c.sb(frame.wrapping_add(0x2f), 0x08);
                c.sb(frame.wrapping_add(0x30), 0x30);
                c.sb(frame.wrapping_add(0x49), 0x01);
                c.sb(frame.wrapping_add(0x47), mode as u8 as u64);
                c.sb(frame.wrapping_add(0x4c), 0x06);
                c.sh(frame.wrapping_add(0x4e), 0x48);
                c.sh(frame.wrapping_add(0x50), 0x140);
                c.sh(frame.wrapping_add(0x52), 0x44);
                c.sh(frame.wrapping_add(0x54), 0x28);
                c.sh(frame.wrapping_add(0x56), 0x120);
                c.sh(frame.wrapping_add(0x58), 0x24);
                let _ = call_words(c, SND_SET_CONFIG, &[frame64])?;
                return Ok(2);
            }
            return Ok(1);
        }
        // 0x2a8de4: signed 64-bit comparisons on the full mode register.
        if (mode as i64) < 3 {
            if (mode as i64) < 0 {
                let _ = call_words(c, SND_SET_CONFIG, &[frame64])?;
                return Ok(2);
            }
            // 0x2a8df8 / 0x2a8ed4
            let stored_word = c.lw(this.wrapping_add(8));
            if stored_word == 2 {
                return Ok(1);
            }
            // 0x2a8ee0: mode 0/1 (or any other <3 value with stored != 2)
            c.sb(frame.wrapping_add(0x2e), 0x10);
            wr32(c, this.wrapping_add(8), 1);
            c.sb(frame.wrapping_add(0x2f), 0x08);
            c.sb(frame.wrapping_add(0x30), 0x30);
            c.sb(frame.wrapping_add(0x49), 0x01);
            c.sb(frame.wrapping_add(0x47), 0x02);
            c.sb(frame.wrapping_add(0x4c), 0x03);
            c.sh(frame.wrapping_add(0x4e), 0x28);
            c.sh(frame.wrapping_add(0x50), 0x120);
            c.sh(frame.wrapping_add(0x52), 0x24);
            let _ = call_words(c, SND_SET_CONFIG, &[frame64])?;
            return Ok(2);
        }
        // 0x2a8e00: mode >= 3
        if mode != 3 {
            let _ = call_words(c, SND_SET_CONFIG, &[frame64])?;
            return Ok(2);
        }
        // mode == 3
        let stored_word = c.lw(this.wrapping_add(8));
        if stored_word == 1 {
            return Ok(1);
        }
        // 0x2a8e14
        c.sb(frame.wrapping_add(0x2e), 0x10);
        c.sb(frame.wrapping_add(0x2f), 0x08);
        c.sb(frame.wrapping_add(0x30), 0x18);
        c.sb(frame.wrapping_add(0x47), 0x04);
        c.sb(frame.wrapping_add(0x4c), mode as u8 as u64);
        c.sh(frame.wrapping_add(0x4e), 0x28);
        c.sh(frame.wrapping_add(0x50), 0x120);
        c.sh(frame.wrapping_add(0x52), 0x24);
        c.sb(frame.wrapping_add(0x49), 0x02);
        let _ = call_words(c, SNDENC_INSTALL_DTS, &[0x18])?;
        wr32(c, this.wrapping_add(8), 2);
        let _ = call_words(c, SND_SET_CONFIG, &[frame64])?;
        Ok(2)
    })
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

#[allow(dead_code)]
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

#[allow(dead_code)]
fn a_ps2_sound_manager_set_output_mode(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_sound_manager_set_output_mode(c, arg64(c, 0), arg64(c, 1));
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

/// The replacements of this unit: (address, adapter, name). `CrowdAudio_ParseConfig` and
/// `PS2SoundManager_SetOutputMode` are held (rule 4: legacy guest-stack out-records), so their
/// entries are not installed yet.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002a_7da0, a_ini_parser_read_token, "IniParser_ReadToken"),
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
mod tests {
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
    const CFG_STRCMP_CTR: u32 = CFG + 0x20;
    const CFG_ATC_CTR: u32 = CFG + 0x24;
    const CFG_ATC_SECTIONS: u32 = CFG + 0x28;
    const CFG_FLOAT: u32 = CFG + 0x2c;
    const CFG_TOKEN: u32 = CFG + 0x30;
    const CFG_STRCMP_SCRIPT: u32 = CFG + 0x100;
    const J_STRCMP_BUF: u32 = DATA + 0x12000;
    const J_STRCMP_TOK: u32 = DATA + 0x13000;
    const J_ADD: u32 = DATA + 0x14000;
    const J_CONFIG: u32 = DATA + 0x14200;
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

    fn copy_bytes(c: &mut Cpu, src: u32, dst: u32, len: u32) {
        for i in 0..len {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(dst.wrapping_add(i), b);
        }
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
        // --- CrowdAudio_ParseConfig fixtures. ---
        fake_ini_read_token s08 OVERRIDE_002A7DA0 f_002a7da0__generated |c| {
            let v = c.bus.read32(CFG_TOKEN);
            answer(c, v)
        };
        fake_ini_get_string s08 OVERRIDE_002A7FF8 f_002a7ff8__generated |c| {
            let ptr = c.g[A2][0] as u32;
            for i in 0..8u32 {
                c.bus.write8(ptr.wrapping_add(i), (0x41 + i) as u8);
            }
            answer(c, 1)
        };
        fake_ini_get_float s08 OVERRIDE_002A8070 f_002a8070__generated |c| {
            let ptr = c.g[A2][0] as u32;
            let v = c.bus.read32(CFG_FLOAT);
            c.bus.write32(ptr, v);
            answer(c, 1)
        };
        fake_ini_at_section_end s08 OVERRIDE_002A7F90 f_002a7f90__generated |c| {
            let n = c.bus.read32(CFG_ATC_CTR);
            c.bus.write32(CFG_ATC_CTR, n.wrapping_add(1));
            let sections = c.bus.read32(CFG_ATC_SECTIONS);
            let v = if n < sections { 0 } else { 1 };
            answer(c, v)
        };
        fake_crowd_add_sample_file s08 OVERRIDE_002A4C28 f_002a4c28__generated |c| {
            let ptr = c.g[A1][0] as u32;
            let n = c.bus.read32(CFG + 0x34);
            c.bus.write32(CFG + 0x34, n.wrapping_add(1));
            let at = J_ADD.wrapping_add(8 * (n % 64));
            copy_bytes(c, ptr, at, 8);
            answer(c, 0)
        };
        fake_sprintf s15 OVERRIDE_00417828 f_00417828__generated |c| {
            let ptr = c.g[A0][0] as u32;
            let fmt = c.g[A1][0] as u32;
            let idx = c.g[A2][0] as u32;
            for i in 0..8u32 {
                let b = (fmt as u8) ^ (idx as u8) ^ (i as u8);
                c.bus.write8(ptr.wrapping_add(i), b);
            }
            answer(c, 0)
        };
        fake_strcasecmp s15 OVERRIDE_0041AA88 f_0041aa88__generated |c| {
            let n = c.bus.read32(CFG_STRCMP_CTR);
            c.bus.write32(CFG_STRCMP_CTR, n.wrapping_add(1));
            let tok = c.g[A0][0] as u32;
            let buf = c.g[A1][0] as u32;
            let slot = (n % 64) as u32;
            copy_bytes(c, tok, J_STRCMP_TOK.wrapping_add(8 * slot), 8);
            copy_bytes(c, buf, J_STRCMP_BUF.wrapping_add(8 * slot), 8);
            let script_idx = (n % 128) as u32;
            let v = c.bus.read32(CFG_STRCMP_SCRIPT.wrapping_add(4 * script_idx));
            answer(c, v)
        };
        // --- PS2SoundManager_SetOutputMode fixtures. ---
        fake_snd_get_config s13 OVERRIDE_003B4DD8 f_003b4dd8__generated |c| {
            let ptr = c.g[A0][0] as u32;
            for i in 0..0xc0u32 {
                let b = ((i * 37 + 0x5a) & 0xff) as u8;
                c.bus.write8(ptr.wrapping_add(i), b);
            }
            answer(c, 0)
        };
        fake_snd_set_config s13 OVERRIDE_003B4FC0 f_003b4fc0__generated |c| {
            let ptr = c.g[A0][0] as u32;
            copy_bytes(c, ptr, J_CONFIG, 0xc0);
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
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A7DA0),
                fake_ini_read_token,
                prev_cell(fake_ini_read_token),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A7FF8),
                fake_ini_get_string,
                prev_cell(fake_ini_get_string),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A8070),
                fake_ini_get_float,
                prev_cell(fake_ini_get_float),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A7F90),
                fake_ini_at_section_end,
                prev_cell(fake_ini_at_section_end),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A4C28),
                fake_crowd_add_sample_file,
                prev_cell(fake_crowd_add_sample_file),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00417828),
                fake_sprintf,
                prev_cell(fake_sprintf),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_0041AA88),
                fake_strcasecmp,
                prev_cell(fake_strcasecmp),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B4DD8),
                fake_snd_get_config,
                prev_cell(fake_snd_get_config),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B4FC0),
                fake_snd_set_config,
                prev_cell(fake_snd_set_config),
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

    // --- CrowdAudio_ParseConfig (0x2a7040, held rule 4). ----------------------------------------
    //
    // Branches: AtSectionEnd stop/continue; ReadToken; index 0..3 loop; six format matches
    // (three GetString/AddSampleFile + three GetFloat destinations); no-match index advance
    // through all formats and indices; multiple tokens (outer section loop). The fixture
    // journals the stack buffers passed across calls so a wrong frame offset still differs.

    const C_THIS: u32 = DATA + 0x20000;
    const C_PARSER: u32 = DATA + 0x2f000;
    const C_TOKEN: u32 = DATA + 0x30000;

    fn setup_crowd(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x002a_7040, 0x002a_7040);
        fill(c, &mut r, C_THIS, 0x300 / 4);
        fill(c, &mut r, C_PARSER, 0x40 / 4);
        for i in 0..8u32 {
            c.bus.write8(C_TOKEN.wrapping_add(i), (0x61 + i) as u8);
        }
        put32(c, CFG_TOKEN, C_TOKEN);
        put32(c, CFG_TOKEN + 4, 0);
        put32(c, CFG_FLOAT, r.f32(100.0));
        put32(c, CFG_ATC_CTR, 0);
        put32(c, CFG_STRCMP_CTR, 0);
        let sections: u32 = 1 + (seed % 2);
        put32(c, CFG_ATC_SECTIONS, sections);
        // Script: 0 = match, 1 = mismatch.
        for i in 0..128u32 {
            put32(c, CFG_STRCMP_SCRIPT + 4 * i, 1);
        }
        let mode = seed % 8;
        let mut cursor: u32 = 0;
        for section in 0..sections {
            let m = if section == 0 { mode } else { (seed / 6) % 8 };
            if m == 0 {
                // No format matches; all 4 indices try all 6 formats.
                cursor = cursor.wrapping_add(24);
            } else if m == 7 {
                // Index 0 no match (6 formats), then index 1 matches format 2.
                let pos = cursor.wrapping_add(8);
                put32(c, CFG_STRCMP_SCRIPT + 4 * pos, 0);
                cursor = pos.wrapping_add(1);
            } else {
                // Index 0 matches format (m - 1).
                let f = (m - 1) as u32;
                put32(c, CFG_STRCMP_SCRIPT + 4 * (cursor + f), 0);
                cursor = cursor.wrapping_add(f + 1);
            }
        }
        c.g[A0][0] = sx(C_THIS);
        c.g[A1][0] = sx(C_PARSER);
        c.bus.write64(RES, 0);
    }

    v0_pair!(
        old_crowd,
        new_crowd,
        ssx3_ee::s08::f_002a7040__generated,
        a_crowd_audio_parse_config
    );

    #[test]
    fn crowd_audio_parse_config_boundary() {
        fakes::boundary(old_crowd, new_crowd, 192, &|c, seed| setup_crowd(c, seed));
    }

    // --- PS2SoundManager_SetOutputMode (0x2a8d90, held rule 4). ---------------------------------
    //
    // Branches: mode 2 stored==2 (return 1) / stored!=2 (switch to 1, apply, return 2);
    // mode 0/1 stored==2 (return 1) / stored!=2 (write 0x64.. fields, store 1, apply, 2);
    // negative mode (apply initial record, 2); mode>=3 and !=3 (apply initial record, 2);
    // mode 3 stored==1 (return 1) / stored!=1 (write mode-3 fields, install DTS, store 2,
    // apply, 2); noncanonical 64-bit mode values. The fake SND_SetConfig journals the whole
    // 0xc0-byte config record into RAM so every field write is compared.

    const O_THIS: u32 = DATA + 0x20000;

    fn setup_outmode(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x002a_8d90, 0x002a_8d90);
        fill(c, &mut r, O_THIS, 0x20 / 4);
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
        fakes::boundary(old_outmode, new_outmode, 160, &|c, seed| {
            setup_outmode(c, seed)
        });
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
