//! `soundsys_26` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-26`):
//! `CrowdAudio_AddSource`, `CrowdAudio_StopAll`, `MIDIBanks_ctor`,
//! `SSXAudioSystem_PlayFESound` and `CrowdAudio_InstanceAddSource`.
//!
//! The crowd audio system, crowd instances, bank system, monitor and their vtables stay in
//! guest RAM at their addresses and layout because other areas and register-level callees still
//! read them; fields are accessed through named offsets. Calls to every other function stay
//! `call_full`/`gcall` by address so the call logs match the old bodies' (including the same-unit
//! `CrowdAudio_InstanceAddSource` call from `CrowdAudio_AddSource`).
//!
//! `MIDIBanks_ctor` builds its stack copies of the two vtable tables (`0x4839f0`,
//! `0x483a10`) from `.rodata` with the old `0xb0` frame, patching the `this` deltas, and points
//! the sound-manager reference and bank-manager base at them; that is the accepted stack-vtable
//! bridge. `CrowdAudio_InstanceAddSource` copies its 24-byte play-parameter template with the
//! old unaligned `ldl`/`ldr` + `sdl`/`sdr` pairing (`Addr::read_u64_unaligned` /
//! `write_u64_unaligned`), and passes the old `t0` lanes (entries base to `memset`, the 64-bit
//! key to `Audio_PlayPushedSound`). Its slot/record scans are structured loops with
//! `deliver_event_here` at the old back-edge heads; the adapter sends non-entry resumes through
//! `jump_out` (same convention as the other dispatcher-shaped sound functions).
//!
//! `IniParser_ReadFloat` (0x002a7e60) skips whitespace, reads a token through the parser's own
//! methods and returns the float [`scan_float`] makes of it (what `sscanf(token, "%f", &v)`
//! stores), as an owned value instead of a stack slot lent to the register-level `sscanf`; a
//! token with no number gives 0.0 (the old body returned a stale stack word).
//!
//! Floats: none of the implemented functions does FPU arithmetic (`CrowdAudio_StopAll` sets
//! `f12` to zero bits before each source-removal call). Not reproduced on purpose: cycle
//! charges, stack frames and register saves (apart from the constructor's vtable copies), event
//! delivery in the loops beyond the structured back-edge heads (native code charges no cycles),
//! stale argument registers for callees that ignore them, and `v0` leftovers of void functions.
//! Kernel services: none.

use crate::abi::{arg, arg64, set_fret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const CROWD_INSTANCE_ADD_SOURCE: u32 = 0x002a_5d08;
const CROWD_INSTANCE_REMOVE_ALL_SOURCES: u32 = 0x002a_6430;
const INI_SKIP_WHITESPACE: u32 = 0x002a_78f8;
const INI_READ_TOKEN: u32 = 0x002a_7da0;
const SOUND_MANAGER_REF_CTOR: u32 = 0x002a_de88;
const SND_BANK_MAN_CTOR: u32 = 0x0028_b9b8;
const MIDI_BANKS_BASE_CTOR: u32 = 0x0028_fd00;
const SNDMIDI_INIT: u32 = 0x003b_97d8;
const OPERATOR_NEW: u32 = 0x0031_7e30;
const AUDIO_PLAY_PUSHED_SOUND: u32 = 0x0029_06b8;
const LIBC_MEMSET: u32 = 0x0041_6210;

// --- Guest data. -------------------------------------------------------------------------------

/// `CrowdAudio` / its owner: the bank-monitor pointer at `+0` of the owner's field, the crowd
/// voice-slot base at `+0x18`, the active voice count at `+0x14` (in `StopAll` and at `+0xd4`
/// of an instance), and the monitor at `+0x1d8` of the owner (`+0x1c` kind/count, `+0x64` table
/// pointer, `+0xab0` monitor vtable).
const CROWD_OWNER: u32 = 0x0;
const CROWD_VOICE_COUNT: u32 = 0x14;
const CROWD_VOICE_BASE: u32 = 0x18;
const CROWD_VOICE_SIZE: u32 = 0x190;
const CROWD_OWNER_MONITOR: u32 = 0x1d8;
const MONITOR_KIND: u32 = 0x1c;
const MONITOR_TABLE_64: u32 = 0x64;
const CROWD_OWNER_VTABLE: u32 = 0xab0;
const CROWD_PUSH_COUNT: u32 = 0x1f4;

/// `CrowdAudioInstance` (`CrowdAudio_InstanceAddSource`): the 15 source slots (12 bytes each at
/// `+0x20`), their record pointer at `+8`, the linked-source count at `+0xd4`, the handle at
/// `+0xd8`, the three 0x30-byte per-id records at `+0xe0` (id `+0`, count `+8`, source copy
/// `+0x10`), the queued count at `+0x170`, the field at `+0x17c` and the 16-byte active-source
/// copy at `+0x10`.
const CI_SLOTS: u32 = 0x20;
const CI_SLOT_SIZE: u32 = 0xc;
const CI_SLOT_RECORD: u32 = 0x8;
const CI_COUNT: u32 = 0xd4;
const CI_HANDLE: u32 = 0xd8;
const CI_RECORDS: u32 = 0xe0;
const CI_RECORD_SIZE: u32 = 0x30;
const CI_RECORD_COUNT: u32 = 0x8;
const CI_RECORD_DATA: u32 = 0x10;
const CI_QUEUED: u32 = 0x170;
const CI_FIELD_17C: u32 = 0x17c;
const CI_FIELD_0: u32 = 0x0;
const CI_ACTIVE_COPY: u32 = 0x10;

/// The source descriptor passed to `CrowdAudio_InstanceAddSource`: kind at `+0x1c`, the
/// per-kind source-pointer table at `+0x24`, and per-kind tables at `+0x38`/`+0x3c`/`+0x64`.
const DESC_KIND: u32 = 0x1c;
const DESC_TABLE_24: u32 = 0x24;
const DESC_TABLE_38: u32 = 0x38;
const DESC_TABLE_3C: u32 = 0x3c;
const DESC_TABLE_64: u32 = 0x64;

/// The shared crowd state (`gp + 0x608` -> `S2`): `S2+0` the bank monitor (`S0`), `S2+4` and
/// `S2+8` per-play arrays. The monitor's embedded push queue is at `S0 + 0x1d8` (`S1`): count at
/// `S1+0x1c` (also `S0+0x1f4`), entries base at `S1+0x20` (`S0+0x1f8`), save array `S0+0x1fc`,
/// template bytes at `S0+0x1dc..0x1f4`, embedded clear slot at `S1+0x40`, and the per-count
/// table pointers at `S1+0x34`/`38`/`3c` and `S1+0x60..0x84` (same layout as
/// `CrowdAudio_PushPlayParams`).
const GP_CROWD_MANAGER: u32 = 0x608;
const MGR_DESC: u32 = 0x1d8;
const MGR_CURSOR: u32 = 0x1f4;
const MGR_SAVE_1FC: u32 = 0x1fc;
const MGR_TEMPLATE: u32 = 0x1dc;
const MGR_RECORD_BASE: u32 = 0x20;
const MGR_ARR_34: u32 = 0x34;
const MGR_ARR_38: u32 = 0x38;
const MGR_ARR_3C: u32 = 0x3c;
const MGR_EMBEDDED: u32 = 0x40;
const MGR_ARR_60: u32 = 0x60;
const MGR_ARR_64: u32 = 0x64;
const MGR_ARR_68: u32 = 0x68;
const MGR_ARR_6C: u32 = 0x6c;
const MGR_ARR_70: u32 = 0x70;
const MGR_ARR_74: u32 = 0x74;
const MGR_ARR_78: u32 = 0x78;
const MGR_ARR_7C: u32 = 0x7c;
const MGR_ARR_80: u32 = 0x80;
const MGR_ARR_84: u32 = 0x84;
const MGR_ENTRY_SIZE: u32 = 0x18;
const MGR_CLEAR_SIZE: u32 = 8;

/// The callback key read at `0x4a3700` (the monitor `DestroyAll1` member-function key) and the
/// constructor's rodata vtable tables / allocation constants / `gp` slots.
const KEY_CALLBACK: u32 = 0x004a_3700;
const VT_MIDI_SOUNDREF: u32 = 0x0048_39f0;
const VT_MIDI_BANKMANAGER: u32 = 0x0048_3a10;
const VT_BANKSYS: u32 = 0x0048_3a48;
const VT_BANK_MONITOR: u32 = 0x0048_3b48;
const ALLOC_TAG: u32 = 0x0048_3148;
const ALLOC_SIZE: u32 = 0x20;
const GP_MIDI_SYS: u32 = 0x654;

/// `SSXAudioSystem` vtable slot 1 (`SFX_Play2D` at `+0xc`) and the FE-sound code table.
const AUDIO_VTABLE: u32 = 0x0c;
const VT_SLOT1_DELTA: u32 = 0x8;
const VT_SLOT1_FN: u32 = 0x0c;
const PLAY_FE_TABLE: u32 = 0x0048_2d60;

/// Entry/end addresses of the two dispatcher-shaped functions (for the adapter's resume
/// fallback).
const PLAY_FE_ENTRY: u32 = 0x0029_4f78;
const PLAY_FE_END: u32 = 0x0029_5024;
const INSTANCE_ADD_SOURCE_ENTRY: u32 = 0x002a_5d08;
const INSTANCE_ADD_SOURCE_END: u32 = 0x002a_62ec;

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
fn gp(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

/// Call a guest function with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and
/// return its whole 64-bit `v0`.
fn call_full(c: &mut Cpu, f: u32, regs: [u64; 8]) -> R<u64> {
    for (i, v) in regs.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` with a scratch frame of `size` bytes below `sp`; restore `sp` only on success.
fn with_stack<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

// --- CrowdAudio_AddSource. ---------------------------------------------------------------------

/// `int CrowdAudio_AddSource(CrowdAudio* self, void* source)` (0x002a7678): when the voice base
/// exists, allocate slot `table[kind]` from the owner's monitor (`+0x1d8`) and add the source
/// through `CrowdAudio_InstanceAddSource`, combining the returned handle with the slot's table
/// word; decrements the active count. Returns -1 when the voice base is null.
pub fn crowd_audio_add_source(c: &mut Cpu, this: u32, source: u64) -> R<u64> {
    let voice_base = c.lw(this.wrapping_add(CROWD_VOICE_BASE)) as u32;
    if voice_base == 0 {
        return Ok(u64::MAX);
    }
    let owner = rd32(c, this.wrapping_add(CROWD_OWNER));
    let monitor = owner.wrapping_add(CROWD_OWNER_MONITOR);
    let kind = rd32(c, monitor.wrapping_add(MONITOR_KIND));
    let table = rd32(c, monitor.wrapping_add(MONITOR_TABLE_64));
    let index = rd32(c, table.wrapping_add(kind.wrapping_shl(2)));
    let product = index.wrapping_mul(CROWD_VOICE_SIZE);
    let instance = sx(product.wrapping_add(voice_base));
    let handle = call_full(
        c,
        CROWD_INSTANCE_ADD_SOURCE,
        [
            instance,
            sx(monitor),
            source,
            CROWD_VOICE_SIZE as u64,
            0,
            0,
            0,
            0,
        ],
    )?;
    let final_v0;
    if (handle as i64) < 0 {
        final_v0 = handle;
    } else {
        let owner = rd32(c, this.wrapping_add(CROWD_OWNER));
        let monitor = owner.wrapping_add(CROWD_OWNER_MONITOR);
        let kind = rd32(c, monitor.wrapping_add(MONITOR_KIND));
        let table = rd32(c, monitor.wrapping_add(MONITOR_TABLE_64));
        let word = c.lw(table.wrapping_add(kind.wrapping_shl(2)));
        let shifted = sx((handle as u32).wrapping_shl(8));
        final_v0 = shifted | word;
    }
    let owner = rd32(c, this.wrapping_add(CROWD_OWNER));
    let count = rd32(c, owner.wrapping_add(CROWD_PUSH_COUNT)).wrapping_sub(1);
    wr32(c, owner.wrapping_add(CROWD_PUSH_COUNT), count);
    Ok(final_v0)
}

// --- CrowdAudio_StopAll. -----------------------------------------------------------------------

/// `void CrowdAudio_StopAll(CrowdAudio* self)` (0x002a7718): remove all sources from every
/// active voice (clearing `f12` to zero bits before each call), then call the monitor
/// `DestroyAll1` slot at `+0x18` of the owner's `+0xab0` vtable with the 64-bit key at
/// `0x4a3700`.
pub fn crowd_audio_stop_all(c: &mut Cpu, this: u32) -> R<u64> {
    let count = c.lw(this.wrapping_add(CROWD_VOICE_COUNT)) as i64;
    if count > 0 {
        let mut i: u32 = 0;
        let mut offset: u32 = 0;
        loop {
            let base = rd32(c, this.wrapping_add(CROWD_VOICE_BASE));
            i = i.wrapping_add(1);
            c.f[12] = 0;
            let voice = sx(base.wrapping_add(offset));
            call_full(
                c,
                CROWD_INSTANCE_REMOVE_ALL_SOURCES,
                [voice, 0, 0, 0, 0, 0, 0, 0],
            )?;
            let count = c.lw(this.wrapping_add(CROWD_VOICE_COUNT)) as i64;
            offset = offset.wrapping_add(CROWD_VOICE_SIZE);
            if ((i as i32) as i64) < count {
                if event_due(c) {
                    deliver_event_here(c, 0x002a_7740);
                }
                continue;
            }
            break;
        }
    }
    let owner = rd32(c, this.wrapping_add(CROWD_OWNER));
    let key = Addr(KEY_CALLBACK).read_u64_unaligned(c);
    let vt = rd32(c, owner.wrapping_add(CROWD_OWNER_VTABLE));
    let obj = sx(owner.wrapping_add(CROWD_OWNER_MONITOR));
    let delta = c.lh(vt.wrapping_add(0x18)) as u32;
    let func = c.lw(vt.wrapping_add(0x1c));
    let target = func as u32;
    let recv = sx((obj as u32).wrapping_add(delta));
    let result = call_full(c, target, [recv, key, func, 0, 0, 0, 0, 0])?;
    Ok(result)
}

// --- IniParser_ReadFloat (0x002a7e60). ---------------------------------------------------------

/// What `sscanf(text, "%f", &v)` stores in `v` (newlib: leading white space, then the longest
/// `[sign] digits [. digits] [e [sign] digits]` with at least one mantissa digit goes through
/// `strtod`, and the double is cut to a float): its bits; `None` when the text holds no number.
/// Hexadecimal, `inf` and `nan` spellings are not read.
pub(crate) fn scan_float(text: &[u8]) -> Option<u32> {
    let mut i = 0;
    while text.get(i).is_some_and(|b| matches!(b, b' ' | 9..=13)) {
        i += 1;
    }
    let start = i;
    if matches!(text.get(i), Some(b'-' | b'+')) {
        i += 1;
    }
    let digits = |i: &mut usize| {
        let from = *i;
        while text.get(*i).is_some_and(u8::is_ascii_digit) {
            *i += 1;
        }
        *i - from
    };
    let mut mantissa = digits(&mut i);
    if text.get(i) == Some(&b'.') {
        i += 1;
        mantissa += digits(&mut i);
    }
    if mantissa == 0 {
        return None;
    }
    if matches!(text.get(i), Some(b'e' | b'E')) {
        let mut j = i + 1;
        if matches!(text.get(j), Some(b'-' | b'+')) {
            j += 1;
        }
        if digits(&mut j) != 0 {
            i = j;
        }
    }
    let number = std::str::from_utf8(&text[start..i]).ok()?;
    let value: f64 = number.parse().ok()?;
    // The old `sscanf` negates by subtraction from zero: a zero result is +0.0 whatever the sign
    // ("-0.0" reads as 0.0).
    let value = value as f32;
    Some(if value == 0.0 { 0 } else { value.to_bits() })
}

/// `float IniParser_ReadFloat(IniParser* self)` (0x002a7e60, `FileParser_GetFloat`): skip blanks,
/// read the next token into the buffer at `self+0xc` and return the float in it (0.0 for none).
pub fn ini_parser_read_float(c: &mut Cpu, parser: u32) -> R<FpuF32> {
    call_full(c, INI_SKIP_WHITESPACE, [sx(parser), 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, INI_READ_TOKEN, [sx(parser), 0, 0, 0, 0, 0, 0, 0])?;
    let mut text = Vec::new();
    for i in 0..0x1000u32 {
        let b = c.lbu(parser.wrapping_add(0xc).wrapping_add(i)) as u8;
        if b == 0 {
            break;
        }
        text.push(b);
    }
    Ok(FpuF32(scan_float(&text).unwrap_or(0)))
}

// --- MIDIBanks_ctor. ---------------------------------------------------------------------------

/// `MIDIBanks* MIDIBanks_ctor(MIDIBanks* self, int in_charge, int max_banks, int heap)`
/// (0x002a8140): when in charge, constructs the sound-manager reference and bank manager;
/// constructs the bank system, installs the compatible vtables (with re-based stack copies from
/// `0x4839f0`/`0x483a10` when not in charge), sets the bank-sys vtable, allocates the 0x20-byte
/// buffer via `operator_new`, points its field at `self + 0x10` and stores the singleton at
/// `gp + 0x654`; returns `self`.
pub fn midi_banks_ctor(c: &mut Cpu, s0: u64, s3: u64, s2: u64, s1: u64) -> R<u64> {
    with_stack(c, 0xb0, |c, frame| {
        let this = s0 as u32;
        if s3 != 0 {
            let v1 = sx(this.wrapping_add(0x14));
            let v0 = sx(this.wrapping_add(0x1c));
            c.sw(this, v0);
            c.sw(this.wrapping_add(0x1f4), v1);
            call_full(c, SOUND_MANAGER_REF_CTOR, [v1, s1, s2, s1, 0, 0, 0, 0])?;
            let a0 = c.lw(this);
            call_full(c, SND_BANK_MAN_CTOR, [a0, 0, s2, s1, 0, 0, 0, 0])?;
        }
        call_full(c, MIDI_BANKS_BASE_CTOR, [s0, 0, s2, s1, 0, 0, 0, 0])?;

        let owner = rd32(c, this);
        let sub = rd32(c, owner.wrapping_add(CROWD_OWNER_MONITOR));
        wr32(c, sub.wrapping_add(4), VT_MIDI_SOUNDREF);
        let owner = rd32(c, this);
        wr32(c, owner.wrapping_add(CROWD_OWNER_VTABLE), VT_BANK_MONITOR);
        let owner = rd32(c, this);
        wr32(c, owner.wrapping_add(0x1d4), VT_MIDI_BANKMANAGER);

        let sndmidi_args;
        if s3 == 0 {
            let v1 = c.ld(VT_MIDI_SOUNDREF.wrapping_add(0x10));
            let t4 = frame.wrapping_add(0x20);
            let a0 = c.ld(VT_MIDI_SOUNDREF.wrapping_add(0x18));
            let a1 = c.ld(VT_MIDI_SOUNDREF);
            let v0 = c.ld(VT_MIDI_SOUNDREF.wrapping_add(0x8));
            c.sd(frame, a1);
            c.sd(frame.wrapping_add(0x18), a0);
            c.sd(frame.wrapping_add(0x10), v1);
            c.sd(frame.wrapping_add(0x8), v0);

            let owner1 = rd32(c, this);
            let lhu_a = c.lhu(VT_MIDI_SOUNDREF.wrapping_add(0x8)) as u32;
            let sub1 = rd32(c, owner1.wrapping_add(CROWD_OWNER_MONITOR));
            let t3 = c.ld(VT_MIDI_BANKMANAGER);
            c.sw(sub1.wrapping_add(4), frame as u64);
            let v1 = c.ld(VT_MIDI_BANKMANAGER.wrapping_add(0x28));
            let owner2 = rd32(c, this);
            let a3 = c.ld(VT_MIDI_BANKMANAGER.wrapping_add(0x8));
            let sub2 = rd32(c, owner2.wrapping_add(CROWD_OWNER_MONITOR));
            let t2 = c.ld(VT_MIDI_BANKMANAGER.wrapping_add(0x10));
            let delta1 = this.wrapping_sub(sub2.wrapping_sub(0x14));
            let t0 = c.ld(VT_MIDI_BANKMANAGER.wrapping_add(0x18));
            let a2 = c.ld(VT_MIDI_BANKMANAGER.wrapping_add(0x20));
            let a1 = c.ld(VT_MIDI_BANKMANAGER.wrapping_add(0x30));
            let a0_reg = sx(lhu_a.wrapping_add(delta1));
            c.sd(frame.wrapping_add(0x28), a3);
            c.sd(frame.wrapping_add(0x48), v1);
            c.sh(frame.wrapping_add(0x8), a0_reg as u64);
            c.sd(frame.wrapping_add(0x20), t3);
            c.sd(frame.wrapping_add(0x30), t2);
            c.sd(frame.wrapping_add(0x38), t0);
            c.sd(frame.wrapping_add(0x40), a2);
            c.sd(frame.wrapping_add(0x50), a1);
            c.sw(owner2.wrapping_add(0x1d4), t4 as u64);
            let lhu_b = c.lhu(VT_MIDI_BANKMANAGER.wrapping_add(0x8)) as u32;
            let owner3 = rd32(c, this);
            let delta2 = this.wrapping_sub(owner3.wrapping_sub(0x1c));
            let v1 = sx(lhu_b.wrapping_add(delta2));
            c.sh(frame.wrapping_add(0x28), v1 as u64);
            sndmidi_args = [a0_reg, a1, a2, a3, 0, 0, 0, 0];
        } else {
            sndmidi_args = [
                VT_BANK_MONITOR as u64,
                0x0048_0000,
                VT_MIDI_SOUNDREF as u64,
                0x0048_0000,
                0,
                0,
                0,
                0,
            ];
        }
        wr32(c, this.wrapping_add(0x0c), VT_BANKSYS);
        call_full(c, SNDMIDI_INIT, sndmidi_args)?;
        let alloc = call_full(
            c,
            OPERATOR_NEW,
            [ALLOC_SIZE as u64, ALLOC_TAG as u64, 0, 0, 0, 0, 0, 0],
        )?;
        c.sw(this.wrapping_add(0x10), alloc);
        c.sw(gp(c, GP_MIDI_SYS), s0);
        Ok(s0)
    })
}

// --- SSXAudioSystem_PlayFESound. ---------------------------------------------------------------

/// `void SSXAudioSystem_PlayFESound(SSXAudioSystem* self, int sound)` (0x00294f78): map the
/// 0..15 front-end sound id through the table at `0x482d60` to an audio code (`-1` for none,
/// `0x10`/`0x11`/`3`/`4`/`2`/`1`/`0xd`/`0x12`/`7` otherwise) and, when mapped, call vtable slot 1
/// (`+0xc` of the `self + 0xc` table) with `(0, code, self)`.
pub fn ssx_audio_system_play_fe_sound(c: &mut Cpu, audio_this: u64, sound: u64) -> R<u64> {
    let this = audio_this as u32;
    let mut code = u64::MAX;
    if sound < 0x10 {
        let entry = c.lw(PLAY_FE_TABLE.wrapping_add((sound as u32).wrapping_shl(2)));
        let target = entry as u32;
        code = match target {
            0x0029_4fac => u64::MAX,
            0x0029_4fb4 => 0x10,
            0x0029_4fbc => 0x11,
            0x0029_4fc4 => 0x3,
            0x0029_4fcc => 0x4,
            0x0029_4fd4 => 0x2,
            0x0029_4fdc => 0x1,
            0x0029_4fe4 => 0xd,
            0x0029_4fec => 0x12,
            0x0029_4ff4 => 0x7,
            other => {
                c.g[A0][0] = entry;
                c.g[A1][0] = sound;
                c.g[A2][0] = u64::MAX;
                c.g[A3][0] = audio_this;
                c.jump_out(other, PLAY_FE_ENTRY, PLAY_FE_END);
                return Ok(c.g[V0][0]);
            }
        };
    }
    if code == u64::MAX {
        return Ok(u64::MAX);
    }
    let vt = rd32(c, this.wrapping_add(AUDIO_VTABLE));
    let delta = c.lh(vt.wrapping_add(VT_SLOT1_DELTA)) as u32;
    let func = c.lw(vt.wrapping_add(VT_SLOT1_FN));
    let target = func as u32;
    let a0 = sx(this.wrapping_add(delta));
    let result = call_full(c, target, [a0 as u64, 0, code, audio_this, 0, 0, 0, 0])?;
    Ok(result)
}

// --- CrowdAudio_InstanceAddSource. -------------------------------------------------------------

/// `int CrowdAudio_InstanceAddSource(CrowdAudioInstance* self, SourceDesc* desc, int id)`
/// (0x002a5d08): find a free 12-byte slot among 15, link it to an existing per-id record (or
/// allocate one of the three 0x30-byte records), then append the 24-byte play-parameter
/// template into the shared crowd state (`gp + 0x608`), initialize its per-play tables, clamp
/// the descriptor's value into the entry byte, store the 64-bit callback key, call
/// `Audio_PlayPushedSound` and save its result on the record. Returns the slot index, or -1.
pub fn crowd_audio_instance_add_source(c: &mut Cpu, this: u32, desc: u32, id_arg: u64) -> R<i64> {
    let s5 = this;
    let s7 = id_arg;
    let a3_count = c.lw(s5.wrapping_add(CI_COUNT)) as i64;
    if !(a3_count < 15) {
        return Ok(-1);
    }
    let kind = rd32(c, desc.wrapping_add(DESC_KIND));
    let t2 = desc.wrapping_add(DESC_TABLE_24);
    let v1 = t2.wrapping_add(kind.wrapping_shl(2));
    let source = rd32(c, v1);
    if source == 0 {
        return Ok(-1);
    }
    // Scan the 15 source slots at self+0x20 for the first zero word (record first slot index).
    let mut s6: u32 = 0;
    let mut fp: i64 = -1;
    let mut slot_base = s5.wrapping_add(CI_SLOTS);
    let mut a0_scan = slot_base;
    let mut a2: u32 = 0;
    loop {
        if s6 != 0 {
            a2 = a2.wrapping_add(1);
        } else {
            let word = rd32(c, a0_scan);
            if word != 0 {
                a2 = a2.wrapping_add(1);
            } else {
                s6 = slot_base;
                fp = a2 as i32 as i64;
                a2 = a2.wrapping_add(1);
            }
        }
        slot_base = slot_base.wrapping_add(CI_SLOT_SIZE);
        a0_scan = a0_scan.wrapping_add(CI_SLOT_SIZE);
        if ((a2 as i32) as i64) < 15 {
            if event_due(c) {
                deliver_event_here(c, 0x002a_5dc8);
            }
            continue;
        }
        break;
    }

    let new_count = (a3_count as u32).wrapping_add(1);
    wr32(c, s5.wrapping_add(CI_COUNT), new_count);
    let mut rec_idx: u32 = 0;
    let mut rec_base_ptr = s5;
    let mut rec_offset: u32 = 0;
    let mut rec_ptr = s5.wrapping_add(CI_RECORDS);
    let kind = rd32(c, desc.wrapping_add(DESC_KIND));
    let idxp = kind.wrapping_shl(2).wrapping_add(t2);
    let slot_source = rd32(c, idxp);
    wr32(c, s6, slot_source);
    let kind = rd32(c, desc.wrapping_add(DESC_KIND));
    let tab38 = rd32(c, desc.wrapping_add(DESC_TABLE_38));
    let slot_word = rd32(c, tab38.wrapping_add(kind.wrapping_shl(2)));
    wr32(c, s6.wrapping_add(4), slot_word);

    // Find a record matching id_arg among the three at self+0xe0.
    loop {
        let rec0 = c.lw(rec_ptr);
        rec_idx = rec_idx.wrapping_add(1);
        if rec0 == s7 {
            if event_due(c) {
                deliver_event_here(c, 0x002a_5d74);
            }
            let inc =
                rd32(c, rec_base_ptr.wrapping_add(CI_RECORDS + CI_RECORD_COUNT)).wrapping_add(1);
            wr32(
                c,
                rec_base_ptr.wrapping_add(CI_RECORDS + CI_RECORD_COUNT),
                inc,
            );
            let rec_addr = s5.wrapping_add(rec_offset.wrapping_add(CI_RECORDS));
            wr32(c, s6.wrapping_add(CI_SLOT_RECORD), rec_addr);
            break;
        }
        rec_ptr = rec_ptr.wrapping_add(CI_RECORD_SIZE);
        rec_base_ptr = rec_base_ptr.wrapping_add(CI_RECORD_SIZE);
        let more = ((rec_idx as i32) as i64) < 3;
        rec_offset = rec_offset.wrapping_add(CI_RECORD_SIZE);
        if more {
            if event_due(c) {
                deliver_event_here(c, 0x002a_5e40);
            }
            continue;
        }
        break;
    }

    let count_now = c.lw(s5.wrapping_add(CI_COUNT));
    if count_now == 1 {
        let kind = rd32(c, desc.wrapping_add(DESC_KIND));
        let tab64 = rd32(c, desc.wrapping_add(DESC_TABLE_64));
        let value = rd32(c, tab64.wrapping_add(kind.wrapping_shl(2)));
        wr32(c, s5.wrapping_add(CI_FIELD_0), value);
        let kind = rd32(c, desc.wrapping_add(DESC_KIND));
        let tab3c = rd32(c, desc.wrapping_add(DESC_TABLE_3C));
        let value = rd32(c, tab3c.wrapping_add(kind.wrapping_shl(2)));
        wr32(c, s5.wrapping_add(CI_FIELD_17C), value);
        let srcp = rd32(c, s6);
        let quad = c.bus.read128(srcp);
        c.bus.write128(s5.wrapping_add(CI_ACTIVE_COPY), quad);
    }
    let slot_record = c.lw(s6.wrapping_add(CI_SLOT_RECORD));
    if slot_record != 0 {
        return Ok(fp);
    }

    // No linked record: find a free per-id record among the three at self+0xe8.
    let mut a0_scan = s5.wrapping_add(CI_RECORDS + CI_RECORD_COUNT);
    let mut v1_base = s5;
    let mut a1_off: u32 = 0;
    let scan_end = s5.wrapping_add(0x90);
    loop {
        let word = rd32(c, a0_scan);
        let rel = a1_off.wrapping_add(CI_RECORDS);
        if word == 0 {
            if event_due(c) {
                deliver_event_here(c, 0x002a_5d90);
            }
            let rec_addr = s5.wrapping_add(rel);
            wr32(c, s6.wrapping_add(CI_SLOT_RECORD), rec_addr);
            wr32(c, v1_base.wrapping_add(CI_RECORDS), s7 as u32);
            let cnt = rd32(c, v1_base.wrapping_add(CI_RECORDS + CI_RECORD_COUNT)).wrapping_add(1);
            wr32(c, v1_base.wrapping_add(CI_RECORDS + CI_RECORD_COUNT), cnt);
            let queued = rd32(c, s5.wrapping_add(CI_QUEUED)).wrapping_add(1);
            wr32(c, s5.wrapping_add(CI_QUEUED), queued);
            break;
        }
        v1_base = v1_base.wrapping_add(CI_RECORD_SIZE);
        a0_scan = a0_scan.wrapping_add(CI_RECORD_SIZE);
        let more = ((v1_base as i32) as i64) < ((scan_end as i32) as i64);
        a1_off = a1_off.wrapping_add(CI_RECORD_SIZE);
        if more {
            if event_due(c) {
                deliver_event_here(c, 0x002a_5ec8);
            }
            continue;
        }
        break;
    }

    // Append the play-parameter template to the shared crowd monitor.
    let source_copy_ptr = rd32(c, s6);
    let record_ptr = rd32(c, s6.wrapping_add(CI_SLOT_RECORD));
    let quad = c.bus.read128(source_copy_ptr);
    let s2_ptr = rd32(c, gp(c, GP_CROWD_MANAGER));
    c.bus
        .write128(record_ptr.wrapping_add(CI_RECORD_DATA), quad);
    let s0 = rd32(c, s2_ptr);
    let s4 = rd32(c, s5.wrapping_add(CI_HANDLE));
    let s1 = s0.wrapping_add(MGR_DESC);
    let new_cursor = rd32(c, s0.wrapping_add(MGR_CURSOR)).wrapping_add(1);
    wr32(c, s0.wrapping_add(MGR_CURSOR), new_cursor);
    let cursor = rd32(c, s0.wrapping_add(MGR_CURSOR));
    let entries = rd32(c, s1.wrapping_add(MGR_RECORD_BASE));
    let dest = entries.wrapping_add(cursor.wrapping_mul(MGR_ENTRY_SIZE));
    let q0 = Addr(s0.wrapping_add(MGR_TEMPLATE)).read_u64_unaligned(c);
    let q1 = Addr(s0.wrapping_add(MGR_TEMPLATE + 8)).read_u64_unaligned(c);
    let q2 = Addr(s0.wrapping_add(MGR_TEMPLATE + 0x10)).read_u64_unaligned(c);
    Addr(dest).write_u64_unaligned(c, q0);
    Addr(dest.wrapping_add(8)).write_u64_unaligned(c, q1);
    Addr(dest.wrapping_add(0x10)).write_u64_unaligned(c, q2);

    let idx = rd32(c, s0.wrapping_add(MGR_CURSOR));
    wr32(
        c,
        s0.wrapping_add(idx.wrapping_shl(2))
            .wrapping_add(MGR_SAVE_1FC),
        0,
    );
    let idx = rd32(c, s0.wrapping_add(MGR_CURSOR));
    let arr34 = rd32(c, s1.wrapping_add(MGR_ARR_34));
    wr32(c, arr34.wrapping_add(idx.wrapping_shl(2)), 0);
    let idx_a3 = rd32(c, s0.wrapping_add(MGR_CURSOR));
    let idx_a0 = rd32(c, s0.wrapping_add(MGR_CURSOR));
    let entries = rd32(c, s1.wrapping_add(MGR_RECORD_BASE));
    let arr38 = rd32(c, s1.wrapping_add(MGR_ARR_38));
    let at_a3 = arr38.wrapping_add(idx_a3.wrapping_shl(2));
    let at_a0 = entries.wrapping_add(idx_a0.wrapping_mul(MGR_ENTRY_SIZE));
    let first_byte = c.lb(at_a0) as u32;
    wr32(c, at_a3, first_byte);
    let idx = rd32(c, s0.wrapping_add(MGR_CURSOR));
    let arr3c = rd32(c, s1.wrapping_add(MGR_ARR_3C));
    wr32(c, arr3c.wrapping_add(idx.wrapping_shl(2)), 0);
    let idx = rd32(c, s0.wrapping_add(MGR_CURSOR));
    let memset_at = s1
        .wrapping_add(idx.wrapping_shl(3))
        .wrapping_add(MGR_EMBEDDED);
    let memset_a3 = sx(at_a3);
    let memset_t0 = sx(entries);
    call_full(
        c,
        LIBC_MEMSET,
        [
            sx(memset_at),
            0,
            MGR_CLEAR_SIZE as u64,
            memset_a3,
            memset_t0,
            0,
            0,
            0,
        ],
    )?;

    let idx = rd32(c, s0.wrapping_add(MGR_CURSOR));
    let arr60 = rd32(c, s1.wrapping_add(MGR_ARR_60));
    wr32(c, arr60.wrapping_add(idx.wrapping_shl(2)), 0);
    let idx = rd32(c, s0.wrapping_add(MGR_CURSOR));
    let arr64 = rd32(c, s1.wrapping_add(MGR_ARR_64));
    wr32(c, arr64.wrapping_add(idx.wrapping_shl(2)), 0);
    let idx = rd32(c, s0.wrapping_add(MGR_CURSOR));
    let arr68 = rd32(c, s1.wrapping_add(MGR_ARR_68));
    wr32(c, arr68.wrapping_add(idx.wrapping_shl(2)), 0);
    let idx = rd32(c, s0.wrapping_add(MGR_CURSOR));
    let arr6c = rd32(c, s1.wrapping_add(MGR_ARR_6C));
    wr32(c, arr6c.wrapping_add(idx.wrapping_shl(2)), 0);
    let idx = rd32(c, s0.wrapping_add(MGR_CURSOR));
    let arr70 = rd32(c, s1.wrapping_add(MGR_ARR_70));
    wr32(
        c,
        arr70.wrapping_add(idx.wrapping_shl(4)).wrapping_add(4),
        0,
    );
    let idx = rd32(c, s0.wrapping_add(MGR_CURSOR));
    let arr70 = rd32(c, s1.wrapping_add(MGR_ARR_70));
    wr32(c, arr70.wrapping_add(idx.wrapping_shl(4)), 0x64);
    let idx = rd32(c, s0.wrapping_add(MGR_CURSOR));
    let arr70 = rd32(c, s1.wrapping_add(MGR_ARR_70));
    wr32(
        c,
        arr70.wrapping_add(idx.wrapping_shl(4)).wrapping_add(8),
        0x5a,
    );
    let idx = rd32(c, s0.wrapping_add(MGR_CURSOR));
    let arr70 = rd32(c, s1.wrapping_add(MGR_ARR_70));
    wr32(
        c,
        arr70.wrapping_add(idx.wrapping_shl(4)).wrapping_add(0xc),
        0x32,
    );
    let idx = rd32(c, s0.wrapping_add(MGR_CURSOR));
    let arr74 = rd32(c, s1.wrapping_add(MGR_ARR_74));
    wr32(c, arr74.wrapping_add(idx.wrapping_shl(2)), 0);
    let idx = rd32(c, s0.wrapping_add(MGR_CURSOR));
    let arr80 = rd32(c, s1.wrapping_add(MGR_ARR_80));
    wr32(c, arr80.wrapping_add(idx.wrapping_shl(2)), 0);
    let idx = rd32(c, s0.wrapping_add(MGR_CURSOR));
    let arr84 = rd32(c, s1.wrapping_add(MGR_ARR_84));
    wr32(c, arr84.wrapping_add(idx.wrapping_shl(2)), 0);
    let idx = rd32(c, s0.wrapping_add(MGR_CURSOR));
    let arr78 = rd32(c, s1.wrapping_add(MGR_ARR_78));
    wr32(c, arr78.wrapping_add(idx.wrapping_shl(2)), 0x7f);
    let idx = rd32(c, s0.wrapping_add(MGR_CURSOR));
    let arr7c = rd32(c, s1.wrapping_add(MGR_ARR_7C));
    wr32(c, arr7c.wrapping_add(idx.wrapping_shl(2)), 1);

    // Per-play metadata in the shared state (old lines 342..470).
    let s0_first = rd32(c, s2_ptr);
    let table4 = rd32(c, s2_ptr.wrapping_add(4));
    let idx = rd32(c, s0_first.wrapping_add(MGR_CURSOR));
    let at = table4.wrapping_add(idx.wrapping_shl(2));
    wr32(c, at, s4);
    let s0_second = rd32(c, s2_ptr);
    let table8 = rd32(c, s2_ptr.wrapping_add(8));
    let idx = rd32(c, s0_second.wrapping_add(MGR_CURSOR));
    let at = table8.wrapping_add(idx.wrapping_shl(2));
    wr32(c, at, s7 as u32);

    let s2_reload = rd32(c, gp(c, GP_CROWD_MANAGER));
    let rec_ptr_now = rd32(c, s6.wrapping_add(CI_SLOT_RECORD));
    let s0b = rd32(c, s2_reload);
    let rec_data = rec_ptr_now.wrapping_add(CI_RECORD_DATA);
    let idx = rd32(c, s0b.wrapping_add(MGR_CURSOR));
    let at = s0b
        .wrapping_add(idx.wrapping_shl(2))
        .wrapping_add(MGR_SAVE_1FC);
    wr32(c, at, rec_data);
    let a1 = rd32(c, s2_reload);
    let slot_word = rd32(c, s6.wrapping_add(4));
    let idx = rd32(c, a1.wrapping_add(MGR_CURSOR));
    let s1b = a1.wrapping_add(MGR_DESC);
    let arr38b = rd32(c, s1b.wrapping_add(MGR_ARR_38));
    let at = arr38b.wrapping_add(idx.wrapping_shl(2));
    wr32(c, at, slot_word);
    let idx = rd32(c, a1.wrapping_add(MGR_CURSOR));
    let arr38c = rd32(c, s1b.wrapping_add(MGR_ARR_38));
    let count_idx = rd32(c, s1b.wrapping_add(0x1c));
    let entries_b = rd32(c, s1b.wrapping_add(MGR_RECORD_BASE));
    let table_off = idx.wrapping_mul(MGR_ENTRY_SIZE);
    let val_at = arr38c.wrapping_add(count_idx.wrapping_shl(2));
    let entry_at = entries_b.wrapping_add(table_off);
    let val = c.lw(val_at) as i64;
    let clamped = if val < 0 {
        0u32
    } else if val < 127 {
        val as u32
    } else {
        0x7f
    };
    c.sb(entry_at, clamped as u64);

    // 0x2a61cc: fill the per-play arrays and call Audio_PlayPushedSound.
    let a0_gp = rd32(c, gp(c, GP_CROWD_MANAGER));
    let a1_17c = rd32(c, s5.wrapping_add(CI_FIELD_17C));
    let s0 = rd32(c, a0_gp);
    let idx = rd32(c, s0.wrapping_add(MGR_CURSOR));
    let arr214 = rd32(c, s0.wrapping_add(0x214));
    let at = arr214.wrapping_add(idx.wrapping_shl(2));
    wr32(c, at, a1_17c);
    let v1_gp = rd32(c, gp(c, GP_CROWD_MANAGER));
    let s0 = rd32(c, v1_gp);
    let idx = rd32(c, s0.wrapping_add(MGR_CURSOR));
    let arr24c = rd32(c, s0.wrapping_add(0x24c));
    let at = arr24c.wrapping_add(idx.wrapping_shl(2));
    wr32(c, at, 1);
    let a0_gp = rd32(c, gp(c, GP_CROWD_MANAGER));
    let a1_this0 = c.lw(s5);
    let s0 = rd32(c, a0_gp);
    let idx = rd32(c, s0.wrapping_add(MGR_CURSOR));
    let arr23c = rd32(c, s0.wrapping_add(0x23c));
    let at = arr23c.wrapping_add(idx.wrapping_shl(2));
    wr32(c, at, a1_this0 as u32);
    let v1_gp = rd32(c, gp(c, GP_CROWD_MANAGER));
    let s0 = rd32(c, v1_gp);
    let key = Addr(KEY_CALLBACK).read_u64_unaligned(c);
    let s1_key = s0.wrapping_add(MGR_DESC);
    let idx = rd32(c, s0.wrapping_add(MGR_CURSOR));
    let key_dest = s1_key
        .wrapping_add(idx.wrapping_shl(3))
        .wrapping_add(MGR_EMBEDDED);
    Addr(key_dest).write_u64_unaligned(c, key);
    let a0_gp = rd32(c, gp(c, GP_CROWD_MANAGER));
    let s0 = rd32(c, a0_gp);
    let idx = rd32(c, s0.wrapping_add(MGR_CURSOR));
    let arr238 = rd32(c, s0.wrapping_add(0x238));
    let at = arr238.wrapping_add(idx.wrapping_shl(2));
    wr32(c, at, s5);
    let v1_gp = rd32(c, gp(c, GP_CROWD_MANAGER));
    let s0 = rd32(c, v1_gp);
    let idx = rd32(c, s0.wrapping_add(MGR_CURSOR));
    let arr254 = rd32(c, s0.wrapping_add(0x254));
    let at = arr254.wrapping_add(idx.wrapping_shl(2));
    wr32(c, at, 0);
    let play_a0 = c.lw(gp(c, GP_CROWD_MANAGER));
    let play_a1 = a1_this0;
    let played = call_full(
        c,
        AUDIO_PLAY_PUSHED_SOUND,
        [play_a0, play_a1, 1, KEY_CALLBACK as u64, key, 0, 0, 0],
    )?;
    let rec_ptr_final = rd32(c, s6.wrapping_add(CI_SLOT_RECORD));
    wr32(c, rec_ptr_final.wrapping_add(4), played as u32);
    Ok(fp)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_i64(c: &mut Cpu, ra: u64, r: R<i64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v as u64;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_crowd_audio_add_source(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_audio_add_source(c, arg(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_crowd_audio_stop_all(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_audio_stop_all(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_ini_parser_read_float(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = ini_parser_read_float(c, arg(c, 0)) {
        set_fret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_midi_banks_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = midi_banks_ctor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_ssx_audio_system_play_fe_sound(c: &mut Cpu) {
    if c.pc != PLAY_FE_ENTRY {
        let pc = c.pc;
        c.jump_out(pc, PLAY_FE_ENTRY, PLAY_FE_END);
        return;
    }
    let ra = c.g[RA][0];
    let r = ssx_audio_system_play_fe_sound(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_crowd_audio_instance_add_source(c: &mut Cpu) {
    if c.pc != INSTANCE_ADD_SOURCE_ENTRY {
        let pc = c.pc;
        c.jump_out(pc, INSTANCE_ADD_SOURCE_ENTRY, INSTANCE_ADD_SOURCE_END);
        return;
    }
    let ra = c.g[RA][0];
    let r = crowd_audio_instance_add_source(c, arg(c, 0), arg(c, 1), arg64(c, 2));
    done_i64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002a_7678,
        a_crowd_audio_add_source,
        "CrowdAudio_AddSource",
    ),
    (0x002a_7718, a_crowd_audio_stop_all, "CrowdAudio_StopAll"),
    (0x002a_8140, a_midi_banks_ctor, "MIDIBanks_ctor"),
    (0x002a_7e60, a_ini_parser_read_float, "IniParser_ReadFloat"),
    (
        0x0029_4f78,
        a_ssx_audio_system_play_fe_sound,
        "SSXAudioSystem_PlayFESound",
    ),
    (
        0x002a_5d08,
        a_crowd_audio_instance_add_source,
        "CrowdAudio_InstanceAddSource",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};

    const GATE: u32 = DATA + 0x2470;
    const MAGIC: u32 = 0x5e20_0038;
    const RESULT: u32 = DATA + 0x10f00;
    const CFG: u32 = DATA + 0x11000;

    const CFG_RET_5D08: u32 = 0x00;
    const CFG_RET_D410: u32 = 0x08;
    const CFG_RET_B6B0: u32 = 0x10;
    const CFG_RET_NEW: u32 = 0x18;
    const CFG_RET_2906B8: u32 = 0x20;

    // The real implementation of the monitor `DestroyAll1` slot and the audio-system slot 1.
    const BANK_MONITOR_STOP_BY_CALLBACK: u32 = 0x002a_d410;
    const AUDIO_PLAY_SOUND: u32 = 0x002b_a6b0;

    const JOURNAL: u32 = DATA + 0x11100;
    const J_MEMSET_T0: u32 = JOURNAL + 0x00;
    const J_PUSHED_T0: u32 = JOURNAL + 0x08;

    // The MIDIBanks_ctor rodata vtable tables (from orig/SLUS_207.72).
    const VT39F0: [u32; 8] = [
        0x0000_ffec,
        0x0000_0000,
        0x0000_ffec,
        0x002a_82d8,
        0x0000_0000,
        0x002a_df80,
        0x0000_0000,
        0x0000_0000,
    ];
    const VT3A10: [u32; 14] = [
        0x0000_ffe4,
        0x0000_0000,
        0x0000_ffe4,
        0x002a_82d8,
        0x0000_0000,
        0x0028_beb8,
        0x0000_0000,
        0x0028_bee0,
        0x0000_0000,
        0x0028_bf10,
        0x0000_0000,
        0x0028_bf38,
        0x0000_0000,
        0x0000_0000,
    ];

    // The SSXAudioSystem_PlayFESound jump table (from orig/SLUS_207.72).
    const PLAY_FE_HANDLERS: [u32; 16] = [
        0x0029_4fc4,
        0x0029_4fcc,
        0x0029_4fd4,
        0x0029_4fdc,
        0x0029_4fe4,
        0x0029_4fac,
        0x0029_4fac,
        0x0029_4fb4,
        0x0029_4fbc,
        0x0029_4fc4,
        0x0029_4fcc,
        0x0029_4fd4,
        0x0029_4fdc,
        0x0029_4fe4,
        0x0029_4fec,
        0x0029_4ff4,
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn put_words(c: &mut Cpu, a: u32, words: &[u32]) {
        for (i, w) in words.iter().enumerate() {
            c.bus.write32(a.wrapping_add(4 * i as u32), *w);
        }
    }

    fn cfg64(c: &mut Cpu, off: u32) -> u64 {
        c.bus.read64(CFG + off)
    }

    fn answer(c: &mut Cpu, v: u64) {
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

            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_instance_add_source s08 OVERRIDE_002A5D08 f_002a5d08__generated |c| {
            let v = cfg64(c, CFG_RET_5D08);
            answer(c, v)
        };
        fake_remove_all_sources s08 OVERRIDE_002A6430 f_002a6430__generated |c| {
            answer(c, 0)
        };
        fake_destroy_all1 s08 OVERRIDE_002AD410 f_002ad410__generated |c| {
            let v = cfg64(c, CFG_RET_D410);
            answer(c, v)
        };
        fake_sound_manager_ref_ctor s08 OVERRIDE_002ADE88 f_002ade88__generated |c| {
            answer(c, 0)
        };
        fake_snd_bank_man_ctor s07 OVERRIDE_0028B9B8 f_0028b9b8__generated |c| {
            answer(c, 0)
        };
        fake_midi_banks_base_ctor s07 OVERRIDE_0028FD00 f_0028fd00__generated |c| {
            answer(c, 0)
        };
        fake_sndmidi_init s13 OVERRIDE_003B97D8 f_003b97d8__generated |c| {
            answer(c, 0)
        };
        fake_operator_new s10 OVERRIDE_00317E30 f_00317e30__generated |c| {
            let v = cfg64(c, CFG_RET_NEW);
            answer(c, v)
        };
        fake_play_sound s08 OVERRIDE_002BA6B0 f_002ba6b0__generated |c| {
            let v = cfg64(c, CFG_RET_B6B0);
            answer(c, v)
        };
        fake_play_pushed s07 OVERRIDE_002906B8 f_002906b8__generated |c| {
            let t0 = c.g[T0][0];
            c.bus.write64(J_PUSHED_T0, t0);
            let v = cfg64(c, CFG_RET_2906B8);
            answer(c, v)
        };
        fake_skip_whitespace s08 OVERRIDE_002A78F8 f_002a78f8__generated |c| {
            answer(c, 0)
        };
        fake_read_token s08 OVERRIDE_002A7DA0 f_002a7da0__generated |c| {
            // The next token: the text at READ_FLOAT_TEXT, copied into the parser's buffer.
            let p = c.g[A0][0] as u32;
            let mut i = 0;
            loop {
                let b = c.bus.read8(READ_FLOAT_TEXT + i);
                c.bus.write8(p.wrapping_add(0xc).wrapping_add(i), b);
                if b == 0 {
                    break;
                }
                i += 1;
            }
            answer(c, 0)
        };
        fake_sscanf s15 OVERRIDE_004178B0 f_004178b0__generated |c| {
            // The typed `ReadFloat` scans the token itself (`scan_float`): the old body's call
            // runs for real, folded, its out-record being the old frame's private slot.
            fakes::fold(c, ssx3_ee::s15::f_004178b0__generated)
        };
        fake_memset s15 OVERRIDE_00416210 f_00416210__generated |c| {
            let t0 = c.g[T0][0];
            c.bus.write64(J_MEMSET_T0, t0);
            answer(c, 0)
        };
    }

    macro_rules! wrapped {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    fn base(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * (seed & 0x1ff)));
        arm(c);
        c.bus.write64(RESULT, 0);
        r
    }

    fn run_at(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary(old, typed, seeds, &|c, seed| {
            let mut r = base(c, seed, entry);
            fix(c, &mut r, seed);
        });
    }

    // --- IniParser_ReadFloat -------------------------------------------------------------------

    const READ_FLOAT_PARSER: u32 = DATA + 0x24000;
    const READ_FLOAT_TEXT: u32 = DATA + 0x24400;

    // The result is `f0`: stored whole next to the integer result.
    fn old_read_float(c: &mut Cpu) {
        ssx3_ee::s08::f_002a7e60__generated(c);
        let f0 = c.f[0] as u64;
        c.bus.write64(RESULT, f0);
    }

    fn new_read_float(c: &mut Cpu) {
        a_ini_parser_read_float(c);
        let f0 = c.f[0] as u64;
        c.bus.write64(RESULT, f0);
    }

    // Branches: a token with a number (plain, signed, padded with white space, fraction only,
    // exponent, an exponent without digits, trailing text) and a token with none (letters, empty,
    // a lone sign or point). The old frame's out slot is zero, so a token without a number
    // gives 0.0 on both sides.
    const READ_FLOAT_TOKENS: &[&[u8]] = &[
        b"1.5",
        b"-2",
        b"0.1",
        b"3.14159",
        b"1e3",
        b"1e-3",
        b".5",
        b"5.",
        b"abc",
        b"",
        b"-",
        b".",
        b"1e",
        b"+7.25e1",
        b"123456789.123",
        b"0.000001",
        b"16777217",
        b"  2.5x",
        b"-0.0",
    ];

    #[test]
    fn ini_parser_read_float_boundary() {
        // The old body's `sscanf` initialises newlib's stdio/reent statics (0x454690.., 0x454834..);
        // the owned-value scan never touches them and only libc code reads them (lazily
        // initialised), so that range is skipped. The parser object itself is compared.
        fakes::boundary_mapped(
            old_read_float,
            new_read_float,
            38,
            &|c, seed| {
                let mut r = fakes::machine_rt(c, seed, MAGIC as u64 ^ 0x2a7e60, 0);
                crate::difftest::elf_image(c);
                c.pc = 0x002a_7e60;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                arm(c);
                c.bus.write64(RESULT, 0);
                for a in (crate::difftest::SP - 0x100..crate::difftest::SP).step_by(4) {
                    c.bus.write32(a, 0);
                }
                fill(c, &mut r, READ_FLOAT_PARSER, 0x40 / 4);
                let token = READ_FLOAT_TOKENS[seed as usize % READ_FLOAT_TOKENS.len()];
                for (i, b) in token.iter().enumerate() {
                    c.bus.write8(READ_FLOAT_TEXT + i as u32, *b);
                }
                c.bus.write8(READ_FLOAT_TEXT + token.len() as u32, 0);
                c.g[A0][0] = sx(READ_FLOAT_PARSER);
            },
            fakes::kernel_map,
            &[0x0045_4000..0x0045_5000],
        );
    }

    // --- CrowdAudio_AddSource ------------------------------------------------------------------

    wrapped!(old_add_source, ssx3_ee::s08::f_002a7678__generated);
    wrapped!(new_add_source, a_crowd_audio_add_source);

    // Branches: voice base null (return -1, no call, no decrement); owner/monitor table lookup
    // for kinds 0..3; InstanceAddSource returning negative (kept whole), zero, low-word-zero
    // with high bits clear (sign-extended shift), and positive with the low word's high bit set.
    #[test]
    fn crowd_audio_add_source_boundary() {
        let this = DATA + 0x20000;
        let owner = DATA + 0x21000;
        let voices = DATA + 0x22000;
        let table = DATA + 0x23000;
        run_at(
            old_add_source,
            new_add_source,
            0x002a_7678,
            80,
            &|c, r, seed| {
                fill(c, r, this, 0x200 / 4);
                fill(c, r, owner, 0x240 / 4);
                fill(c, r, voices, 0x400 / 4);
                fill(c, r, table, 0x40 / 4);
                put32(c, this + 0x0, owner);
                put32(c, this + 0x18, if seed % 7 == 0 { 0 } else { voices });
                put32(c, this + 0x1f4, r.next_u32());
                let kind = seed % 4;
                put32(c, owner + 0x1d8 + 0x1c, kind);
                put32(c, owner + 0x1d8 + 0x64, table);
                for k in 0..4u32 {
                    put32(c, table + 4 * k, r.next_u32());
                }
                let handle = match seed % 6 {
                    0 => 0xffff_ffff_8000_0000u64,
                    1 => u64::MAX,
                    2 => 0x8000_0000_0000_0001u64,
                    3 => 0x0000_0001_8000_0100u64,
                    4 => 0x0000_0000_0000_0000u64,
                    _ => (r.next_u32() as u64) | 0x1000,
                };
                put64(c, CFG + CFG_RET_5D08, handle);
                c.g[A0][0] = sx(this);
                c.g[A1][0] = ((seed as u64) << 32) | (0x1234_0000u64 + seed as u64);
            },
        );
    }

    // --- CrowdAudio_StopAll --------------------------------------------------------------------

    wrapped!(old_stop_all, ssx3_ee::s08::f_002a7718__generated);
    wrapped!(new_stop_all, a_crowd_audio_stop_all);

    // Branches: count <= 0 (0, -1, 0x80000000) skips the removal loop; positive counts 1..6
    // call InstanceRemoveAllSources with f12 = 0 for each voice; the monitor vtable slot +0x18
    // delta is signed and its 64-bit key comes from 0x4a3700 (varied high/low words).
    #[test]
    fn crowd_audio_stop_all_boundary() {
        let this = DATA + 0x20000;
        let voices = DATA + 0x22000;
        let owner = DATA + 0x24000;
        let vt = DATA + 0x25000;
        run_at(
            old_stop_all,
            new_stop_all,
            0x002a_7718,
            80,
            &|c, r, seed| {
                fill(c, r, this, 0x40 / 4);
                fill(c, r, voices, 0x400 / 4);
                fill(c, r, owner, 0x1000 / 4);
                fill(c, r, vt, 0x40 / 4);
                put32(c, this + 0x0, owner);
                let count = match seed % 6 {
                    0 => 0u32,
                    1 => 0xffff_ffff,
                    2 => 0x8000_0000,
                    3 => 1,
                    4 => 2,
                    _ => 3 + (r.next_u32() % 4),
                };
                put32(c, this + 0x14, count);
                put32(c, this + 0x18, voices);
                put32(c, owner + 0xab0, vt);
                let delta = ((seed % 9) as i32 - 4) * 0x10;
                c.bus.write16(vt + 0x18, delta as u16);
                put32(c, vt + 0x1c, BANK_MONITOR_STOP_BY_CALLBACK);
                let key = if seed % 5 == 0 {
                    0x002a_77a8_ffff_0000u64
                } else {
                    ((r.next_u32() as u64) << 32) | r.next_u32() as u64
                };
                put64(c, KEY_CALLBACK, key);
                put64(c, CFG + CFG_RET_D410, r.next_u32() as u64 | (1u64 << 40));
                c.g[A0][0] = sx(this);
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
                c.f[12] = r.next_u32();
                c.f[13] = r.next_u32();
            },
        );
    }

    // --- MIDIBanks_ctor -------------------------------------------------------------------------

    wrapped!(old_midi_banks_ctor, ssx3_ee::s08::f_002a8140__generated);
    wrapped!(new_midi_banks_ctor, a_midi_banks_ctor);

    // Branches: in_charge (A1) zero (no SoundManagerRef/BankManager ctors, stack vtable copies
    // from 0x4839f0/0x483a10 with patched deltas, pointing the object at them) and nonzero
    // (including high-word-only), with the direct vtable stores; the 64-bit argument registers
    // are forwarded whole; the operator_new result's high bits are discarded at `self+0x10`.
    #[test]
    fn midi_banks_ctor_boundary() {
        let this = DATA + 0x20000;
        let owner = DATA + 0x21000;
        let sub = DATA + 0x22000;
        run_at(
            old_midi_banks_ctor,
            new_midi_banks_ctor,
            0x002a_8140,
            80,
            &|c, r, seed| {
                fill(c, r, this, 0x1000 / 4);
                fill(c, r, owner, 0x1000 / 4);
                fill(c, r, sub, 0x100 / 4);
                put_words(c, VT_MIDI_SOUNDREF, &VT39F0);
                put_words(c, VT_MIDI_BANKMANAGER, &VT3A10);
                put32(c, this, owner);
                put32(c, owner + 0x1d8, sub);
                put64(
                    c,
                    CFG + CFG_RET_NEW,
                    0x1234_0000_0000u64 | ((seed as u64) & 0xffff),
                );
                let in_charge = match seed % 5 {
                    0 => 0u64,
                    1 => 1u64,
                    2 => 2u64,
                    3 => 0x0000_0001_0000_0000u64,
                    _ => 0xffff_ffff_ffff_ffffu64,
                };
                let this_arg = if seed % 7 == 0 {
                    0x0000_0002_0000_0000u64 | this as u64
                } else {
                    sx(this) as u64
                };
                let arg2 = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                let arg3 = ((seed as u64) << 32) | (0x8000_0000u64 + seed as u64);
                c.g[A0][0] = this_arg;
                c.g[A1][0] = in_charge;
                c.g[A2][0] = arg2;
                c.g[A3][0] = arg3;
            },
        );
    }

    // --- SSXAudioSystem_PlayFESound ------------------------------------------------------------

    wrapped!(old_play_fe, ssx3_ee::s08::f_00294f78__generated);
    wrapped!(new_play_fe, a_ssx_audio_system_play_fe_sound);

    // Branches: sound >= 16 (unsigned 64-bit, including high-word-only values -> -1, no call);
    // sounds 0..15 through the real 0x482d60 table (all ten mapped codes plus -1 targets), and a
    // forged unknown table target that leaves through jump_out with the dispatcher registers;
    // the vtable slot +0x8 delta signed and the slot-1 call with (0, code, self) and f12/f13
    // untouched.
    #[test]
    fn ssx_audio_system_play_fe_sound_boundary() {
        let this = DATA + 0x20000;
        let vt = DATA + 0x21000;
        run_at(old_play_fe, new_play_fe, 0x0029_4f78, 160, &|c, r, seed| {
            fill(c, r, this, 0x100 / 4);
            fill(c, r, vt, 0x40 / 4);
            put32(c, this + 0x0c, vt);
            let delta = ((seed % 9) as i32 - 4) * 8;
            c.bus.write16(vt + 8, delta as u16);
            put32(c, vt + 0x0c, AUDIO_PLAY_SOUND);
            put_words(c, PLAY_FE_TABLE, &PLAY_FE_HANDLERS);
            let sound = match seed % 8 {
                0 => 0x10u64,
                1 => 0x0000_0001_0000_0000u64,
                2 => u64::MAX,
                3 => r.next_u32() as u64 | 0x20,
                _ => ((seed / 8) % 16) as u64,
            };
            if seed % 37 == 36 {
                let idx = (sound as u32) & 15;
                put32(c, PLAY_FE_TABLE + 4 * idx, 0xdead_0200);
                c.g[A1][0] = idx as u64;
            } else {
                c.g[A1][0] = sound;
            }
            let ret = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            put64(c, CFG + CFG_RET_B6B0, ret);
            c.g[A0][0] = if seed % 5 == 0 {
                0x0000_0001_0000_0000u64 | this as u64
            } else {
                sx(this) as u64
            };
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
        });
    }

    // --- CrowdAudio_InstanceAddSource ----------------------------------------------------------

    wrapped!(old_instance_add_source, ssx3_ee::s08::f_002a5d08__generated);
    wrapped!(new_instance_add_source, a_crowd_audio_instance_add_source);

    // Branches: count >= 15 (15/16, return -1), negative count, and 0..14; descriptor kind 0..3
    // with the selected source table entry zero (return -1) or a valid source pointer; slot scan
    // finding slot 0, a random slot, slot 14, and no free slot (S6 = 0); per-id record match at
    // index 0/1/2 (early return of the slot index) and no match; count == 1 active-source copy
    // and field initialisation; free per-id record at index 0/1/2 and none; the push block's
    // unaligned template copy, all table clears/constants, the memset (with the old a3/t0
    // lanes), the signed clamp of the selected table word (negative -> 0, 0..126 -> itself,
    // 127/above -> 0x7f), the 64-bit key copy, the per-play arrays (with S2/S7/this/handle) and
    // the Audio_PlayPushedSound call (with the old a1/a2/a3/t0 lanes) whose result low word is
    // stored on the record.
    #[test]
    fn crowd_audio_instance_add_source_boundary() {
        let this = DATA + 0x20000;
        let desc = DATA + 0x20200;
        let src = DATA + 0x20400;
        let s2 = DATA + 0x20500;
        let s0 = DATA + 0x21000;
        let tables = DATA + 0x30000;
        let base = |i: u32| tables + 0x400 * i;
        run_at(
            old_instance_add_source,
            new_instance_add_source,
            0x002a_5d08,
            200,
            &|c, r, seed| {
                for i in 0..19u32 {
                    fill(c, r, base(i), 0x400 / 4);
                }
                fill(c, r, this, 0x200 / 4);
                fill(c, r, desc, 0x100 / 4);
                fill(c, r, src, 0x100 / 4);
                fill(c, r, s2, 0x40 / 4);
                fill(c, r, s0, 0x400 / 4);

                let kind = seed % 4;
                for k in 0..4u32 {
                    put32(c, desc + 0x24 + 4 * k, src + 16 * k);
                }
                if seed % 17 == 0 {
                    put32(c, desc + 0x24 + 4 * kind, 0);
                }
                put32(c, desc + 0x1c, kind);
                put32(c, desc + 0x38, base(14));
                put32(c, desc + 0x3c, base(15));
                put32(c, desc + 0x64, base(16));
                // Slot+4 = DESC+0x38[kind]: negative, small, 127, >=127 across kinds.
                let clamp_words = [0xffff_ffffu32, 0x0000_002a, 0x0000_007f, 0x0000_0200];
                for k in 0..4u32 {
                    put32(c, base(14) + 4 * k, clamp_words[k as usize]);
                }

                let counts = [0u32, 1, 2, 3, 5, 14, 15, 16, 0xffff_ffff];
                let count = counts[(seed % counts.len() as u32) as usize];
                put32(c, this + 0xd4, count);
                put32(c, this + 0x0, r.next_u32());
                put32(c, this + 0xd8, r.next_u32());
                put32(c, this + 0x170, r.next_u32());
                put32(c, this + 0x17c, r.next_u32());
                // 15 slots of 0xc bytes; one free (or none), other words varied.
                let free = match (seed / 9) % 6 {
                    0 => Some(0u32),
                    1 => Some(seed % 15),
                    2 => Some(14),
                    3 => None,
                    4 => Some(5),
                    _ => Some((seed / 3) % 15),
                };
                for i in 0..15u32 {
                    let slot = this + 0x20 + 12 * i;
                    put32(c, slot + 4, r.next_u32());
                    if free == Some(i) {
                        put32(c, slot, 0);
                        put32(c, slot + 8, 0);
                    } else {
                        put32(c, slot, 1 + (r.next_u32() % 3));
                        put32(c, slot + 8, r.next_u32());
                    }
                }
                // Three per-id records at this+0xe0.
                let rec_case = (seed / 6) % 8;
                let id_word = if (seed / 48) % 3 == 0 {
                    0xffff_fff8u32
                } else {
                    1 + ((seed / 48) % 7) as u32
                };
                let s7 = sx(id_word);
                for i in 0..3u32 {
                    let rec = this + 0xe0 + 0x30 * i;
                    let id = if rec_case < 3 && rec_case == i {
                        id_word
                    } else {
                        id_word.wrapping_add(10 + i)
                    };
                    put32(c, rec, id);
                    let rc = if rec_case < 3 {
                        (seed + i) % 4
                    } else if rec_case < 6 {
                        if rec_case == 3 + i {
                            0
                        } else {
                            1 + (seed + i) % 5
                        }
                    } else if rec_case == 6 {
                        1 + i
                    } else if i == seed % 3 {
                        0
                    } else {
                        1 + i
                    };
                    put32(c, rec + 8, rc);
                }

                let mgr_count = match (seed / 9) % 3 {
                    0 => 0u32,
                    1 => 1,
                    _ => 2,
                };
                put32(c, s0 + 0x1f4, mgr_count);
                put32(c, s0 + 0x1f8, base(0));
                put32(c, s0 + 0x20c, base(1));
                put32(c, s0 + 0x210, base(2));
                put32(c, s0 + 0x214, base(3));
                put32(c, s0 + 0x238, base(4));
                put32(c, s0 + 0x23c, base(5));
                put32(c, s0 + 0x240, base(6));
                put32(c, s0 + 0x244, base(7));
                put32(c, s0 + 0x248, base(8));
                put32(c, s0 + 0x24c, base(9));
                put32(c, s0 + 0x250, base(10));
                put32(c, s0 + 0x254, base(11));
                put32(c, s0 + 0x258, base(12));
                put32(c, s0 + 0x25c, base(13));
                put32(c, s2, s0);
                put32(c, s2 + 4, base(17));
                put32(c, s2 + 8, base(18));
                put32(c, GAME_GP + 0x608, s2);
                let key = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                put64(c, KEY_CALLBACK, key);
                put64(
                    c,
                    CFG + CFG_RET_2906B8,
                    0x0000_0001_0000_0000u64 | (seed as u64),
                );
                c.g[A0][0] = sx(this);
                c.g[A1][0] = sx(desc);
                c.g[A2][0] = s7;
            },
        );
    }
}
