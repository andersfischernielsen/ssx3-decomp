//! `soundsys_27` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-27`):
//! `IniParser_ReadToken`, `SSXAudioSystem_OnCountdownEnter`, `Audio_OnDelayedSound` and
//! `SSXAudioSystem_RestartHandleSound`.
//!
//! The parser/audio-system/bank-monitor state stays in guest RAM at its address and layout
//! because other areas are still register-level; fields are accessed through named offsets.
//! Calls to every other function stay `gcall`s by address, so the call logs match the old
//! bodies' (same-unit calls included).
//!
//! The four installed functions use no guest-stack scratch. Floats: none of the installed
//! functions performs FPU arithmetic; `SSXAudioSystem_RestartHandleSound` preserves the old
//! `clear f12` (`mtc1 $0,$f12`) on the non-playing `BankMonitor_StopHandle` path and leaves
//! f12/f13 untouched elsewhere. Not reproduced on purpose: cycle charges, stack frames and
//! saved registers, the stale argument/FPU
//! register lanes left for callees that do not read them, and `v0` leftovers of void functions.
//! Kernel services: none (the sound-lock calls are guest calls by address).

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use crate::guest::Addr;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{
    BANK_MONITOR, SsxAudio, audio_vbase, read_audio, read_audio_base, with_audio,
};
use ssx3_game_base::vbase::vbase;

use crate::soundsys_10::{bm, bm_mut, set_position};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const INI_SKIP_WHITESPACE: u32 = 0x002a_78f8;
const INI_GET_CHAR: u32 = 0x002a_78e0;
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

/// `SSXAudioSystem` / global bank system (`gp+0x574`): the bank manager's virtual-base word
/// (`cBankSys::_vb$12cBankManager`, `+0`), push-bank array (`+4`), push-sample array (`+8`), the
/// stream system's virtual-base word (`cMusicSys::_vb$10cStreamSys`, `+0x118`, whose own first
/// word names the bank manager), and the restart handle (`+0x5fcc`). The virtual-base words are
/// read with `audio_vbase`/`vbase`.
const GP_BANK_SYS: u32 = 0x574;
#[cfg(test)]
const SYS_MONITOR: u32 = SsxAudio::BANK_SYS_VBASE;
#[cfg(test)]
const SYS_PUSH_BANK: u32 = 0x4;
#[cfg(test)]
const SYS_PUSH_SAMPLE: u32 = 0x8;
#[cfg(test)]
const SYS_SND_ROOT: u32 = SsxAudio::MUSIC_SYS_VBASE;
#[cfg(test)]
const SYS_HANDLE_SOUND: u32 = 0x5fcc;

/// `BankMonitor` / `cSndPlayOpts` queue layout (`queue = monitor + 0x1d8`).
const MON_QUEUE: u32 = 0x1d8;
const MON_TEMPLATE: u32 = 0x1dc;
#[cfg(test)]
const MON_COUNT: u32 = 0x1f4;
#[cfg(test)]
const MON_GAINS: u32 = 0x214;
#[cfg(test)]
const Q_RECORDS: u32 = 0x20;
#[cfg(test)]
const Q_TABLE_34: u32 = 0x34;
#[cfg(test)]
const Q_TABLE_38: u32 = 0x38;
#[cfg(test)]
const Q_TABLE_3C: u32 = 0x3c;
#[cfg(test)]
const Q_TABLE_60: u32 = 0x60;
#[cfg(test)]
const Q_TABLE_64: u32 = 0x64;
#[cfg(test)]
const Q_TABLE_68: u32 = 0x68;
#[cfg(test)]
const Q_TABLE_6C: u32 = 0x6c;
#[cfg(test)]
const Q_TABLE_70: u32 = 0x70;
#[cfg(test)]
const Q_TABLE_74: u32 = 0x74;
#[cfg(test)]
const Q_TABLE_78: u32 = 0x78;
#[cfg(test)]
const Q_TABLE_7C: u32 = 0x7c;
#[cfg(test)]
const Q_TABLE_80: u32 = 0x80;
#[cfg(test)]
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

/// A word of the monitor timer record `req` (a `monitor_instance[i]` inside the audio system,
/// read through a peek).
fn req_word(c: &mut Cpu, req: u32, offset: u32) -> u32 {
    let at = req.wrapping_add(offset);
    c.peek_at(&[at], |c| rd32(c, at))
}

/// A word of the audio system around the play-option queue at `queue` (`monitor + 0x1d8`).
fn qd<T>(c: &mut Cpu, queue: u32, f: impl FnOnce(&SsxAudio) -> T) -> T {
    read_audio_base(c, queue, BANK_MONITOR, f)
}

/// `table[count] = value` with a fresh count/pointer read (and the 16-byte `delay` table's
/// extra word offset), as each old store does; `field` reads the table's pointer.
fn queue_store(
    c: &mut Cpu,
    monitor: u32,
    field: fn(&SsxAudio) -> u32,
    shift: u32,
    extra: u32,
    value: u32,
) {
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let ptr = bm(c, monitor, field);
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
    let bumped = bm(c, monitor, |a| a.opts_inst as u32).wrapping_add(1);
    bm_mut(c, monitor, |a| a.opts_inst = bumped as i32);
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let records = bm(c, monitor, |a| a.opts_current);
    let dest = records.wrapping_add(count.wrapping_mul(0x18));
    // Load the whole template before storing any of it (old ldl/ldr then sdl/sdr pairs).
    let q0 = Addr(monitor.wrapping_add(MON_TEMPLATE)).read_u64_unaligned(c);
    let q1 = Addr(monitor.wrapping_add(MON_TEMPLATE + 8)).read_u64_unaligned(c);
    let q2 = Addr(monitor.wrapping_add(MON_TEMPLATE + 0x10)).read_u64_unaligned(c);
    Addr(dest).write_u64_unaligned(c, q0);
    Addr(dest.wrapping_add(8)).write_u64_unaligned(c, q1);
    Addr(dest.wrapping_add(0x10)).write_u64_unaligned(c, q2);
    // Inline handle array entry = 0.
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    set_position(c, monitor, count, 0);
    // Table 0x34 entry = 0.
    queue_store(c, monitor, |a| a.opts_pos_static, 2, 0, 0);
    // Table 0x38 entry = sign-extended first byte of the new record.
    let count_a = bm(c, monitor, |a| a.opts_inst as u32);
    let count_b = bm(c, monitor, |a| a.opts_inst as u32);
    let records_38 = bm(c, monitor, |a| a.opts_current);
    let idx4 = count_a.wrapping_shl(2);
    let rec_off = count_b.wrapping_mul(0x18);
    let t38 = bm(c, monitor, |a| a.opts_base_vol);
    let first = c.lb(records_38.wrapping_add(rec_off)) as u32;
    wr32(c, t38.wrapping_add(idx4), first);
    // Table 0x3c entry = 0.
    queue_store(c, monitor, |a| a.opts_vol_control, 2, 0, 0);
    // memset(monitor + 0x218 + 8 * count, 0, 8): the callback slot of the new entry.
    let count = bm(c, monitor, |a| a.opts_inst as u32);
    let slot = queue.wrapping_add(count.wrapping_shl(3)).wrapping_add(0x40);
    c.lend_at(&[slot], |c| gcall(c, MEMSET, [slot, 0, 8]))?;
    queue_store(c, monitor, |a| a.opts_ptr, 2, 0, 0);
    queue_store(c, monitor, |a| a.opts_viewport, 2, 0, 0);
    queue_store(c, monitor, |a| a.opts_vanish, 2, 0, 0);
    queue_store(c, monitor, |a| a.opts_radius, 2, 0, 0);
    queue_store(c, monitor, |a| a.opts_delay, 4, 4, 0);
    queue_store(c, monitor, |a| a.opts_delay, 4, 0, 0x64);
    queue_store(c, monitor, |a| a.opts_delay, 4, 8, 0x5a);
    queue_store(c, monitor, |a| a.opts_delay, 4, 0xc, 0x32);
    queue_store(c, monitor, |a| a.opts_external_vol, 2, 0, 0);
    queue_store(c, monitor, |a| a.opts_two_player_pan, 2, 0, 0);
    queue_store(c, monitor, |a| a.opts_two_player_side, 2, 0, 0);
    queue_store(c, monitor, |a| a.opts_map_to_max_vol, 2, 0, 0x7f);
    queue_store(c, monitor, |a| a.opts_close_on_end, 2, 0, 1);
    Ok(())
}

/// The clamped-volume tail (`b_290630`): reload the volume word at `table38[queue_count]`;
/// below 127 return its unsigned low byte, otherwise 127.
fn clamp_tail(c: &mut Cpu, queue: u32, table38: u32) -> u32 {
    let qc = qd(c, queue, |a| a.opts_inst as u32);
    let at = table38.wrapping_add(qc.wrapping_shl(2));
    let value = c.lw(at);
    if (value as i64) < 127 {
        let qc2 = qd(c, queue, |a| a.opts_inst as u32);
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
    let count_a = bm(c, monitor, |a| a.opts_inst as u32);
    let qc = qd(c, queue, |a| a.opts_inst as u32);
    let table38 = qd(c, queue, |a| a.opts_base_vol);
    let rec_off = count_a.wrapping_mul(0x18);
    let records = qd(c, queue, |a| a.opts_current);
    let at = table38.wrapping_add(qc.wrapping_shl(2));
    let value = c.lw(at);
    let record = rec_off.wrapping_add(records);
    let byte = if (value as i64) < 127 {
        let qc2 = qd(c, queue, |a| a.opts_inst as u32);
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
    let monitor = audio_vbase(c, bank_sys, SsxAudio::BANK_SYS_VBASE);
    let req_bank = req_word(c, req, REQ_BANK);
    let req_sample = req_word(c, req, REQ_SAMPLE);
    push_common_entry(c, monitor)?;
    // pushBank[count] and pushSample[count] through the captured bank system.
    let monitor_b = audio_vbase(c, bank_sys, SsxAudio::BANK_SYS_VBASE);
    let push_bank = read_audio(c, bank_sys, |a| a.bank_sys_bank);
    let count = bm(c, monitor_b, |a| a.opts_inst as u32);
    wr32(c, push_bank.wrapping_add(count.wrapping_shl(2)), req_bank);
    let monitor_s = audio_vbase(c, bank_sys, SsxAudio::BANK_SYS_VBASE);
    let push_sample = read_audio(c, bank_sys, |a| a.bank_sys_patch);
    let count = bm(c, monitor_s, |a| a.opts_inst as u32);
    wr32(
        c,
        push_sample.wrapping_add(count.wrapping_shl(2)),
        req_sample,
    );
    // gains[count] = req->+0x18 through the fresh global pointer.
    let gp = gp32(c);
    let bank_sys_gain = rd32(c, gp.wrapping_add(GP_BANK_SYS));
    let gain_value = req_word(c, req, REQ_GAIN);
    let monitor_g = audio_vbase(c, bank_sys_gain, SsxAudio::BANK_SYS_VBASE);
    let count = bm(c, monitor_g, |a| a.opts_inst as u32);
    let gains = bm(c, monitor_g, |a| a.opts_vol_control);
    wr32(c, gains.wrapping_add(count.wrapping_shl(2)), gain_value);
    // table38[count] = req->+0x24 (raw volume word), then clamp it into the record byte.
    let gp = gp32(c);
    let bank_sys_vol = rd32(c, gp.wrapping_add(GP_BANK_SYS));
    let req_vol = req_word(c, req, REQ_VOLUME);
    let monitor_v = audio_vbase(c, bank_sys_vol, SsxAudio::BANK_SYS_VBASE);
    let count = bm(c, monitor_v, |a| a.opts_inst as u32);
    let queue_v = monitor_v.wrapping_add(MON_QUEUE);
    let t38 = bm(c, monitor_v, |a| a.opts_base_vol);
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
    let handle_word = read_audio(c, this, |a| a.thunder_handle) as i64 as u64;
    let _ = call_words(c, SND_HANDLE_IS_DONE, &[handle_word])?;
    let done = c.g[V0][0] != 0;
    let _ = call_words(c, SND_UNLOCK, &[])?;
    if !done {
        // 0x291474: stop the old handle on the root monitor queue, clearing f12.
        let holder = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
        let handle2 = read_audio(c, this, |a| a.thunder_handle) as i64 as u64;
        let root_mon = vbase(c, holder);
        let queue = root_mon.wrapping_add(MON_QUEUE);
        c.f[12] = 0;
        let _ = call_words(c, BANK_MONITOR_STOP_HANDLE, &[sx(queue), handle2, 1])?;
    }
    let monitor = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
    push_common_entry(c, monitor)?;
    // pushBank[count] = 8; pushSample[count] = 0x10.
    let monitor_b = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
    let push_bank = read_audio(c, this, |a| a.bank_sys_bank);
    let count = bm(c, monitor_b, |a| a.opts_inst as u32);
    wr32(c, push_bank.wrapping_add(count.wrapping_shl(2)), 8);
    let monitor_s = audio_vbase(c, this, SsxAudio::BANK_SYS_VBASE);
    let push_sample = read_audio(c, this, |a| a.bank_sys_patch);
    let count = bm(c, monitor_s, |a| a.opts_inst as u32);
    wr32(c, push_sample.wrapping_add(count.wrapping_shl(2)), 0x10);
    // The root holder is read before the gain call (the old delay-slot load).
    let holder = audio_vbase(c, this, SsxAudio::MUSIC_SYS_VBASE);
    let gain = call_words(c, SSX_AUDIO_SYSTEM_GET_CHANNEL_GAIN_PTR, &[this64, 5, 0])?;
    let root_mon = vbase(c, holder);
    let count = bm(c, root_mon, |a| a.opts_inst as u32);
    let gains = bm(c, root_mon, |a| a.opts_vol_control);
    wr32(c, gains.wrapping_add(count.wrapping_shl(2)), gain as u32);
    let played = call_words(c, AUDIO_PLAY_PUSHED_SOUND, &[this64])?;
    with_audio(c, this, |a| a.thunder_handle = played as u32 as i32);
    Ok(played)
}

// --- Register adapters. ------------------------------------------------------------------------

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

fn a_ini_parser_read_token(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ini_parser_read_token(c, arg(c, 0));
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::vbase::VbPtr;

    /// Adopt the virtual-base words at `words` (their blocks made stale) on about half the
    /// seeds, after every raw write of the fixture.
    fn adopt_vbases(c: &mut Cpu, seed: u32, words: &[u32]) {
        if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
            for &at in words {
                crate::difftest::adopt_stale::<VbPtr>(c, at);
            }
        }
    }

    const GATE: u32 = DATA + 0x2480;
    const MAGIC: u32 = 0x5e20_0039;
    const RES: u32 = DATA + 0x3f000;

    // General fake configuration / journals (DATA + 0x10000 .. 0x14000).
    const CFG: u32 = DATA + 0x10000;
    const CFG_DONE64: u32 = CFG;
    const CFG_GAIN: u32 = CFG + 0x08;
    const CFG_PLAY64: u32 = CFG + 0x10;
    const CFG_GAIN_MUTATE: u32 = CFG + 0x18;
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
                crate::difftest::store32(c, this.wrapping_add(SYS_SND_ROOT), mutate);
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
        adopt_vbases(c, seed, &[D_BANK_SYS + SYS_MONITOR]);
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
        adopt_vbases(
            c,
            seed,
            &[
                R_THIS + SYS_MONITOR,
                R_THIS + SYS_SND_ROOT,
                R_ROOT_HOLDER,
                R_ALT_HOLDER,
            ],
        );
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
