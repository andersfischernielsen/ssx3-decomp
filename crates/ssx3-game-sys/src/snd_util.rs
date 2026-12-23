//! The SND library's small queries, prime delays, timers, MIDI play/pause and the IOP RPC
//! (`docs/plans/single-loop.md`, cluster n5, lists 8 and 9 of `snd`), native.
//!
//! Every function is a typed Rust function over guest memory; the `a_*` functions are the thin
//! register adapters of [`TYPED`]. The driver state stays in guest RAM where the register-level
//! sound code reads it: the state block at `0x50a8e8` ([`STATE`]), the channel table (`0x8c`
//! bytes a channel), the MIDI slot table at `0x50a120` and the RPC send buffer at `0x50ad00`.
//!
//! Calls into code that is still register-level stay `gcall`s by address (handle walks, the
//! lock, the config block, MIDI helpers, the SIF RPC), also the calls these functions make to
//! each other (`SND_IsInitialised`, `SND_ISqrt`, `SND_NextPrimeDelay`), so the call logs match
//! the old bodies'. Buffers a register-level callee fills (the handle walk's cursor, the options
//! block) live in a small frame below `sp` for the duration of the call.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames and
//! the register garbage the old bodies left (`v1`, `a1`.. and the saved registers). The wait of
//! `SND_IopCallRpc` for the SIF client (the old body spun 10000 counts between polls) lets one
//! scanline pass per poll instead and halts after about a second.

use crate::abi::{arg, farg, ret, set_ret};
use crate::call::{gcall, Unwound};
use crate::ps2f::FpuF32;
use crate::waits::{pass_scanline, At};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. ------------------------------------------------

const IS_INITIALISED: u32 = 0x003c_5df0;
const SHUTDOWN: u32 = 0x003b_5320;
const GET_CONFIG: u32 = 0x003b_4dd8;
const SET_CONFIG: u32 = 0x003b_4fc0;
const LOCK: u32 = 0x003b_58a0;
const UNLOCK: u32 = 0x003b_58d8;
const HANDLE_TO_CHANNEL: u32 = 0x003b_a6e8;
const NEXT_HANDLE_CHANNEL: u32 = 0x003b_aa00;
const CHANNEL_STOP_VOICES: u32 = 0x003c_2440;
const CHANNEL_CALC_SEND: u32 = 0x003b_a740;
const CHANNEL_APPLY_SEND: u32 = 0x003c_27e0;
const CHANNEL_GET_POSITION: u32 = 0x003c_4318;
const BANK_VALIDATE: u32 = 0x003b_64d8;
const IS_HANDLE_DONE: u32 = 0x003b_8ab8;
const BANK_GET_PATCH: u32 = 0x003c_6540;
const PARSE_STREAM_HEADER: u32 = 0x003b_b820;
const MEM_FREE: u32 = 0x003b_5e98;
const MEM_COPY: u32 = 0x003c_51e8;
const ISQRT: u32 = 0x003c_fb68;
const NEXT_PRIME_DELAY: u32 = 0x003c_fb98;
const MIDI_STOP_ALL: u32 = 0x003b_98c0;
const REMOVE_TICK_CALLBACK: u32 = 0x003b_5948;
const MIDI_GET_SLOT: u32 = 0x003b_8d98;
const MIDI_GET_STATUS: u32 = 0x003b_9fc8;
const STOP: u32 = 0x003b_89e0;
const SIF_CHECK_STAT_RPC: u32 = 0x0042_6f08;
const SIF_CALL_RPC: u32 = 0x0042_6d18;

// --- Guest data. -------------------------------------------------------------------------------

/// The driver state block (`SNDGLOBALSTATE`, `0x510000 - 0x5718`).
const STATE: u32 = 0x0050_a8e8;
/// The sound heap pointer cell (`pheap`).
const HEAP_CELL: u32 = 0x0044_e1c0;
/// The heap size the init info reports (`0x510000 + 0x57b0`).
const HEAP_SIZE_CELL: u32 = 0x0051_57b0;
/// The pointer to the heap record (`0x510000 - 0x54e4`): total at `+8`, used at `+0x10`.
const HEAP_RECORD_PTR: u32 = 0x0050_ab1c;
/// The MIDI slot table (`0x510000 - 0x5ee0`): sixteen `0x70`-byte slots, then the live entry
/// table (`+0x700`, 8 bytes each) and the generation counter (`+0x7c0`).
const MIDI: u32 = 0x0050_a120;
const MIDI_SLOT_SIZE: u32 = 0x70;
const MIDI_ENTRIES: u32 = MIDI + 0x700;
const MIDI_GENERATION: u32 = MIDI + 0x7c0;
/// The MIDI state word `SNDMIDI_Shutdown` clears (`0x510000 - 0x5530`).
const MIDI_STATE_WORD: u32 = 0x0050_aad0;
/// The MIDI tick callback `SNDMIDI_Shutdown` removes (`0x3c0000 - 0x6948`).
const MIDI_TICK_CALLBACK: u32 = 0x003b_96b8;
/// The SIF client of the SND RPC (`0x510000 - 0x4680`) and its send buffer (`0x510000 - 0x5300`).
const RPC_CLIENT: u32 = 0x0050_b980;
const RPC_BUFFER: u32 = 0x0050_ad00;

// State block fields.
const ST_INSTALLED: u32 = 0x174;
/// `s8`: the service callback count (list at `ST_SERVICE_TABLE`).
const ST_SERVICE_CBS: u32 = 0x178;
/// `s8`: the event callback count (list at `ST_EVENT_TABLE`).
const ST_EVENT_CBS: u32 = 0x179;
const ST_CHANNEL_COUNT: u32 = 0x17e;
const ST_SERVICE_TABLE: u32 = 0x19c;
const ST_EVENT_TABLE: u32 = 0x1c8;
const ST_CHANNELS: u32 = 0x1f0;
/// The bank table: 16 bytes a bank, the first word its key.
const ST_BANKS: u32 = 0x1f4;

// Channel fields (`CHANPUB`, 0x8c bytes).
const CH_SIZE: u32 = 0x8c;
/// `s16`: the bank of the channel's sound.
const CH_BANK: u32 = 0x12;
/// `s32`: the end position.
const CH_END: u32 = 0x14;
/// `s32`: positive while the channel plays without a position of its own.
const CH_PLAYING: u32 = 0x18;
/// `u16`: pitch.
const CH_PITCH: u32 = 0x20;
const CH_ENV_STEP: u32 = 0x3c;
const CH_ENV_LEVEL: u32 = 0x40;
const CH_ENV_TICKS: u32 = 0x44;
/// `s8`: the envelope segment now playing.
const CH_ENV_SEGMENT: u32 = 0x5d;
/// `s8`: the segment a key off moves to (negative: stop the voices).
const CH_RELEASE_SEGMENT: u32 = 0x5e;
/// The aux send levels, one byte a send, from here.
const CH_SENDS: u32 = 0x61;
/// `u16`: the second rate divisor of the remaining time.
const CH_RATE: u32 = 0x6a;
const CH_ENV_TABLE: u32 = 0x6c;
/// `u16`: the pitch scale.
const CH_PITCH_SCALE: u32 = 0x8a;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd8(c: &mut Cpu, a: u32) -> u32 {
    c.lbu(a) as u32
}

/// A signed byte (`lb`).
fn rds8(c: &mut Cpu, a: u32) -> i32 {
    c.lb(a) as i8 as i32
}

fn rd16(c: &mut Cpu, a: u32) -> u32 {
    c.lhu(a) as u32
}

/// A signed halfword (`lh`).
fn rds16(c: &mut Cpu, a: u32) -> i32 {
    c.lh(a) as i16 as i32
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr8(c: &mut Cpu, a: u32, v: u32) {
    c.sb(a, v as u64);
}

fn wr16(c: &mut Cpu, a: u32, v: u32) {
    c.sh(a, v as u64);
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// The channel record of `index` (`channels + index * 0x8c`).
fn chan_addr(c: &mut Cpu, index: u32) -> u32 {
    rd32(c, STATE + ST_CHANNELS).wrapping_add(index.wrapping_mul(CH_SIZE))
}

/// `div` on 32-bit values as the hardware answers (a zero divisor gives `n < 0 ? 1 : -1`).
fn div_i32(n: i32, d: i32) -> i32 {
    if d == 0 {
        if n < 0 {
            1
        } else {
            -1
        }
    } else if n == i32::MIN && d == -1 {
        i32::MIN
    } else {
        n / d
    }
}

/// `v << 12` on a 32-bit value.
fn shl12(v: i32) -> i32 {
    ((v as u32) << 12) as i32
}

/// Run `f` with a scratch frame of `size` bytes below `sp` (the buffer a register-level callee
/// fills); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// How many scanlines a wait lets pass before it halts (about a second).
const WAIT_LINES: u32 = 263 * 60;

/// The options block (`SndOptions`) is read into a frame of this size below `sp`.
const OPTIONS_FRAME: u32 = 0x100;

// --- Queries and the options block. -----------------------------------------------------------

/// `int SND_IsInitialised(void)` (0x3c5df0): the driver's installed flag (a signed byte) is
/// exactly 1.
pub fn is_initialised(c: &mut Cpu) -> bool {
    rds8(c, STATE + ST_INSTALLED) == 1
}

/// `void SND_ShutdownAndClear(void)` (0x3c5e08): stop the driver (`SND_Shutdown`), then zero the
/// heap pointer cell.
pub fn shutdown_and_clear(c: &mut Cpu) -> R<()> {
    gcall(c, SHUTDOWN, NO_ARGS)?;
    wr32(c, HEAP_CELL, 0);
    Ok(())
}

/// `int SND_GetInitInfo(int device, void** outHeap, u32* outSize)` (0x3c5e58): both outputs are
/// zeroed first. Device 0 while the driver is installed returns the heap pointer and size
/// (0); device 0 while not installed returns -4; any other device returns -5.
pub fn get_init_info(c: &mut Cpu, device: u32, out_heap: u32, out_size: u32) -> R<i32> {
    wr32(c, out_heap, 0);
    wr32(c, out_size, 0);
    if device != 0 {
        return Ok(-5);
    }
    if gcall(c, IS_INITIALISED, NO_ARGS)? == 0 {
        return Ok(-4);
    }
    let heap = rd32(c, HEAP_CELL);
    wr32(c, out_heap, heap);
    let size = rd32(c, HEAP_SIZE_CELL);
    wr32(c, out_size, size);
    Ok(0)
}

/// `int SND_SetConfig64(u32 first, u32 second)` (0x3c5ed0): read the options block, store
/// `first` at its `+0x64` and `second` at `+0x68`, write it back. Returns 0.
pub fn set_config64(c: &mut Cpu, first: u32, second: u32) -> R<()> {
    framed(c, OPTIONS_FRAME, |c, block| {
        gcall(c, GET_CONFIG, [block])?;
        wr32(c, block.wrapping_add(0x64), first);
        wr32(c, block.wrapping_add(0x68), second);
        gcall(c, SET_CONFIG, [block])?;
        Ok(())
    })
}

/// `int SND_SetConfigPercent4B(int index, float percent)` (0x3c5f18): index 0 stores `percent`
/// (times 100, truncated) in the options byte at `+0x4b` and writes the block back, returning 0;
/// any other index returns -5. PS2 float rules (`mul.s`, `cvt.w.s`).
pub fn set_config_percent4b(c: &mut Cpu, index: u32, percent: FpuF32) -> R<i32> {
    if index != 0 {
        return Ok(-5);
    }
    framed(c, OPTIONS_FRAME, |c, block| {
        gcall(c, GET_CONFIG, [block])?;
        let scaled = percent * FpuF32(0x42c8_0000);
        wr8(c, block.wrapping_add(0x4b), scaled.to_i32() as u32);
        gcall(c, SET_CONFIG, [block])?;
        Ok(0)
    })
}

/// `int SND_GetConfigPercent4B(int index, float* outPercent)` (0x3c5f70): zeroes `*outPercent`;
/// index 0 reads the options byte at `+0x4b` and stores it as a fraction (`byte * 0.01f`),
/// returning 0; any other index returns -5.
pub fn get_config_percent4b(c: &mut Cpu, index: u32, out: u32) -> R<i32> {
    wr32(c, out, 0);
    if index != 0 {
        return Ok(-5);
    }
    framed(c, OPTIONS_FRAME, |c, block| {
        gcall(c, GET_CONFIG, [block])?;
        let byte = rd8(c, block.wrapping_add(0x4b));
        let fraction = FpuF32::from_i32(byte as i32) * FpuF32(0x3c23_d70a);
        wr32(c, out, fraction.0);
        Ok(0)
    })
}

/// `int SND_SetConfigCC(u32 first, u32 second)` (0x3c5fd0): as [`set_config64`], for the words
/// at `+0xcc` and `+0xd0`. Returns 0.
pub fn set_config_cc(c: &mut Cpu, first: u32, second: u32) -> R<()> {
    framed(c, OPTIONS_FRAME, |c, block| {
        gcall(c, GET_CONFIG, [block])?;
        wr32(c, block.wrapping_add(0xcc), first);
        wr32(c, block.wrapping_add(0xd0), second);
        gcall(c, SET_CONFIG, [block])?;
        Ok(())
    })
}

/// `SND_MemGetFreePercent()` (0x3c6240): `(total - used) * 100 / total` (32-bit, hardware
/// division) for the sound heap record, with `total` at `+8` and `used` at `+0x10`.
pub fn mem_get_free_percent(c: &mut Cpu) -> i32 {
    let record = rd32(c, HEAP_RECORD_PTR);
    let total = rd32(c, record.wrapping_add(0x8));
    let used = rd32(c, record.wrapping_add(0x10));
    let free = (total.wrapping_sub(used) as i32).wrapping_mul(100);
    div_i32(free, total as i32)
}

// --- Callback tables. --------------------------------------------------------------------------

/// Remove `cb` from the callback list at `STATE + table` (4-byte entries; the count is the
/// signed byte at `STATE + count`): the entries after it move down one and the count drops by
/// one. Makes no call.
fn remove_callback(c: &mut Cpu, cb: u32, count: u32, table: u32) {
    let count_at = STATE + count;
    let table = STATE + table;
    if rds8(c, count_at) <= 0 {
        return;
    }
    let mut i: i32 = 0;
    loop {
        let at = table.wrapping_add((i as u32) << 2);
        if rd32(c, at) == cb {
            let left = rd8(c, count_at).wrapping_sub(1) & 0xff;
            wr8(c, count_at, left);
            let left_signed = left as u8 as i8 as i32;
            if i >= left_signed {
                return;
            }
            let mut p = at;
            loop {
                let next = rd32(c, p.wrapping_add(4));
                i += 1;
                wr32(c, p, next);
                let now = rds8(c, count_at);
                p = p.wrapping_add(4);
                if i >= now {
                    return;
                }
            }
        }
        i += 1;
        let now = rds8(c, count_at);
        if i >= now {
            return;
        }
    }
}

/// `SND_RemoveServiceCallback(cb)` (0x3c6040; `iSNDserverremoveclient`): removes `cb` from the
/// service-callback list (`STATE + 0x19c`, count byte at `+0x178`).
pub fn remove_service_callback(c: &mut Cpu, cb: u32) {
    remove_callback(c, cb, ST_SERVICE_CBS, ST_SERVICE_TABLE);
}

/// `SND_RemoveEventCallback(cb)` (0x3b5a60): under `SND_Lock`, removes `cb` from the event
/// callback list (`STATE + 0x1c8`, count byte at `+0x179`); then `SND_Unlock`.
pub fn remove_event_callback(c: &mut Cpu, cb: u32) -> R<()> {
    gcall(c, LOCK, NO_ARGS)?;
    remove_callback(c, cb, ST_EVENT_CBS, ST_EVENT_TABLE);
    gcall(c, UNLOCK, NO_ARGS)?;
    Ok(())
}

/// `SND_TimerNullCallback` (0x3b5470): does nothing.
fn a_timer_null_callback(c: &mut Cpu) {
    ret(c);
}

// --- Handle walks. -----------------------------------------------------------------------------

/// `int SND_ChannelKeyOff(int handle)` (0x3c7138): for each channel of the handle (the cursor
/// of `SND_NextHandleChannel`) whose release segment is negative the voices are stopped
/// (`SND_ChannelStopVoices`); one whose release segment lies beyond the segment now playing
/// moves to it: the segment, the tick count and the level step `(next level - level) / ticks`
/// are set from the envelope table. Returns the handle's first channel (or the error from
/// `SND_HandleToChannel`).
pub fn channel_key_off(c: &mut Cpu, handle: u32) -> R<u32> {
    let first = gcall(c, HANDLE_TO_CHANNEL, [handle])?;
    if (first as i32) < 0 {
        return Ok(first);
    }
    framed(c, 0x10, |c, cursor| {
        wr32(c, cursor, u32::MAX);
        while gcall(c, NEXT_HANDLE_CHANNEL, [first, cursor])? != 0 {
            let index = rd32(c, cursor);
            let ch = chan_addr(c, index);
            let release = rds8(c, ch + CH_RELEASE_SEGMENT);
            if release < 0 {
                gcall(c, CHANNEL_STOP_VOICES, [index])?;
                continue;
            }
            if rds8(c, ch + CH_ENV_SEGMENT) >= release {
                continue;
            }
            let segment = rd8(c, ch + CH_RELEASE_SEGMENT);
            let table = rd32(c, ch + CH_ENV_TABLE);
            wr8(c, ch + CH_ENV_SEGMENT, segment);
            let entry = table.wrapping_add((release as u32) << 3);
            let level = rd32(c, ch + CH_ENV_LEVEL);
            let ticks = rd32(c, entry);
            wr32(c, ch + CH_ENV_TICKS, ticks);
            let target = (rd32(c, entry.wrapping_add(4)) << 16).wrapping_sub(level);
            let step = div_i32(target as i32, ticks as i32);
            wr32(c, ch + CH_ENV_STEP, step as u32);
        }
        Ok(first)
    })
}

/// `int SND_SetAuxSend(int handle, int send, int level)` (0x3b88c8): sets aux send `send` of
/// every channel of the handle to the byte `level`, recomputes (`SND_ChannelCalcSend`) and
/// applies it (`SND_ChannelApplySend`). Returns the handle's first channel (or the error from
/// `SND_HandleToChannel`).
pub fn set_aux_send(c: &mut Cpu, handle: u32, send: u32, level: u32) -> R<u32> {
    let first = gcall(c, HANDLE_TO_CHANNEL, [handle])?;
    if (first as i32) < 0 {
        return Ok(first);
    }
    framed(c, 0x10, |c, cursor| {
        wr32(c, cursor, u32::MAX);
        while gcall(c, NEXT_HANDLE_CHANNEL, [first, cursor])? != 0 {
            let index = rd32(c, cursor);
            let ch = chan_addr(c, index);
            wr8(c, ch.wrapping_add(send).wrapping_add(CH_SENDS), level);
            let now = rd32(c, cursor);
            gcall(c, CHANNEL_CALC_SEND, [send, now])?;
            let now = rd32(c, cursor);
            gcall(c, CHANNEL_APPLY_SEND, [now, send])?;
        }
        Ok(first)
    })
}

/// `int SND_GetTimeRemaining(int handle)` (0x3b8ad8): the largest remaining time over the
/// handle's channels, starting from -7 (also the result for an invalid handle). A channel
/// that is playing (`+0x18 > 0`) or whose position is negative (`SND_ChannelGetPosition`) is
/// skipped; the rest is `((end - position) * 100 / pitch << 12) / scale << 12) / rate`
/// (hardware divisions), or `0x7fffffff` for a pitch scale below 0x11.
pub fn get_time_remaining(c: &mut Cpu, handle: u32) -> R<i32> {
    let first = gcall(c, HANDLE_TO_CHANNEL, [handle])?;
    if (first as i32) < 0 {
        return Ok(-7);
    }
    framed(c, 0x10, |c, cursor| {
        let mut best: i32 = -7;
        wr32(c, cursor, u32::MAX);
        while gcall(c, NEXT_HANDLE_CHANNEL, [first, cursor])? != 0 {
            let index = rd32(c, cursor);
            let ch = chan_addr(c, index);
            let position = if (rd32(c, ch + CH_PLAYING) as i32) > 0 {
                -7
            } else {
                gcall(c, CHANNEL_GET_POSITION, [index])? as i32
            };
            if position < 0 {
                continue;
            }
            let end = rd32(c, ch + CH_END) as i32;
            let pitch = rd16(c, ch + CH_PITCH) as i32;
            let scale = rd16(c, ch + CH_PITCH_SCALE) as i32;
            let remaining = end.wrapping_sub(position).wrapping_mul(100);
            let by_pitch = div_i32(remaining, pitch);
            let time = if scale < 0x11 {
                0x7fff_ffff
            } else {
                let by_scale = div_i32(shl12(by_pitch), scale);
                let rate = rd16(c, ch + CH_RATE) as i32;
                div_i32(shl12(by_scale), rate)
            };
            if best < time {
                best = time;
            }
        }
        Ok(best)
    })
}

/// `int SND_BankIsInUse(int bank)` (0x3b65d0, `SNDbankinuse`): -8 when `SND_BankValidate` fails;
/// otherwise, under the lock, 1 when a channel of that bank is not done
/// (`SND_IsHandleDone` of its handle is 0), else 0.
pub fn bank_is_in_use(c: &mut Cpu, bank: u32) -> R<i32> {
    if gcall(c, BANK_VALIDATE, [bank])? != 0 {
        return Ok(-8);
    }
    gcall(c, LOCK, NO_ARGS)?;
    let mut in_use = 0;
    let mut i: i32 = 0;
    while i < rds16(c, STATE + ST_CHANNEL_COUNT) {
        let ch = chan_addr(c, i as u32);
        if rds16(c, ch + CH_BANK) != bank as i32 {
            i += 1;
            continue;
        }
        let handle = rd32(c, ch);
        let done = gcall(c, IS_HANDLE_DONE, [handle])?;
        i += 1;
        if done == 0 {
            in_use = 1;
            break;
        }
    }
    gcall(c, UNLOCK, NO_ARGS)?;
    Ok(in_use)
}

/// `int SND_GetSoundInfo(int bank, int a1, info, track, t0)` (0x3b6670): -8 when the bank is
/// invalid or has no patch; else, under the lock, parses the stream header into `info`/`track`
/// (`SND_ParseStreamHeader`), frees the track buffers (count at `info + 2`; slots at `track +
/// 0x18`, their sizes at `+0x30`) and returns 0.
pub fn get_sound_info(c: &mut Cpu, bank: u32, a1: u32, info: u32, track: u32, t0: u32) -> R<i32> {
    if (gcall(c, BANK_VALIDATE, [bank])? as i32) < 0 {
        return Ok(-8);
    }
    let banks = rd32(c, STATE + ST_BANKS);
    let key = rd32(c, banks.wrapping_add(bank << 4));
    let patch = gcall(c, BANK_GET_PATCH, [key, a1])?;
    if patch == 0 {
        return Ok(-8);
    }
    gcall(c, LOCK, NO_ARGS)?;
    let banks = rd32(c, STATE + ST_BANKS);
    let key = rd32(c, banks.wrapping_add(bank << 4));
    c.g[T0][0] = sx(t0);
    c.g[T1][0] = 0;
    gcall(c, PARSE_STREAM_HEADER, [key, patch, info, track])?;
    if rd8(c, info + 2) != 0 {
        let mut i: i32 = 0;
        let mut slot = track.wrapping_add(0x18);
        loop {
            let buffer = rd32(c, slot);
            if buffer != 0 {
                gcall(c, MEM_FREE, [buffer])?;
                wr32(c, slot, 0);
                wr32(c, slot.wrapping_add(0x18), 0);
            }
            i += 1;
            let count = rd8(c, info + 2) as i32;
            slot = slot.wrapping_add(4);
            if i >= count {
                break;
            }
        }
    }
    gcall(c, UNLOCK, NO_ARGS)?;
    Ok(0)
}

/// The stack [`get_sound_info_value`] lends the header parser: the header (`+0`), the patch
/// parameters (`+0x10`) and the extra info (`+0x80`), whose first word is the sample count.
const SOUND_INFO_STACK: u32 = 0xa0;
const SOUND_INFO_TRACK: u32 = 0x10;
const SOUND_INFO_EXTRA: u32 = 0x80;

/// The format of a bank's sound, with the exact return code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SoundInfo {
    /// 0, or -8 when the bank is invalid or has no such sound. The game then writes nothing; both
    /// fields below are 0 here.
    pub code: i32,
    /// Samples per second.
    pub rate: u16,
    pub sample_count: u32,
}

/// [`get_sound_info`] for typed callers, who want the rate and the length only. The header parser
/// still fills records in guest memory; they live here, on the stack below the caller.
pub fn get_sound_info_value(c: &mut Cpu, bank: u32, sound: u32) -> R<SoundInfo> {
    framed(c, SOUND_INFO_STACK, |c, info| {
        let (track, extra) = (info + SOUND_INFO_TRACK, info + SOUND_INFO_EXTRA);
        let code = get_sound_info(c, bank, sound, info, track, extra)?;
        let (rate, sample_count) = if code < 0 {
            (0, 0)
        } else {
            (c.lhu(info) as u16, rd32(c, extra))
        };
        Ok(SoundInfo {
            code,
            rate,
            sample_count,
        })
    })
}

// --- Prime delays. -----------------------------------------------------------------------------

/// `int SND_CalcPrimeDelay(int rate, int delayMs)` (0x3cfb38, `SNDI_findmult16`): the delay length
/// in samples, a prime multiple of 16 (`SND_NextPrimeDelay(rate, delayMs / 16) * 16`, the division
/// rounding toward zero).
pub fn calc_prime_delay(c: &mut Cpu, rate: i32, delay_ms: i32) -> R<i32> {
    let rounded = if delay_ms > -1 {
        delay_ms
    } else {
        delay_ms.wrapping_add(0xf)
    };
    let units = rounded >> 4;
    let prime = gcall(c, NEXT_PRIME_DELAY, [rate as u32, units as u32])? as i32;
    Ok(((prime as u32) << 4) as i32)
}

/// `int SND_ISqrt(int n)` (0x3cfb68, `SNDI_cheapsqrt`): the integer square root by counting
/// squares, floor(sqrt(n)) for n >= 0 and -1 for n < 0. The squares wrap as 32-bit products, as
/// the old counting loop's did.
pub fn isqrt(n: i32) -> i32 {
    let mut j: i32 = 0;
    let mut square: i32 = 0;
    loop {
        if square == n {
            return j;
        }
        if n < square {
            return j - 1;
        }
        j = j.wrapping_add(1);
        square = j.wrapping_mul(j);
    }
}

/// `int SND_NextPrimeDelay(int duration, int rate)` (0x3cfb98, `SNDI_findprime`): the first prime
/// at or above the number of samples `duration * rate / 1000` (and at least 3). The 32-bit
/// product wraps as the original's `mult` does; the square root is `SND_ISqrt` (a call).
pub fn next_prime_delay(c: &mut Cpu, duration: i32, rate: i32) -> R<i32> {
    let mut n = div_i32(duration.wrapping_mul(rate), 1000);
    if n <= 2 {
        n = 3;
    }
    'outer: loop {
        let limit = (gcall(c, ISQRT, [n as u32])? as i32).wrapping_add(1);
        if limit < 2 {
            continue;
        }
        let mut divisor: i32 = 2;
        loop {
            if n % divisor == 0 {
                n = n.wrapping_add(1);
                continue 'outer;
            }
            let found = divisor == limit;
            divisor += 1;
            if found {
                return Ok(n);
            }
            if limit < divisor {
                continue 'outer;
            }
        }
    }
}

// --- MIDI. -------------------------------------------------------------------------------------

/// `int SNDMIDI_Shutdown(void)` (0x3b9880): under the lock, stops every MIDI track
/// (`SNDMIDI_StopAll`), removes the tick callback and clears the MIDI state word; returns 0.
pub fn midi_shutdown(c: &mut Cpu) -> R<()> {
    gcall(c, LOCK, NO_ARGS)?;
    gcall(c, MIDI_STOP_ALL, NO_ARGS)?;
    gcall(c, REMOVE_TICK_CALLBACK, [MIDI_TICK_CALLBACK])?;
    wr32(c, MIDI_STATE_WORD, 0);
    gcall(c, UNLOCK, NO_ARGS)?;
    Ok(())
}

/// `int SNDMIDI_Play(song, data, a2, a3)` (0x3b9a00): skips a 4-byte (`0x7844494d`) or 8-byte
/// (`0x444d` halfword) header of `data`, bumps the generation counter (by 0x20; reset to 0 when
/// it goes negative), then walks the 16 slots: active ones (`+0x10 >= 0`) are counted; the first
/// free one is filled from the song and its new `+0x10` word (generation | slot) returned. -9
/// when every slot is active.
pub fn midi_play(c: &mut Cpu, song: u32, data: u32, a2: u32, a3: u32) -> i32 {
    let mut data = data;
    if rds16(c, data) == 0x444d {
        data = data.wrapping_add(8);
    } else if rd32(c, data) == 0x7844_494d {
        data = data.wrapping_add(4);
    }
    let generation = rd32(c, MIDI_GENERATION).wrapping_add(0x20);
    wr32(c, MIDI_GENERATION, generation);
    if (generation as i32) < 0 {
        wr32(c, MIDI_GENERATION, 0);
    }
    let mut slot: u32 = 0;
    let mut rec = MIDI;
    loop {
        if (rd32(c, rec.wrapping_add(0x10)) as i32) >= 0 {
            slot += 1;
            if slot >= 16 {
                return -9;
            }
            rec = rec.wrapping_add(MIDI_SLOT_SIZE);
            continue;
        }
        wr32(c, rec.wrapping_add(4), 0);
        wr32(c, rec, 0);
        let volume = (rd16(c, song.wrapping_add(0x10)).wrapping_mul(0x64) as i32) >> 12;
        wr16(c, rec.wrapping_add(0x24), volume as u32);
        let generation = rd32(c, MIDI_GENERATION);
        wr32(c, rec.wrapping_add(8), data);
        wr16(c, rec.wrapping_add(0x2c), a2);
        wr32(c, rec.wrapping_add(0x10), generation | slot);
        wr16(c, rec.wrapping_add(0x2e), a3);
        wr8(c, rec.wrapping_add(0x26), 0xff);
        wr8(c, rec.wrapping_add(0x27), 1);
        wr32(c, rec.wrapping_add(0x18), 0);
        wr32(c, rec.wrapping_add(0xc), 0);
        let priority = rds8(c, song) as u32;
        wr8(c, rec.wrapping_add(0x28), 3);
        wr32(c, rec.wrapping_add(0x14), priority << 16);
        let tempo = rd16(c, song.wrapping_add(8));
        wr16(c, rec.wrapping_add(0x20), tempo);
        let division = rd16(c, song.wrapping_add(0xc));
        wr16(c, rec.wrapping_add(0x22), division);
        for k in 0..16u32 {
            let at = rec.wrapping_add(0x30 + 4 * k);
            let word = rd32(c, at);
            let word = (((word & 0xffff_fc00) | 0x0001_fc00) & 0xff01_ffff) | 0x0080_0000;
            wr32(c, at, word);
            wr8(c, at.wrapping_add(3), 0xff);
        }
        return rd32(c, rec.wrapping_add(0x10)) as i32;
    }
}

/// `int SNDMIDI_Pause(int h)` (0x3b9d00, `SNDseqpause`): under `SND_Lock`, finds the MIDI slot of
/// handle `h` (`SNDMIDI_GetSlot`). An invalid slot is unlocked again and returned. A valid one in
/// state 3 goes to state 5 and every live entry of the slot (24 entries at `MIDI + 0x700`: the
/// handle word, the slot byte at `+4`) with a non-negative handle goes through `SND_Stop`. Then
/// the slot's status (`SNDMIDI_GetStatus`) is read under the lock and returned.
pub fn midi_pause(c: &mut Cpu, handle: u32) -> R<u32> {
    gcall(c, LOCK, NO_ARGS)?;
    let slot = gcall(c, MIDI_GET_SLOT, [handle])?;
    if (slot as i32) < 0 {
        gcall(c, UNLOCK, NO_ARGS)?;
        return Ok(slot);
    }
    let rec = MIDI.wrapping_add(slot.wrapping_mul(MIDI_SLOT_SIZE));
    if rds8(c, rec.wrapping_add(0x28)) == 3 {
        wr8(c, rec.wrapping_add(0x28), 5);
        for k in 0..24u32 {
            let entry = MIDI_ENTRIES + 8 * k;
            if rds8(c, entry.wrapping_add(4)) == slot as i32 {
                let live = rd32(c, entry);
                if (live as i32) >= 0 {
                    gcall(c, STOP, [live])?;
                }
            }
        }
    }
    let status = gcall(c, MIDI_GET_STATUS, [handle])?;
    gcall(c, UNLOCK, NO_ARGS)?;
    Ok(status)
}

// --- The IOP RPC. ------------------------------------------------------------------------------

/// Nothing can end the wait: halt with `what`.
fn stuck(c: &mut Cpu, what: &str) -> R<()> {
    let pc = c.pc;
    c.fatal(pc, what);
    Err(Unwound)
}

/// `int SND_IopCallRpc(int command, void* src, int size)` (0x3c0b10): when `size` is non-zero
/// `SND_MemCopy` copies `size` bytes of `src` into the send buffer; then the SND SIF client is
/// polled (`sceSifCheckStatRpc`) until it is idle, and `sceSifCallRpc(client, command, mode,
/// buffer, size, 0, 0, 0, 0)` runs, `mode` being 1 for command 2 (no wait) and 0 otherwise.
/// Returns the call's result.
pub fn iop_call_rpc(c: &mut Cpu, command: u32, src: u32, size: u32) -> R<u32> {
    let mode = (command == 2) as u32;
    if size != 0 {
        gcall(c, MEM_COPY, [RPC_BUFFER, src, size])?;
    }
    let mut lines = 0;
    while gcall(c, SIF_CHECK_STAT_RPC, [RPC_CLIENT])? != 0 {
        if lines >= WAIT_LINES {
            stuck(
                c,
                "SND_IopCallRpc: the SIF client stays busy (the old body spun for it)",
            )?;
        }
        lines += 1;
        // The IOP finishes the previous call over time: let a scanline pass and deliver what
        // is due, as the old spin's event checks did.
        pass_scanline(c, At::Here);
    }
    c.g[T0][0] = sx(size);
    c.g[T1][0] = 0;
    c.g[T2][0] = 0;
    c.g[T3][0] = 0;
    framed(c, 0x10, |c, buf| {
        // The ninth argument, on the stack.
        wr32(c, buf, 0);
        gcall(c, SIF_CALL_RPC, [RPC_CLIENT, command, mode, RPC_BUFFER])
    })
}

// --- Register adapters. ------------------------------------------------------------------------

/// Leave with `r` as the result, returning to `ra`; nothing when a callee unwound.
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_is_initialised(c: &mut Cpu) {
    let v = is_initialised(c);
    set_ret(c, v as u32);
    ret(c);
}

fn a_shutdown_and_clear(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = shutdown_and_clear(c).map(|_| 0);
    done(c, ra, r);
}

fn a_get_init_info(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (device, out_heap, out_size) = (arg(c, 0), arg(c, 1), arg(c, 2));
    let r = get_init_info(c, device, out_heap, out_size).map(|v| v as u32);
    done(c, ra, r);
}

fn a_set_config64(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (first, second) = (arg(c, 0), arg(c, 1));
    let r = set_config64(c, first, second).map(|_| 0);
    done(c, ra, r);
}

fn a_set_config_percent4b(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let index = arg(c, 0);
    let percent = farg(c, 0);
    let r = set_config_percent4b(c, index, percent).map(|v| v as u32);
    done(c, ra, r);
}

fn a_get_config_percent4b(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (index, out) = (arg(c, 0), arg(c, 1));
    let r = get_config_percent4b(c, index, out).map(|v| v as u32);
    done(c, ra, r);
}

fn a_set_config_cc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (first, second) = (arg(c, 0), arg(c, 1));
    let r = set_config_cc(c, first, second).map(|_| 0);
    done(c, ra, r);
}

fn a_remove_service_callback(c: &mut Cpu) {
    let cb = arg(c, 0);
    remove_service_callback(c, cb);
    ret(c);
}

fn a_mem_get_free_percent(c: &mut Cpu) {
    let v = mem_get_free_percent(c);
    set_ret(c, v as u32);
    ret(c);
}

fn a_channel_key_off(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let handle = arg(c, 0);
    let r = channel_key_off(c, handle);
    done(c, ra, r);
}

fn a_calc_prime_delay(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (rate, delay) = (arg(c, 0) as i32, arg(c, 1) as i32);
    let r = calc_prime_delay(c, rate, delay).map(|v| v as u32);
    done(c, ra, r);
}

fn a_isqrt(c: &mut Cpu) {
    let v = isqrt(arg(c, 0) as i32);
    set_ret(c, v as u32);
    ret(c);
}

fn a_next_prime_delay(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (duration, rate) = (arg(c, 0) as i32, arg(c, 1) as i32);
    let r = next_prime_delay(c, duration, rate).map(|v| v as u32);
    done(c, ra, r);
}

fn a_remove_event_callback(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let cb = arg(c, 0);
    let r = remove_event_callback(c, cb).map(|_| 0);
    done(c, ra, r);
}

fn a_bank_is_in_use(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let bank = arg(c, 0);
    let r = bank_is_in_use(c, bank).map(|v| v as u32);
    done(c, ra, r);
}

fn a_get_sound_info(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (bank, a1, info, track, t0) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4));
    let r = get_sound_info(c, bank, a1, info, track, t0).map(|v| v as u32);
    done(c, ra, r);
}

fn a_set_aux_send(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (handle, send, level) = (arg(c, 0), arg(c, 1), arg(c, 2));
    let r = set_aux_send(c, handle, send, level);
    done(c, ra, r);
}

fn a_get_time_remaining(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let handle = arg(c, 0);
    let r = get_time_remaining(c, handle).map(|v| v as u32);
    done(c, ra, r);
}

fn a_midi_shutdown(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = midi_shutdown(c).map(|_| 0);
    done(c, ra, r);
}

fn a_midi_play(c: &mut Cpu) {
    let (song, data, a2, a3) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    let v = midi_play(c, song, data, a2, a3);
    set_ret(c, v as u32);
    ret(c);
}

fn a_midi_pause(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let handle = arg(c, 0);
    let r = midi_pause(c, handle);
    done(c, ra, r);
}

fn a_iop_call_rpc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (command, src, size) = (arg(c, 0), arg(c, 1), arg(c, 2));
    let r = iop_call_rpc(c, command, src, size);
    done(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003c_5df0, a_is_initialised, "SND_IsInitialised"),
    (0x003c_5e08, a_shutdown_and_clear, "SND_ShutdownAndClear"),
    (0x003c_5e58, a_get_init_info, "SND_GetInitInfo"),
    (0x003c_5ed0, a_set_config64, "SND_SetConfig64"),
    (
        0x003c_5f18,
        a_set_config_percent4b,
        "SND_SetConfigPercent4B",
    ),
    (
        0x003c_5f70,
        a_get_config_percent4b,
        "SND_GetConfigPercent4B",
    ),
    (0x003c_5fd0, a_set_config_cc, "SND_SetConfigCC"),
    (
        0x003c_6040,
        a_remove_service_callback,
        "SND_RemoveServiceCallback",
    ),
    (0x003c_6240, a_mem_get_free_percent, "SND_MemGetFreePercent"),
    (0x003c_7138, a_channel_key_off, "SND_ChannelKeyOff"),
    (0x003c_fb38, a_calc_prime_delay, "SND_CalcPrimeDelay"),
    (0x003c_fb68, a_isqrt, "SND_ISqrt"),
    (0x003c_fb98, a_next_prime_delay, "SND_NextPrimeDelay"),
    (0x003b_5470, a_timer_null_callback, "SND_TimerNullCallback"),
    (
        0x003b_5a60,
        a_remove_event_callback,
        "SND_RemoveEventCallback",
    ),
    (0x003b_65d0, a_bank_is_in_use, "SND_BankIsInUse"),
    (0x003b_6670, a_get_sound_info, "SND_GetSoundInfo"),
    (0x003b_88c8, a_set_aux_send, "SND_SetAuxSend"),
    (0x003b_8ad8, a_get_time_remaining, "SND_GetTimeRemaining"),
    (0x003b_9880, a_midi_shutdown, "SNDMIDI_Shutdown"),
    (0x003b_9a00, a_midi_play, "SNDMIDI_Play"),
    (0x003b_9d00, a_midi_pause, "SNDMIDI_Pause"),
    (0x003c_0b10, a_iop_call_rpc, "SND_IopCallRpc"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{Rng, DATA};

    const SEEDS: u32 = 200;

    /// The gate of this file's fakes (`MAGIC`: on), the next-handle script (calls answered
    /// with 1: `NEXT_K`, call counter `NEXT_N`, cursors at `NEXT_IDX`), one call counter and
    /// four scripted answers per callee, the options block the `SND_SetConfig` fake saw, the
    /// seed of the block `SND_GetConfig` writes, and where the wrappers store `v0`.
    const GATE: u32 = DATA + 0x9c00;
    const MAGIC: u32 = 0x5d09_0001;
    const NEXT_N: u32 = GATE + 0x8;
    const NEXT_K: u32 = GATE + 0xc;
    const COUNTERS: u32 = GATE + 0x10;
    const ANSWERS: u32 = GATE + 0x80;
    const NEXT_IDX: u32 = GATE + 0x200;
    const SNAP: u32 = GATE + 0x240;
    const SEED_WORD: u32 = GATE + 0x330;
    const RES: u32 = GATE + 0x340;
    /// Whether the header parser fills its three records, and the seed of the words it writes.
    const PARSE_FILLS: u32 = GATE + 0x348;
    const PARSE_SEED: u32 = GATE + 0x34c;
    /// Words of the options block the config fakes write and copy.
    const BLOCK_WORDS: u32 = 0x38;

    // Callee indices (answers and counters).
    const K_HANDLE: u32 = 0;
    const K_STOP_VOICES: u32 = 2;
    const K_CALC_SEND: u32 = 3;
    const K_APPLY_SEND: u32 = 4;
    const K_GET_POS: u32 = 5;
    const K_LOCK: u32 = 6;
    const K_UNLOCK: u32 = 7;
    const K_BANK_VALIDATE: u32 = 8;
    const K_IS_DONE: u32 = 9;
    const K_PATCH: u32 = 10;
    const K_PARSE: u32 = 11;
    const K_FREE: u32 = 12;
    const K_SHUTDOWN: u32 = 15;
    const K_STOP_ALL: u32 = 16;
    const K_RM_TICK: u32 = 17;
    const K_SLOT: u32 = 18;
    const K_STOP: u32 = 19;
    const K_STATUS: u32 = 20;
    const K_COPY: u32 = 21;
    const K_CHECK: u32 = 22;
    const K_CALL_RPC: u32 = 23;

    /// The channel table (8 channels), the envelope table, the bank table, the sound info,
    /// the track record and other buffers the fixtures lay out (all below the gate block).
    const CHANS: u32 = DATA + 0x2000;
    const ENV: u32 = DATA + 0x2800;
    const BANKS: u32 = DATA + 0x3000;
    const INFO: u32 = DATA + 0x3100;
    const TRACK: u32 = DATA + 0x3200;
    const OUT_A: u32 = DATA + 0x3300;
    const OUT_B: u32 = DATA + 0x3310;
    const SONG: u32 = DATA + 0x3400;
    const MIDI_DATA: u32 = DATA + 0x3500;
    const HEAP_REC: u32 = DATA + 0x3600;
    const SRC: u32 = DATA + 0x3700;

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    fn put8(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write8(a, v as u8);
    }

    fn put16(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write16(a, v as u16);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// A float's bits: ordinary values, zeros and negatives, now and then arbitrary bits.
    fn rf(r: &mut Rng) -> u32 {
        const F: [f32; 10] = [0.0, 0.5, 1.0, -1.0, 0.01, 3.5, 0.001, 100.0, -77.25, 2.55];
        if r.next_u32() % 5 == 0 {
            r.next_u32()
        } else {
            F[(r.next_u32() % 10) as usize].to_bits()
        }
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), then `fix`.
    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5d09_0000 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    /// The next scripted answer of callee `k`.
    fn scripted(c: &mut Cpu, k: u32) -> u32 {
        let n = c.bus.read32(COUNTERS + 4 * k);
        c.bus.write32(COUNTERS + 4 * k, n + 1);
        c.bus.read32(ANSWERS + 16 * k + 4 * (n & 3))
    }

    macro_rules! fake_callee {
        ($name:ident, $k:expr, $gen:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $gen);
                }
                let v = scripted(c, $k);
                c.g[V0][0] = sx(v);
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    fake_callee!(fake_handle, K_HANDLE, ssx3_ee::s13::f_003ba6e8__generated);
    fake_callee!(
        fake_stop_voices,
        K_STOP_VOICES,
        ssx3_ee::s13::f_003c2440__generated
    );
    fake_callee!(
        fake_calc_send,
        K_CALC_SEND,
        ssx3_ee::s13::f_003ba740__generated
    );
    fake_callee!(
        fake_apply_send,
        K_APPLY_SEND,
        ssx3_ee::s13::f_003c27e0__generated
    );
    fake_callee!(fake_get_pos, K_GET_POS, ssx3_ee::s13::f_003c4318__generated);
    fake_callee!(fake_lock, K_LOCK, ssx3_ee::s13::f_003b58a0__generated);
    fake_callee!(fake_unlock, K_UNLOCK, ssx3_ee::s13::f_003b58d8__generated);
    fake_callee!(
        fake_bank_validate,
        K_BANK_VALIDATE,
        ssx3_ee::s13::f_003b64d8__generated
    );
    fake_callee!(fake_is_done, K_IS_DONE, ssx3_ee::s13::f_003b8ab8__generated);
    fake_callee!(fake_patch, K_PATCH, ssx3_ee::s13::f_003c6540__generated);

    /// `SND_ParseStreamHeader`. On request it fills the header, the patch parameters and the extra
    /// info, each to its full size, as the real one does.
    fn fake_parse(c: &mut Cpu) {
        if c.bus.read32(GATE) == MAGIC && c.bus.read32(PARSE_FILLS) != 0 {
            let mut r = Rng(u64::from(c.bus.read32(PARSE_SEED)));
            for (record, size) in [(A2, 4), (A3, 0x68), (T0, 0x1c)] {
                let at = c.g[record][0] as u32;
                for i in 0..size / 4 {
                    put32(c, at + 4 * i, r.next_u32());
                }
            }
            // Up to six channels, whose buffers the caller frees.
            let info = c.g[A2][0] as u32;
            let channels = r.next_u32() % 7;
            put8(c, info + 2, channels);
        }
        scripted_parse(c)
    }

    fake_callee!(scripted_parse, K_PARSE, ssx3_ee::s13::f_003bb820__generated);
    fake_callee!(fake_free, K_FREE, ssx3_ee::s13::f_003b5e98__generated);
    fake_callee!(
        fake_shutdown,
        K_SHUTDOWN,
        ssx3_ee::s13::f_003b5320__generated
    );
    fake_callee!(
        fake_stop_all,
        K_STOP_ALL,
        ssx3_ee::s13::f_003b98c0__generated
    );
    fake_callee!(fake_rm_tick, K_RM_TICK, ssx3_ee::s13::f_003b5948__generated);
    fake_callee!(fake_slot, K_SLOT, ssx3_ee::s13::f_003b8d98__generated);
    fake_callee!(fake_stop, K_STOP, ssx3_ee::s13::f_003b89e0__generated);
    fake_callee!(fake_status, K_STATUS, ssx3_ee::s13::f_003b9fc8__generated);
    fake_callee!(fake_copy, K_COPY, ssx3_ee::s13::f_003c51e8__generated);
    fake_callee!(fake_check, K_CHECK, ssx3_ee::s15::f_00426f08__generated);
    fake_callee!(
        fake_call_rpc,
        K_CALL_RPC,
        ssx3_ee::s15::f_00426d18__generated
    );

    /// `SND_NextHandleChannel(first, cursor)`: the first `NEXT_K` calls store the next index of
    /// the script at `NEXT_IDX` into `*cursor` and answer 1, then 0.
    fn fake_next(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_next), ssx3_ee::s13::f_003baa00__generated);
        }
        let n = c.bus.read32(NEXT_N);
        c.bus.write32(NEXT_N, n + 1);
        if n < c.bus.read32(NEXT_K) {
            let cursor = c.g[A1][0] as u32;
            let idx = c.bus.read32(NEXT_IDX + 4 * (n % 8));
            c.bus.write32(cursor, idx);
            c.g[V0][0] = 1;
        } else {
            c.g[V0][0] = 0;
        }
        c.pc = c.g[RA][0] as u32;
    }

    /// `SND_GetConfig(out)`: writes a block derived from `SEED_WORD`.
    fn fake_get_config(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_config),
                ssx3_ee::s13::f_003b4dd8__generated,
            );
        }
        let out = c.g[A0][0] as u32;
        let seed = c.bus.read32(SEED_WORD);
        for i in 0..BLOCK_WORDS {
            let w = seed.wrapping_add(i.wrapping_mul(0x9e37_79b1));
            c.bus.write32(out.wrapping_add(4 * i), w);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    /// `SND_SetConfig(cfg)`: keeps a copy of the block at `SNAP`.
    fn fake_set_config(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_set_config),
                ssx3_ee::s13::f_003b4fc0__generated,
            );
        }
        let cfg = c.g[A0][0] as u32;
        for i in 0..BLOCK_WORDS {
            let w = c.bus.read32(cfg.wrapping_add(4 * i));
            c.bus.write32(SNAP + 4 * i, w);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    /// Hook the fakes into the override slots (once per process) and gate them on for this
    /// machine.
    fn arm(c: &mut Cpu) {
        let slots: [(*mut fn(&mut Cpu), fn(&mut Cpu)); 24] = [
            (
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003BA6E8),
                fake_handle,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003BAA00),
                fake_next,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003C2440),
                fake_stop_voices,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003BA740),
                fake_calc_send,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003C27E0),
                fake_apply_send,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003C4318),
                fake_get_pos,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B58A0),
                fake_lock,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B58D8),
                fake_unlock,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B64D8),
                fake_bank_validate,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B8AB8),
                fake_is_done,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003C6540),
                fake_patch,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003BB820),
                fake_parse,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B5E98),
                fake_free,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B4DD8),
                fake_get_config,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B4FC0),
                fake_set_config,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B5320),
                fake_shutdown,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B98C0),
                fake_stop_all,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B5948),
                fake_rm_tick,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B8D98),
                fake_slot,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B89E0),
                fake_stop,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B9FC8),
                fake_status,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003C51E8),
                fake_copy,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00426F08),
                fake_check,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00426D18),
                fake_call_rpc,
            ),
        ];
        for (slot, f) in slots {
            hook(slot, f, prev_cell(f));
        }
        c.bus.write32(GATE, MAGIC);
    }

    /// The scripted answers of callee `k`.
    fn ans(c: &mut Cpu, k: u32, v: [u32; 4]) {
        for (i, x) in v.iter().enumerate() {
            c.bus.write32(ANSWERS + 16 * k + 4 * i as u32, *x);
        }
    }

    /// `SND_NextHandleChannel` answers 1 up to `max` times, storing cursors below 8.
    fn next_script(c: &mut Cpu, r: &mut Rng, max: u32) {
        c.bus.write32(NEXT_K, r.next_u32() % (max + 1));
        for i in 0..8 {
            c.bus.write32(NEXT_IDX + 4 * i, r.next_u32() % 8);
        }
    }

    /// Eight random channel records behind `STATE + ST_CHANNELS`.
    fn chans(c: &mut Cpu, r: &mut Rng) {
        for i in 0..(8 * CH_SIZE / 4) {
            put32(c, CHANS + 4 * i, r.next_u32());
        }
        put32(c, STATE + ST_CHANNELS, CHANS);
    }

    store_v0!(old_is_initialised, ssx3_ee::s13::f_003c5df0__generated);
    store_v0!(new_is_initialised, a_is_initialised);
    store_v0!(old_get_init_info, ssx3_ee::s13::f_003c5e58__generated);
    store_v0!(new_get_init_info, a_get_init_info);
    store_v0!(
        old_set_config_percent4b,
        ssx3_ee::s13::f_003c5f18__generated
    );
    store_v0!(new_set_config_percent4b, a_set_config_percent4b);
    store_v0!(
        old_get_config_percent4b,
        ssx3_ee::s13::f_003c5f70__generated
    );
    store_v0!(new_get_config_percent4b, a_get_config_percent4b);
    store_v0!(old_mem_free_percent, ssx3_ee::s13::f_003c6240__generated);
    store_v0!(new_mem_free_percent, a_mem_get_free_percent);
    store_v0!(old_key_off, ssx3_ee::s13::f_003c7138__generated);
    store_v0!(new_key_off, a_channel_key_off);
    store_v0!(old_calc_prime, ssx3_ee::s14::f_003cfb38__generated);
    store_v0!(new_calc_prime, a_calc_prime_delay);
    store_v0!(old_isqrt, ssx3_ee::s14::f_003cfb68__generated);
    store_v0!(new_isqrt, a_isqrt);
    store_v0!(old_next_prime, ssx3_ee::s14::f_003cfb98__generated);
    store_v0!(new_next_prime, a_next_prime_delay);
    store_v0!(old_bank_in_use, ssx3_ee::s13::f_003b65d0__generated);
    store_v0!(new_bank_in_use, a_bank_is_in_use);
    store_v0!(old_sound_info, ssx3_ee::s13::f_003b6670__generated);
    store_v0!(new_sound_info, a_get_sound_info);
    store_v0!(old_aux_send, ssx3_ee::s13::f_003b88c8__generated);
    store_v0!(new_aux_send, a_set_aux_send);
    store_v0!(old_time_remaining, ssx3_ee::s13::f_003b8ad8__generated);
    store_v0!(new_time_remaining, a_get_time_remaining);
    store_v0!(old_midi_play, ssx3_ee::s13::f_003b9a00__generated);
    store_v0!(new_midi_play, a_midi_play);
    store_v0!(old_midi_pause, ssx3_ee::s13::f_003b9d00__generated);
    store_v0!(new_midi_pause, a_midi_pause);
    store_v0!(old_iop_call_rpc, ssx3_ee::s13::f_003c0b10__generated);
    store_v0!(new_iop_call_rpc, a_iop_call_rpc);

    /// Installed flag 1 (yes), 0, 2, -1 and 0x81 (a signed byte).
    #[test]
    fn is_initialised_boundary() {
        run(
            old_is_initialised,
            new_is_initialised,
            0x003c_5df0,
            SEEDS,
            &|c, r, _| {
                put8(c, STATE + ST_INSTALLED, pick(r, &[0, 1, 1, 2, 0xff, 0x81]));
            },
        );
    }

    /// The shutdown call and the zeroed heap cell.
    #[test]
    fn shutdown_and_clear_boundary() {
        run(
            ssx3_ee::s13::f_003c5e08__generated,
            a_shutdown_and_clear,
            0x003c_5e08,
            SEEDS,
            &|c, r, _| {
                arm(c);
                ans(c, K_SHUTDOWN, [r.next_u32(); 4]);
                put32(c, HEAP_CELL, r.next_u32() | 1);
            },
        );
    }

    /// Device 0 and other devices; installed (1), not (0, 2), and the two outputs aliased
    /// now and then (the second store wins).
    #[test]
    fn get_init_info_boundary() {
        run(
            old_get_init_info,
            new_get_init_info,
            0x003c_5e58,
            SEEDS,
            &|c, r, _| {
                put8(c, STATE + ST_INSTALLED, pick(r, &[0, 1, 1, 2]));
                put32(c, HEAP_CELL, r.next_u32());
                put32(c, HEAP_SIZE_CELL, r.next_u32());
                let device = pick(r, &[0, 0, 0, 1, 5, 0xffff_ffff]);
                let size_out = if r.next_u32() % 6 == 0 { OUT_A } else { OUT_B };
                for i in 0..8 {
                    put32(c, OUT_A + 4 * i, r.next_u32());
                }
                args(c, &[device, OUT_A, size_out]);
            },
        );
    }

    /// Both words random; the block the fake wrote is copied back with them in place.
    #[test]
    fn set_config64_boundary() {
        run(
            ssx3_ee::s13::f_003c5ed0__generated,
            a_set_config64,
            0x003c_5ed0,
            SEEDS,
            &|c, r, _| {
                arm(c);
                put32(c, SEED_WORD, r.next_u32());
                let (first, second) = (r.next_u32(), r.next_u32());
                args(c, &[first, second]);
            },
        );
    }

    /// Index 0 and other indices; percents: ordinary, zero, negative, huge and arbitrary bits
    /// (the saturating conversion).
    #[test]
    fn set_config_percent4b_boundary() {
        run(
            old_set_config_percent4b,
            new_set_config_percent4b,
            0x003c_5f18,
            SEEDS,
            &|c, r, _| {
                arm(c);
                put32(c, SEED_WORD, r.next_u32());
                args(c, &[pick(r, &[0, 0, 0, 1, 0x8000_0000])]);
                c.f[12] = rf(r);
            },
        );
    }

    /// Index 0 and other indices; the byte at +0x4b is anything.
    #[test]
    fn get_config_percent4b_boundary() {
        run(
            old_get_config_percent4b,
            new_get_config_percent4b,
            0x003c_5f70,
            SEEDS,
            &|c, r, _| {
                arm(c);
                put32(c, SEED_WORD, r.next_u32());
                put32(c, OUT_A, r.next_u32());
                args(c, &[pick(r, &[0, 0, 0, 2]), OUT_A]);
            },
        );
    }

    /// Both words random.
    #[test]
    fn set_config_cc_boundary() {
        run(
            ssx3_ee::s13::f_003c5fd0__generated,
            a_set_config_cc,
            0x003c_5fd0,
            SEEDS,
            &|c, r, _| {
                arm(c);
                put32(c, SEED_WORD, r.next_u32());
                let (first, second) = (r.next_u32(), r.next_u32());
                args(c, &[first, second]);
            },
        );
    }

    /// Fills the callback list of `count_off`/`table_off` with 8 words and the count byte with
    /// a value, and picks a callback (an entry or a stranger).
    fn callbacks(c: &mut Cpu, r: &mut Rng, count_off: u32, table_off: u32) {
        let count = pick(r, &[0, 1, 2, 3, 5, 8, 8, 0x20, 0x80, 0xff]);
        put8(c, STATE + count_off, count);
        let mut words = [0u32; 8];
        for (i, w) in words.iter_mut().enumerate() {
            *w = 0x1000 + r.next_u32() % 0x100;
            put32(c, STATE + table_off + 4 * i as u32, *w);
        }
        let which = r.next_u32() as usize % 8;
        let cb = if r.next_u32() % 4 == 0 {
            0x2000
        } else {
            words[which]
        };
        args(c, &[cb]);
    }

    /// Counts 0, 1.. 8, 0x20, negative (0x80, 0xff); the callback first, in the middle, last
    /// or absent.
    #[test]
    fn remove_service_callback_boundary() {
        run(
            ssx3_ee::s13::f_003c6040__generated,
            a_remove_service_callback,
            0x003c_6040,
            SEEDS,
            &|c, r, _| callbacks(c, r, ST_SERVICE_CBS, ST_SERVICE_TABLE),
        );
    }

    /// As the service list, under the (faked) lock.
    #[test]
    fn remove_event_callback_boundary() {
        run(
            ssx3_ee::s13::f_003b5a60__generated,
            a_remove_event_callback,
            0x003b_5a60,
            SEEDS,
            &|c, r, _| {
                arm(c);
                callbacks(c, r, ST_EVENT_CBS, ST_EVENT_TABLE);
            },
        );
    }

    /// Totals including 0 (the hardware division by zero), used above total (negative).
    #[test]
    fn mem_get_free_percent_boundary() {
        run(
            old_mem_free_percent,
            new_mem_free_percent,
            0x003c_6240,
            SEEDS,
            &|c, r, _| {
                put32(c, HEAP_RECORD_PTR, HEAP_REC);
                let (x, y) = (r.next_u32(), r.next_u32());
                let total = pick(r, &[0, 1, 100, 0x10000, 0x800000, 0xffff_fff0, x]);
                let used = pick(r, &[0, 1, 50, 0x8000, 0x900000, 0xffff_fff8, y]);
                put32(c, HEAP_REC + 8, total);
                put32(c, HEAP_REC + 0x10, used);
            },
        );
    }

    /// Channels with release segments negative (stop), at or below the segment now playing
    /// (nothing) and above it (the envelope step with random, now and then zero, tick counts);
    /// invalid and valid handles; zero to eight cursors.
    #[test]
    fn channel_key_off_boundary() {
        run(old_key_off, new_key_off, 0x003c_7138, SEEDS, &|c, r, _| {
            arm(c);
            chans(c, r);
            for i in 0..8 {
                let ch = CHANS + i * CH_SIZE;
                put8(c, ch + CH_ENV_SEGMENT, pick(r, &[0, 1, 2, 5, 0x7f, 0xff]));
                put8(
                    c,
                    ch + CH_RELEASE_SEGMENT,
                    pick(r, &[0, 1, 2, 3, 0x7f, 0x80, 0xff]),
                );
                put32(c, ch + CH_ENV_TABLE, ENV);
            }
            for i in 0..0x100 {
                let w = if i % 2 == 0 {
                    pick(r, &[0, 1, 100, 0xffff_fff0, 7])
                } else {
                    r.next_u32()
                };
                put32(c, ENV + 4 * i, w);
            }
            ans(c, K_HANDLE, [pick(r, &[0xffff_ffff, 0, 3, 5]); 4]);
            ans(c, K_STOP_VOICES, [r.next_u32(); 4]);
            next_script(c, r, 8);
            args(c, &[r.next_u32()]);
        });
    }

    /// Rates and delays including negative delays (rounded toward zero), 0 and tiny ones; the
    /// prime search itself runs in the real callees.
    #[test]
    fn calc_prime_delay_boundary() {
        run(
            old_calc_prime,
            new_calc_prime,
            0x003c_fb38,
            SEEDS,
            &|c, r, _| {
                let rate = pick(r, &[0, 1, 8000, 22050, 44100, 48000, 0xffff_ff00]);
                let delay = pick(
                    r,
                    &[
                        0,
                        1,
                        15,
                        16,
                        17,
                        100,
                        1000,
                        2000,
                        0xffff_ffff,
                        0xffff_fff0,
                        0xffff_ff9c,
                    ],
                );
                args(c, &[rate, delay]);
            },
        );
    }

    /// Negative, zero, small, perfect-square and ordinary inputs (the counting loop).
    #[test]
    fn isqrt_boundary() {
        run(old_isqrt, new_isqrt, 0x003c_fb68, SEEDS, &|c, r, _| {
            let big = r.next_u32() % 3_000_000;
            let n = pick(
                r,
                &[
                    0xffff_ff00,
                    0xffff_ffff,
                    0,
                    1,
                    2,
                    3,
                    4,
                    5,
                    15,
                    16,
                    17,
                    99,
                    100,
                    255,
                    256,
                    65535,
                    65536,
                    100_000,
                    1_000_000,
                    big,
                ],
            );
            args(c, &[n]);
        });
    }

    /// Durations and rates giving counts below 3 (clamped), primes, composites and larger
    /// numbers; a negative product (clamped too).
    #[test]
    fn next_prime_delay_boundary() {
        run(
            old_next_prime,
            new_next_prime,
            0x003c_fb98,
            SEEDS,
            &|c, r, _| {
                let duration = pick(r, &[0, 1, 2, 3, 7, 10, 100, 997, 1000, 5000, 0xffff_fff9]);
                let rate = pick(r, &[0, 1, 3, 1000, 8000, 22050, 44100, 48000]);
                args(c, &[duration, rate]);
            },
        );
    }

    /// The callback does nothing.
    #[test]
    fn timer_null_callback_boundary() {
        run(
            ssx3_ee::s13::f_003b5470__generated,
            a_timer_null_callback,
            0x003b_5470,
            8,
            &|c, r, _| {
                let (x, y) = (r.next_u32(), r.next_u32());
                args(c, &[x, y]);
            },
        );
    }

    /// Bank validation fails (-8) or passes; zero to eight channels (and a negative count);
    /// the bank of each channel matches or not; the handle done or not (the first not-done
    /// match ends the walk).
    #[test]
    fn bank_is_in_use_boundary() {
        run(
            old_bank_in_use,
            new_bank_in_use,
            0x003b_65d0,
            SEEDS,
            &|c, r, _| {
                arm(c);
                chans(c, r);
                let bank = pick(r, &[0, 1, 2, 3]);
                put16(
                    c,
                    STATE + ST_CHANNEL_COUNT,
                    pick(r, &[0, 1, 3, 8, 8, 0xffff, 0x8000]),
                );
                for i in 0..8 {
                    let ch = CHANS + i * CH_SIZE;
                    put16(c, ch + CH_BANK, pick(r, &[bank, bank, 0, 1, 2, 3]));
                }
                ans(c, K_BANK_VALIDATE, [pick(r, &[0, 0, 0, 1, 0xffff_fff8]); 4]);
                let (d0, d1, d2) = (pick(r, &[0, 1]), pick(r, &[0, 1]), pick(r, &[0, 1]));
                ans(c, K_IS_DONE, [d0, d1, d2, 1]);
                args(c, &[bank]);
            },
        );
    }

    /// Invalid bank (negative), no patch, then a patch: zero to five track slots, each
    /// holding a buffer or none; the lock and the free calls.
    #[test]
    fn get_sound_info_boundary() {
        run(
            old_sound_info,
            new_sound_info,
            0x003b_6670,
            SEEDS,
            &|c, r, _| {
                arm(c);
                put32(c, STATE + ST_BANKS, BANKS);
                for i in 0..0x20 {
                    put32(c, BANKS + 4 * i, r.next_u32());
                }
                ans(c, K_BANK_VALIDATE, [pick(r, &[0, 0, 0, 0xffff_fff8, 5]); 4]);
                ans(c, K_PATCH, [pick(r, &[0, 0x1234, 0x5678, 0x1234]); 4]);
                ans(c, K_PARSE, [r.next_u32(); 4]);
                ans(c, K_FREE, [r.next_u32(); 4]);
                put8(c, INFO + 2, pick(r, &[0, 1, 2, 3, 5]));
                for i in 0..0x30 {
                    let w = if r.next_u32() % 3 == 0 {
                        0
                    } else {
                        r.next_u32() | 0x100
                    };
                    put32(c, TRACK + 4 * i, w);
                }
                let bank = pick(r, &[0, 1, 2, 3]);
                let (a1, t0) = (r.next_u32(), r.next_u32());
                args(c, &[bank, a1, INFO, TRACK, t0]);
            },
        );
    }

    /// The value form against the pointer form with the parser filling its records: an invalid
    /// bank, no patch, and sounds of zero to six channels. The pointer form's words start out
    /// nonzero, and -8 leaves them alone.
    #[test]
    fn sound_info_value_matches_pointer() {
        /// The code, and the rate and sample count where the function wrote them.
        fn store(c: &mut Cpu, code: i32, rate: u32, samples: u32) {
            put32(c, RES, code as u32);
            if code >= 0 {
                put32(c, OUT_A, rate);
                put32(c, OUT_A + 4, samples);
            }
        }
        fn pointer(c: &mut Cpu) {
            let (bank, sound) = (arg(c, 0), arg(c, 1));
            // On the stack like the value form's, where the oracle takes the addresses as equal.
            let info = c.g[SP][0] as u32 - 0x200;
            let (track, extra) = (info + 0x80, info + 0x100);
            let code = get_sound_info(c, bank, sound, info, track, extra).unwrap();
            let (rate, samples) = (c.lhu(info) as u32, rd32(c, extra));
            store(c, code, rate, samples);
        }
        fn owned(c: &mut Cpu) {
            let (bank, sound) = (arg(c, 0), arg(c, 1));
            let info = get_sound_info_value(c, bank, sound).unwrap();
            assert!(info.code == 0 || (info.rate, info.sample_count) == (0, 0));
            store(c, info.code, info.rate.into(), info.sample_count);
        }
        let fix = |c: &mut Cpu, r: &mut Rng, _: u32| {
            arm(c);
            put32(c, STATE + ST_BANKS, BANKS);
            for i in 0..0x20 {
                put32(c, BANKS + 4 * i, r.next_u32());
            }
            put32(c, PARSE_FILLS, 1);
            put32(c, PARSE_SEED, r.next_u32());
            put32(c, OUT_A, r.next_u32() | 1);
            put32(c, OUT_A + 4, r.next_u32() | 1);
            let bad_bank = pick(r, &[0, 0, 0, 0xffff_fff8]);
            ans(c, K_BANK_VALIDATE, [bad_bank; 4]);
            ans(c, K_PATCH, [pick(r, &[0, 0x1234, 0x5678]); 4]);
            args(c, &[r.next_u32() % 4, r.next_u32()]);
        };
        run(pointer, owned, 0x003b_6670, SEEDS, &fix);
    }

    /// Invalid and valid handles; zero to eight cursors; the four send slots; levels as
    /// bytes.
    #[test]
    fn set_aux_send_boundary() {
        run(
            old_aux_send,
            new_aux_send,
            0x003b_88c8,
            SEEDS,
            &|c, r, _| {
                arm(c);
                chans(c, r);
                ans(c, K_HANDLE, [pick(r, &[0xffff_ffff, 0, 2, 7]); 4]);
                ans(c, K_CALC_SEND, [r.next_u32(); 4]);
                ans(c, K_APPLY_SEND, [r.next_u32(); 4]);
                next_script(c, r, 8);
                let handle = r.next_u32();
                let send = pick(r, &[0, 1, 2, 3]);
                let level = r.next_u32() % 300;
                args(c, &[handle, send, level]);
            },
        );
    }

    /// Invalid handle (-7); channels playing (skipped), positions negative (skipped) and
    /// positive; pitch scales below and above 0x11, zero pitch and zero rate (division by zero
    /// answers); the best of several.
    #[test]
    fn get_time_remaining_boundary() {
        run(
            old_time_remaining,
            new_time_remaining,
            0x003b_8ad8,
            SEEDS,
            &|c, r, _| {
                arm(c);
                chans(c, r);
                for i in 0..8 {
                    let ch = CHANS + i * CH_SIZE;
                    let any = r.next_u32();
                    put32(c, ch + CH_PLAYING, pick(r, &[0xffff_fffd, 0, 0, 5]));
                    put32(
                        c,
                        ch + CH_END,
                        pick(r, &[0, 1000, 100_000, 0x7fff_0000, any]),
                    );
                    put16(c, ch + CH_PITCH, pick(r, &[0, 1, 0x1000, 0x2000, 0xffff]));
                    put16(
                        c,
                        ch + CH_PITCH_SCALE,
                        pick(r, &[0, 0x10, 0x11, 0x1000, 0x2000, 0xffff]),
                    );
                    put16(c, ch + CH_RATE, pick(r, &[0, 1, 0x100, 0x1000, 0xffff]));
                }
                ans(c, K_HANDLE, [pick(r, &[0xffff_ffff, 1, 1, 4]); 4]);
                let pos = [0xffff_ffff, 0, 7, 500, 100_000];
                let (p0, p1, p2, p3) = (
                    pick(r, &pos),
                    pick(r, &pos),
                    pick(r, &pos),
                    pick(r, &[0, 1234]),
                );
                ans(c, K_GET_POS, [p0, p1, p2, p3]);
                next_script(c, r, 8);
                args(c, &[r.next_u32()]);
            },
        );
    }

    /// The lock, stop-all, tick callback removal, cleared state word and unlock.
    #[test]
    fn midi_shutdown_boundary() {
        run(
            ssx3_ee::s13::f_003b9880__generated,
            a_midi_shutdown,
            0x003b_9880,
            SEEDS,
            &|c, r, _| {
                arm(c);
                ans(c, K_LOCK, [r.next_u32(); 4]);
                ans(c, K_STOP_ALL, [r.next_u32(); 4]);
                ans(c, K_RM_TICK, [r.next_u32(); 4]);
                put32(c, MIDI_STATE_WORD, r.next_u32() | 1);
            },
        );
    }

    /// Data with the 8-byte header, the 4-byte header and none; a generation counter that
    /// wraps negative; the first 0..16 slots active (all 16: -9) before a free one; random
    /// contents in the slots and the song.
    #[test]
    fn midi_play_boundary() {
        run(
            old_midi_play,
            new_midi_play,
            0x003b_9a00,
            SEEDS,
            &|c, r, _| {
                for i in 0..0x220 {
                    put32(c, MIDI + 4 * i, r.next_u32());
                }
                let active = pick(r, &[0, 0, 1, 2, 5, 15, 16]);
                for k in 0..16 {
                    let flag = if k < active {
                        r.next_u32() & 0x7fff_ffff
                    } else {
                        r.next_u32() | 0x8000_0000
                    };
                    put32(c, MIDI + k * MIDI_SLOT_SIZE + 0x10, flag);
                }
                put32(
                    c,
                    MIDI_GENERATION,
                    pick(r, &[0, 0x20, 0x7fff_ffe0, 0x7fff_ffff, 0xffff_ffe0, 0x100]),
                );
                for i in 0..8 {
                    put32(c, SONG + 4 * i, r.next_u32());
                    put32(c, MIDI_DATA + 4 * i, r.next_u32());
                }
                match r.next_u32() % 3 {
                    0 => put16(c, MIDI_DATA, 0x444d),
                    1 => put32(c, MIDI_DATA, 0x7844_494d),
                    _ => {}
                }
                let (a2, a3) = (r.next_u32(), r.next_u32());
                args(c, &[SONG, MIDI_DATA, a2, a3]);
            },
        );
    }

    /// Invalid slots (unlock, return it) and valid ones; slots in state 3 (stop the live
    /// entries of the slot: handles negative or not) and others; some status answer.
    #[test]
    fn midi_pause_boundary() {
        run(
            old_midi_pause,
            new_midi_pause,
            0x003b_9d00,
            SEEDS,
            &|c, r, _| {
                arm(c);
                for i in 0..0x1f0 {
                    put32(c, MIDI + 4 * i, r.next_u32());
                }
                let slot = pick(r, &[0xffff_ffff, 0, 1, 5, 15]);
                ans(c, K_SLOT, [slot; 4]);
                ans(c, K_STATUS, [r.next_u32(); 4]);
                ans(c, K_STOP, [r.next_u32(); 4]);
                for k in 0..16 {
                    put8(c, MIDI + k * MIDI_SLOT_SIZE + 0x28, pick(r, &[3, 3, 0, 5]));
                }
                for k in 0..24 {
                    let e = MIDI_ENTRIES + 8 * k;
                    put32(c, e, r.next_u32());
                    put8(
                        c,
                        e + 4,
                        pick(r, &[slot & 0xff, slot & 0xff, 0, 1, 2, 0xff]),
                    );
                }
                args(c, &[r.next_u32()]);
            },
        );
    }

    /// Commands 2 (no wait) and others; no copy (size 0) and a copy; the client busy for none
    /// to two polls; the call's result returned.
    #[test]
    fn iop_call_rpc_boundary() {
        run(
            old_iop_call_rpc,
            new_iop_call_rpc,
            0x003c_0b10,
            SEEDS,
            &|c, r, _| {
                arm(c);
                ans(c, K_COPY, [r.next_u32(); 4]);
                let script = match r.next_u32() % 3 {
                    0 => [0, 0, 0, 0],
                    1 => [1, 0, 0, 0],
                    _ => [1, 1, 0, 0],
                };
                ans(c, K_CHECK, script);
                ans(c, K_CALL_RPC, [r.next_u32(); 4]);
                let command = pick(r, &[0, 1, 2, 2, 3, 7]);
                let size = pick(r, &[0, 0x40, 0x100]);
                args(c, &[command, SRC, size]);
            },
        );
    }

    /// The client idles with the second event, or never: a scanline between two polls, `pc` put
    /// back after an event, the halt after sixty frames.
    #[test]
    fn iop_call_rpc_lets_a_scanline_pass() {
        use crate::call::JOB_RA;
        use crate::waits::testing::{watch, LINE, NEVER};
        let mut c = crate::difftest::fresh();
        arm(&mut c);
        ans(&mut c, K_CHECK, [1; 4]);
        let idle = |c: &mut Cpu, n: usize| ans(c, K_CHECK, [(n < 2) as u32; 4]);
        let w = watch(&mut c, 40_000, idle, |c| {
            assert!(iop_call_rpc(c, 1, 0, 0).is_ok())
        });
        assert_eq!(w.events, [(3 * LINE, JOB_RA), (6 * LINE, JOB_RA)]);
        assert_eq!((w.halts.len(), w.end), (0, (6 * LINE, JOB_RA)));
        ans(&mut c, K_CHECK, [1; 4]);
        let w = watch(&mut c, NEVER, idle, |c| {
            assert!(iop_call_rpc(c, 1, 0, 0).is_err())
        });
        assert_eq!(w.halts.len(), 1);
        assert_eq!((w.halts[0].0, w.halts[0].1), (263 * 60 * LINE, JOB_RA));
    }
}
