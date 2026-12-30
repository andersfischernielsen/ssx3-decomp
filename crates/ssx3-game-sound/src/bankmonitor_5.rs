//! `bankmonitor_5` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-bankmonitor-5`):
//! `PATH_SetVolumePercent`, the monitor timer leaves, the speech-language check and the speech
//! system's event / stream callbacks.
//!
//! The monitor timers (`self + 0x98`, 48 records of `0x2c`), the PATH globals and maps, the
//! speech system (`sBMon`/`cSpeechSys`/`cSpeechInstance`) and its stream messages stay in guest
//! RAM at their addresses and layouts where register-level code still reads them, through the
//! named offsets below. Every callee stays a call by address (`gcall` / `gcall_words`) so the
//! call logs match the old bodies; the two `BankMonitor_AddTimer` calls take whole 64-bit timer
//! descriptors in `a2` and all eight argument lanes (`a0`..`a3`, `t0`..`t3`).
//!
//! The float in `SpeechSystem_StreamWaitCallback` is converted with the PS2 `cvt.w.s` rule
//! (`FpuF32::to_i32`). The object in `SpeechSystem_ApplyEventContext` is a `cRider`: its
//! `cBeing` vtable at `+0x6c0` supplies `getPosition` (slot at vtable `+0x28`) and `isHuman`
//! (vtable `+0x40`), and `+0x870` is `cRider::mViewIndex`.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and register saves, event
//! delivery timing aside from the same loop-head checks, scratch registers the old bodies leave
//! behind, and stale argument registers a callee ignores. Kernel services: none.

use crate::abi::set_ret;
use crate::call::{Unwound, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{SPEECH_SYS, read_audio_base, with_audio_base};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::read_rider;
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

const PATH_TRACK_SET_VOLUME: u32 = 0x003d_62c8;

const BANK_MONITOR_ADD_TIMER: u32 = 0x002a_dca0;

// --- Guest data. -----------------------------------------------------------------------------

const PATH_INITED: u32 = 0x0044_f42c;
const PATH_MASTER_VOLUME: u32 = 0x0044_f42e;
const PATH_SELECTED: u32 = 0x0044_f430;
const PATH_CURRENT_MAP: u32 = 0x0044_f420;
const PATH_MAPS: u32 = 0x0051_7610;
const PATH_MAP_SIZE: u32 = 0x928;
const PATH_MAP_FLAGS: u32 = 0x30;
const PATH_MAP_LOADED: u32 = 0x34;
const PATH_MAP_TRACKS: u32 = 0x58;
const PATH_TRACK_COUNT: u32 = 24;
const PATH_MASK_HIGH: u64 = 0xffff_ffff_f000_0000;
const PATH_MASK_GROUP: u64 = 0x0f00_0000;

const STREAM_MSG_ENTRY: u32 = 0x18;
const STREAM_MSG_REQUEST: u32 = 0x1c;
const STREAM_MSG_SLOT: u32 = 0x20;
const STREAM_ENTRY_SLOT: u32 = 0x0;
const STREAM_ENTRY_STREAM: u32 = 0x4;
const STREAM_ENTRY_USER: u32 = 0x8d0;
/// `gp + 0x6c4`: the speech system (`audio + 0x5560`). Its first word is its
/// `_vb$10cStreamSys` (the stream array), whose own first word is the stream system's
/// `_vb$12cBankManager` (`audio + 0x7768`): typed words read through `vbase`.
const STREAM_GP_SND: u32 = 0x6c4;
const STREAM_GP_SPCH_BLOCKED: u32 = 0x6cc;
const STREAM_MONITOR_OFFSET: u32 = 0x1d8;
const STREAM_DESC_WAIT: u32 = 0x004a_37d8;
const STREAM_DESC_START: u32 = 0x004a_37e0;

/// The speech system's own members are `SsxAudio` fields (`speech_instance`, `speech_callback`,
/// `speech_callback_instance`, `speech_request`); the tests' fixtures place them by offset.
#[cfg(test)]
const SPEECH_INSTANCES: u32 = 0x4;
#[cfg(test)]
const SPEECH_CALLBACK: u32 = 0xc;
#[cfg(test)]
const SPEECH_CALLBACK_INSTANCE: u32 = 0x10;
const SPEECH_VTABLE: u32 = 0x1bc;

#[cfg(test)]
const ENTRY_USED: u32 = 0x18;
#[cfg(test)]
const ENTRY_ID: u32 = 0x20;
#[cfg(test)]
const ENTRY_KEY: u32 = 0x24;
#[cfg(test)]
const ENTRY_OBJ: u32 = 0x28;
#[cfg(test)]
const ENTRY_W: u32 = 0x2c;
#[cfg(test)]
const ENTRY_T: u32 = 0x30;
#[cfg(test)]
const ENTRY_K: u32 = 0x34;

const RIDER_BEING_VPTR: u32 = 0x6c0;
const BEING_SLOT_GET_POSITION: u32 = 0x28;
const BEING_SLOT_IS_HUMAN: u32 = 0x40;
const SLOT_V05: u32 = 0x8cc;
const SLOT_RADIUS: u32 = 0x8f4;
const SLOT_V08: u32 = 0x8f8;
const SLOT_Z: u32 = 0x8fc;
const SLOT_W: u32 = 0x8d0;

// --- Helpers. --------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// The 8 bytes at `a` as an unaligned little-endian `ldl`/`ldr` pair reads them.
fn load_u64_at(c: &mut Cpu, a: u32) -> u64 {
    let mut v = 0u64;
    for i in 0..8 {
        v |= (c.bus.read8(a.wrapping_add(i)) as u64) << (8 * i);
    }
    v
}

/// Store the 8 bytes of `v` at `a` as an unaligned little-endian `sdl`/`sdr` pair does.
fn store_u64_at(c: &mut Cpu, a: u32, v: u64) {
    for i in 0..8 {
        c.bus.write8(a.wrapping_add(i), (v >> (8 * i)) as u8);
    }
}

/// Call `f` with all eight whole 64-bit argument registers (`a0`..`a3`, `t0`..`t3`).
fn gcall_words(c: &mut Cpu, f: u32, a: [u64; 8]) -> R<u32> {
    Ok(icall(c, f, &Args::whole(&a))?.word())
}

/// `mSpeechInstance` of the speech system at `this`: the array of the two instance pointers.
fn speech_instances(c: &mut Cpu, this: u32) -> u32 {
    read_audio_base(c, this, SPEECH_SYS, |a| a.speech_instance)
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_ret(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- PATH_SetVolumePercent (0x3d5508). --------------------------------------------------------

/// `void PATH_SetVolumePercent(u32 mask, s8 percent)` (0x3d5508): clamp the volume to 0..100
/// (mask -1 also stores the master volume) and give it to every track whose bit is set in
/// `mask`, on every loaded map whose flag nibbles match `mask`. Does nothing before init or
/// while a map is selected; clears the selection when done.
pub fn path_set_volume_percent(c: &mut Cpu, mask: u64, percent: u32) -> R<()> {
    let pct = (percent as u8 as i8) as i32 as i64;
    if c.lbu(PATH_INITED) == 0 {
        return Ok(());
    }
    if rd32(c, PATH_SELECTED) != 0 {
        return Ok(());
    }
    let selected = crate::path_events::call_select_map(c, 0xffff_ffff)?;
    if selected == 0 {
        return Ok(());
    }
    let mut s1 = pct;
    if !(s1 < 101) {
        s1 = 100;
    }
    if !(-1 < s1) {
        s1 = 0;
    }
    let vol = s1 as u32;
    if mask == u64::MAX {
        c.sb(PATH_MASTER_VOLUME, vol as u64);
    }
    for i in 0..4u32 {
        let map = PATH_MAPS.wrapping_add(i.wrapping_mul(PATH_MAP_SIZE));
        if rd32(c, map.wrapping_add(PATH_MAP_LOADED)) == 0 {
            if i + 1 < 4 && event_due(c) {
                deliver_event_here(c, 0x003d_55b8);
            }
            continue;
        }
        let flags = c.lw(map.wrapping_add(PATH_MAP_FLAGS));
        let high = flags & PATH_MASK_HIGH & mask;
        if high == 0 {
            if i + 1 < 4 && event_due(c) {
                deliver_event_here(c, 0x003d_55b8);
            }
            continue;
        }
        let low = (flags & PATH_MASK_GROUP) & mask;
        if low == 0 {
            if i + 1 < 4 && event_due(c) {
                deliver_event_here(c, 0x003d_55b8);
            }
            continue;
        }
        let picked = crate::path_events::call_select_map(c, i)?;
        if picked != 0 {
            let mut cur = rd32(c, PATH_CURRENT_MAP);
            let mut j = 0u32;
            loop {
                let track = rd32(
                    c,
                    cur.wrapping_add(j.wrapping_shl(2))
                        .wrapping_add(PATH_MAP_TRACKS),
                );
                if track != 0 {
                    let bit = (mask as u32) >> (j & 31);
                    if (bit ^ 1) & 1 == 0 {
                        gcall(c, PATH_TRACK_SET_VOLUME, [track, vol])?;
                    }
                }
                j = j.wrapping_add(1);
                let more = (j as i64) < PATH_TRACK_COUNT as i64;
                cur = rd32(c, PATH_CURRENT_MAP);
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x003d_5610);
                }
            }
        }
        if i + 1 < 4 && event_due(c) {
            deliver_event_here(c, 0x003d_55b8);
        }
    }
    c.sw(PATH_CURRENT_MAP, 0);
    c.sw(PATH_SELECTED, 0);
    Ok(())
}

// --- BankMonitor_TimerSet (0x2ad888) / TimerKill (0x2ad940) / FindFreeTimer (0x2adc30). ------

/// `void BankMonitor_TimerSet(BankMonitorTimer* t, int period, sBmKey key, int b, int c, int d,
/// int e, int f)` (0x2ad888): re-arm a monitor timer — reset it, set its period, store the
/// 8-byte key at `+0xc` and the five payload words `+0x18`..`+0x28`, then enable it.
pub fn bankmonitor_timer_set(
    c: &mut Cpu,
    timer: u32,
    period: u32,
    key: u64,
    b: u32,
    cc: u32,
    d: u32,
    e: u32,
    f: u32,
) -> R<()> {
    call_bank_monitor_timer_kill(c, timer)?;
    crate::bankmonitor::call_bank_monitor_timer_set_period(c, timer, period)?;
    // The timer is a `cMonitorInstance` inside the audio system: its key and payload are written
    // through the pointer.
    c.lend_at(&[timer], |c| {
        store_u64_at(c, timer.wrapping_add(0xc), key);
        wr32(c, timer.wrapping_add(0x18), b);
        wr32(c, timer.wrapping_add(0x1c), cc);
        wr32(c, timer.wrapping_add(0x20), d);
        wr32(c, timer.wrapping_add(0x24), e);
        wr32(c, timer.wrapping_add(0x28), f);
    });
    crate::bankmonitor::call_bank_monitor_timer_enable(c, timer)?;
    Ok(())
}

/// `void BankMonitor_TimerKill(BankMonitorTimer* t)` (0x2ad940): disable the timer and set its
/// period words to -1.
pub fn bank_monitor_timer_kill(c: &mut Cpu, timer: u32) -> R<()> {
    crate::bankmonitor::call_bank_monitor_timer_disable(c, timer)?;
    crate::bankmonitor::call_bank_monitor_timer_set_period(c, timer, 0xffff_ffff)?;
    Ok(())
}

/// `s32 BankMonitor_FindFreeTimer(BankMonitor* self, s32 n)` (0x2adc30): the index of the
/// `n`-th free timer among the 48 at `self + 0x98` (stride `0x2c`), or -1.
pub fn bank_monitor_find_free_timer(c: &mut Cpu, self_: u32, n: u32) -> R<u32> {
    let mut ptr = self_.wrapping_add(0x98);
    let mut i = 0u32;
    let mut remaining = n;
    loop {
        let free = crate::bankmonitor::call_bank_monitor_timer_is_free(c, ptr)?;
        if free == 0 {
            i = i.wrapping_add(1);
        } else {
            remaining = remaining.wrapping_sub(1);
            if remaining != 0 {
                i = i.wrapping_add(1);
            } else {
                return Ok(i);
            }
        }
        if (i as i64) < 48 {
            ptr = ptr.wrapping_add(0x2c);
            if event_due(c) {
                deliver_event_here(c, 0x002a_dc50);
            }
            continue;
        }
        return Ok(u32::MAX);
    }
}

// --- Speech_GetLanguageFromSuffix (0x2b03b8). -------------------------------------------------

/// `int Speech_GetLanguageFromSuffix(const char* name)` (0x2b03b8): 1..4 for a name ending in
/// `_eng`, `_frn`, `_grm` or `_spn`, else 0. The check is on the last four characters read
/// from `name + len`, so a short name still reads whatever precedes it.
pub fn speech_get_language_from_suffix(c: &mut Cpu, name: u32) -> R<u32> {
    let len = ssx3_game_lib::memory::call_strlen_a(c, name)?;
    let end = name.wrapping_add(len);
    if c.lb(end.wrapping_sub(4)) != 0x5f {
        return Ok(0);
    }
    let c3 = c.lb(end.wrapping_sub(3));
    if c3 == 0x65 && c.lb(end.wrapping_sub(2)) == 0x6e && c.lb(end.wrapping_sub(1)) == 0x67 {
        return Ok(1);
    }
    if c3 == 0x66 && c.lb(end.wrapping_sub(2)) == 0x72 && c.lb(end.wrapping_sub(1)) == 0x6e {
        return Ok(2);
    }
    if c3 == 0x67 && c.lb(end.wrapping_sub(2)) == 0x72 && c.lb(end.wrapping_sub(1)) == 0x6d {
        return Ok(3);
    }
    if c3 == 0x73 && c.lb(end.wrapping_sub(2)) == 0x70 && c.lb(end.wrapping_sub(1)) == 0x6e {
        return Ok(4);
    }
    Ok(0)
}

/// A word of the message at `msg`: a timer record (`monitor_instance[i]`) of the audio system,
/// handed to its callback by address.
fn msg_word(c: &mut Cpu, msg: u32, offset: u32) -> u32 {
    let at = msg.wrapping_add(offset);
    c.peek_at(&[at], |c| rd32(c, at))
}

// --- SpeechSystem_StreamWaitCallback (0x2b1348). ----------------------------------------------

/// `int SpeechSystem_StreamWaitCallback(SpeechSystem* self, SndMsg* msg)` (0x2b1348): if the
/// entry's stream is past its first state, a playing stream adds a monitor timer for its
/// remaining time and returns 1, otherwise a pending request equal to the message's runs the
/// start callback; the first state always runs the start callback and a different request
/// returns 0.
pub fn speech_system_stream_wait_callback(c: &mut Cpu, self_: u32, msg: u32) -> R<u32> {
    let entry = msg_word(c, msg, STREAM_MSG_ENTRY);
    let array = vbase(c, self_);
    let index = rd32(c, entry.wrapping_add(STREAM_ENTRY_STREAM));
    let state = crate::streamsys::call_stream_array_get_state(c, array, index)?;
    if (state.wrapping_sub(1) as i32) <= 0 {
        return call_speech_system_stream_start_callback(c, self_, msg);
    }
    let array = vbase(c, self_);
    let index = rd32(c, entry.wrapping_add(STREAM_ENTRY_STREAM));
    let playing = crate::streamsys::call_stream_array_is_playing(c, array, index)?;
    if playing == 0 {
        let slot = rd32(c, entry.wrapping_add(STREAM_ENTRY_SLOT));
        let speech = rd32(c, (c.g[GP][0] as u32).wrapping_add(STREAM_GP_SND));
        let instance =
            crate::bankmonitor_2::call_speech_system_get_instance_stream_slot(c, speech, slot)?;
        let array = vbase(c, self_);
        let current =
            crate::streamsys_2::call_stream_array_get_current_request(c, array, instance)?;
        if current != msg_word(c, msg, STREAM_MSG_REQUEST) {
            return Ok(0);
        }
        return call_speech_system_stream_start_callback(c, self_, msg);
    }
    let array = vbase(c, self_);
    let index = rd32(c, entry.wrapping_add(STREAM_ENTRY_STREAM));
    let _ = crate::streamsys::call_stream_array_get_time_remaining(c, array, index)?;
    let time = FpuF32(c.f[0]).to_i32() as u32;
    let speech = rd32(c, (c.g[GP][0] as u32).wrapping_add(STREAM_GP_SND));
    let stream_sys = vbase(c, speech);
    let base = vbase(c, stream_sys);
    let monitor = base.wrapping_add(STREAM_MONITOR_OFFSET);
    let desc = load_u64_at(c, STREAM_DESC_WAIT);
    let request = msg_word(c, msg, STREAM_MSG_REQUEST);
    let timer_id = msg_word(c, msg, STREAM_MSG_SLOT);
    let _ = gcall_words(
        c,
        BANK_MONITOR_ADD_TIMER,
        [
            sx(monitor) as u64,
            sx(time) as u64,
            desc,
            sx(entry) as u64,
            sx(request) as u64,
            sx(timer_id) as u64,
            0,
            0,
        ],
    )?;
    Ok(1)
}

// --- SpeechSystem_ApplyEventContext (0x2b1520). -----------------------------------------------

/// `int SpeechSystem_ApplyEventContext(sBMon* self, int id, int key)` (0x2b1520): find the used
/// entry of the ten whose id and key match; copy its rider's `getPosition`, `isHuman` and
/// `mViewIndex`, its `t` float and `w` word into `slots[id]`, update the current pair and
/// return 1; 0 when no entry matches.
pub fn speech_system_apply_event_context(c: &mut Cpu, self_: u32, id: u64, key: u64) -> R<u32> {
    let slot_off = (id as u32).wrapping_shl(2);
    let mut j = 0u32;
    loop {
        let (used, entry_id, entry_key) = read_audio_base(c, self_, SPEECH_SYS, |a| {
            let r = &a.speech_request[j as usize];
            (r.used, r.instance, r.id)
        });
        let mut matched = false;
        if used != 0 && sx(entry_id as u32) == id && sx(entry_key as u32) == key {
            matched = true;
        }
        if matched {
            let request_object = |c: &mut Cpu| {
                read_audio_base(c, self_, SPEECH_SYS, |a| {
                    a.speech_request[j as usize].object
                })
            };
            let obj = request_object(c);
            let mut v = 0u32;
            let mut u = 0u32;
            let mut z = u32::MAX;
            if obj != 0 {
                let voice = obj.wrapping_add(RIDER_BEING_VPTR);
                let vt = rd32(c, voice);
                let delta = c.lh(vt.wrapping_add(BEING_SLOT_GET_POSITION)) as u32;
                let func = rd32(c, vt.wrapping_add(BEING_SLOT_GET_POSITION + 4));
                let this_ = voice.wrapping_add(delta);
                v = gcall(c, func, [this_])?;
                let obj = request_object(c);
                let voice = obj.wrapping_add(RIDER_BEING_VPTR);
                let vt = rd32(c, voice);
                let delta = c.lh(vt.wrapping_add(BEING_SLOT_IS_HUMAN)) as u32;
                let func = rd32(c, vt.wrapping_add(BEING_SLOT_IS_HUMAN + 4));
                let this_ = voice.wrapping_add(delta);
                u = gcall(c, func, [this_])?;
                let obj = request_object(c);
                z = read_rider(c, obj, |r| r.view_index) as u32;
            }
            let slots = speech_instances(c, self_);
            let slot = rd32(c, slots.wrapping_add(slot_off));
            wr32(c, slot.wrapping_add(SLOT_V05), v);
            let slots = speech_instances(c, self_);
            let slot = rd32(c, slots.wrapping_add(slot_off));
            wr32(c, slot.wrapping_add(SLOT_V08), u);
            let slots = speech_instances(c, self_);
            let slot = rd32(c, slots.wrapping_add(slot_off));
            wr32(c, slot.wrapping_add(SLOT_Z), z);
            let slots = speech_instances(c, self_);
            let t_bits = read_audio_base(c, self_, SPEECH_SYS, |a| {
                a.speech_request[j as usize].radius.to_bits()
            });
            let slot = rd32(c, slots.wrapping_add(slot_off));
            wr32(c, slot.wrapping_add(SLOT_RADIUS), t_bits);
            let slots = speech_instances(c, self_);
            let w = read_audio_base(c, self_, SPEECH_SYS, |a| {
                a.speech_request[j as usize].user_info
            }) as u32;
            let slot = rd32(c, slots.wrapping_add(slot_off));
            wr32(c, slot.wrapping_add(SLOT_W), w);
            let k = read_audio_base(c, self_, SPEECH_SYS, |a| {
                a.speech_request[j as usize].callback
            });
            with_audio_base(c, self_, SPEECH_SYS, |a| {
                if k == 0 {
                    a.speech_callback = 0;
                    a.speech_callback_instance = -1;
                } else {
                    a.speech_callback_instance = id as i32;
                    a.speech_callback = k;
                }
            });
            return Ok(1);
        }
        j = j.wrapping_add(1);
        if (j as i64) < 10 {
            if event_due(c) {
                deliver_event_here(c, 0x002b_1558);
            }
            continue;
        }
        return Ok(0);
    }
}

// --- SpeechSystem_IsInstanceReady (0x2b0e28). -------------------------------------------------

/// `bool SpeechSystem_IsInstanceReady(SpeechSystem* self, int i)` (0x2b0e28): false when
/// instance `i` is null, else `SpeechInstance_IsStreamReady(instance)`.
pub fn speech_system_is_instance_ready(c: &mut Cpu, self_: u32, i: u32) -> R<u32> {
    let instances = speech_instances(c, self_);
    let slot = instances.wrapping_add(i.wrapping_shl(2));
    let inst = rd32(c, slot);
    if inst == 0 {
        return Ok(0);
    }
    crate::bankmonitor_3::call_speech_instance_is_stream_ready(c, inst)
}

// --- SpeechSystem_OnSpchEvent (0x2b0f48). ----------------------------------------------------

/// `int SpeechSystem_OnSpchEvent(SpeechSystem* self, SpeechEvent* ev)` (0x2b0f48): give the
/// event to the first of the two speech instances that plays it; a non-negative answer from
/// the active instance (`self + 0x10`) also runs the callback (`self + 0xc`) with the answer.
/// -1 when neither plays it.
pub fn speech_system_on_spch_event(c: &mut Cpu, self_: u32, ev: u32) -> R<u32> {
    let mut i = 0u32;
    let mut instances = speech_instances(c, self_);
    loop {
        let inst = rd32(c, instances.wrapping_add(i.wrapping_shl(2)));
        if inst != 0 {
            let res = crate::bankmonitor_4::call_speech_instance_play_event(c, inst, ev)?;
            if (res as i32) >= 0 {
                if read_audio_base(c, self_, SPEECH_SYS, |a| a.speech_callback_instance) as u32 != i
                {
                    return Ok(res);
                }
                let callback = read_audio_base(c, self_, SPEECH_SYS, |a| a.speech_callback);
                gcall(c, callback, [res])?;
                return Ok(res);
            }
        }
        i = i.wrapping_add(1);
        if (i as i64) < 2 {
            instances = speech_instances(c, self_);
            if event_due(c) {
                deliver_event_here(c, 0x002b_0f70);
            }
            continue;
        }
        return Ok(u32::MAX);
    }
}

// --- SpeechSystem_SpchEventCallback (0x2af8a8). -----------------------------------------------

/// `int SpeechSystem_SpchEventCallback(SpchEvent* ev)` (0x2af8a8): -1 while `gp + 0x6cc` is
/// set, otherwise `SpeechSystem_OnSpchEvent(gp + 0x6c4, ev)`.
pub fn speech_system_spch_event_callback(c: &mut Cpu, ev: u32) -> R<u32> {
    let gp = c.g[GP][0] as u32;
    if rd32(c, gp.wrapping_add(STREAM_GP_SPCH_BLOCKED)) != 0 {
        return Ok(u32::MAX);
    }
    let system = rd32(c, gp.wrapping_add(STREAM_GP_SND));
    call_speech_system_on_spch_event(c, system, ev)
}

// --- SpeechSystem_ClearPrebuffer (0x2b1248). -------------------------------------------------

/// `void SpeechSystem_ClearPrebuffer(SpeechSystem* self, void* stream)` (0x2b1248): run the
/// clear-prebuffer callback with `a0 = *self` and the caller's `a1` (the stream) passed on.
pub fn speech_system_clear_prebuffer(c: &mut Cpu, self_: u32, stream: u32) -> R<()> {
    let system = vbase(c, self_);
    crate::streamsys_2::call_speech_system_clear_prebuffer_callback(c, system, stream)?;
    Ok(())
}

// --- SpeechSystem_StreamStartCallback (0x2b1268). --------------------------------------------

/// `int SpeechSystem_StreamStartCallback(SpeechSystem* s, StreamMsg* m)` (0x2b1268): when the
/// message's request is no longer the stream's current request, add a 200-tick monitor timer
/// and return 1; otherwise, with a stream slot, call the system's volume method (vtable slot 3)
/// for a scale pointer and store it on the entry, then clear the prebuffer and return its
/// result.
pub fn speech_system_stream_start_callback(c: &mut Cpu, self_: u32, msg: u32) -> R<u32> {
    let entry = msg_word(c, msg, STREAM_MSG_ENTRY);
    let speech = rd32(c, (c.g[GP][0] as u32).wrapping_add(STREAM_GP_SND));
    let stream_slot = rd32(c, entry.wrapping_add(STREAM_ENTRY_SLOT));
    let instance =
        crate::bankmonitor_2::call_speech_system_get_instance_stream_slot(c, speech, stream_slot)?;
    let array = vbase(c, self_);
    let current = crate::streamsys_2::call_stream_array_get_current_request(c, array, instance)?;
    let request = msg_word(c, msg, STREAM_MSG_REQUEST);
    let slot = msg_word(c, msg, STREAM_MSG_SLOT);
    if current != request {
        let speech = rd32(c, (c.g[GP][0] as u32).wrapping_add(STREAM_GP_SND));
        let stream_sys = vbase(c, speech);
        let base = vbase(c, stream_sys);
        let monitor = base.wrapping_add(STREAM_MONITOR_OFFSET);
        let desc = load_u64_at(c, STREAM_DESC_START);
        let entry = msg_word(c, msg, STREAM_MSG_ENTRY);
        let request = msg_word(c, msg, STREAM_MSG_REQUEST);
        let slot = msg_word(c, msg, STREAM_MSG_SLOT);
        let _ = gcall_words(
            c,
            BANK_MONITOR_ADD_TIMER,
            [
                sx(monitor) as u64,
                sx(200) as u64,
                desc,
                sx(entry) as u64,
                sx(request) as u64,
                sx(slot) as u64,
                0,
                0,
            ],
        )?;
        return Ok(1);
    }
    if slot != u32::MAX {
        let vt = rd32(c, self_.wrapping_add(SPEECH_VTABLE));
        let delta = c.lh(vt.wrapping_add(0x18)) as u32;
        let func = rd32(c, vt.wrapping_add(0x1c));
        let a1 = rd32(c, entry.wrapping_add(STREAM_ENTRY_SLOT));
        let a3 = rd32(c, entry.wrapping_add(STREAM_ENTRY_USER));
        let this_ = self_.wrapping_add(delta);
        let scale = gcall(c, func, [this_, a1, slot, a3])?;
        if scale != 0 {
            let array = vbase(c, self_);
            let stream = rd32(c, entry.wrapping_add(STREAM_ENTRY_STREAM));
            crate::streamsys::call_stream_array_set_volume_scale_ptr(c, array, stream, scale)?;
        }
    }
    let result = call_speech_system_clear_prebuffer(c, self_, msg)?;
    Ok(result)
}

// --- Adapters. -------------------------------------------------------------------------------

fn a_path_set_volume_percent(c: &mut Cpu) {
    adapt(c, e_path_set_volume_percent)
}

fn e_path_set_volume_percent(c: &mut Cpu, a: &Args) -> Done {
    path_set_volume_percent(c, a.d(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_bankmonitor_timer_set(c: &mut Cpu) {
    adapt(c, e_bankmonitor_timer_set)
}

fn e_bankmonitor_timer_set(c: &mut Cpu, a: &Args) -> Done {
    let timer = a.w(0);
    let period = a.w(1);
    let key = a.d(2);
    let b = a.w(3);
    let cc = a.w(4);
    let d = a.w(5);
    let e = a.w(6);
    let f = a.w(7);
    bankmonitor_timer_set(c, timer, period, key, b, cc, d, e, f)?;
    Ok(Out::VOID)
}

fn a_bank_monitor_find_free_timer(c: &mut Cpu) {
    adapt(c, e_bank_monitor_find_free_timer)
}

fn e_bank_monitor_find_free_timer(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(bank_monitor_find_free_timer(c, a.w(0), a.w(1))?))
}

fn a_speech_get_language_from_suffix(c: &mut Cpu) {
    adapt(c, e_speech_get_language_from_suffix)
}

fn e_speech_get_language_from_suffix(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(speech_get_language_from_suffix(c, a.w(0))?))
}

fn a_speech_system_stream_wait_callback(c: &mut Cpu) {
    adapt(c, e_speech_system_stream_wait_callback)
}

fn e_speech_system_stream_wait_callback(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(speech_system_stream_wait_callback(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_speech_system_apply_event_context(c: &mut Cpu) {
    adapt(c, e_speech_system_apply_event_context)
}

fn e_speech_system_apply_event_context(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(speech_system_apply_event_context(
        c,
        a.w(0),
        a.d(1),
        a.d(2),
    )?))
}

fn a_bank_monitor_timer_kill(c: &mut Cpu) {
    adapt(c, e_bank_monitor_timer_kill)
}

fn e_bank_monitor_timer_kill(c: &mut Cpu, a: &Args) -> Done {
    bank_monitor_timer_kill(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_speech_system_is_instance_ready(c: &mut Cpu) {
    adapt(c, e_speech_system_is_instance_ready)
}

fn e_speech_system_is_instance_ready(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(speech_system_is_instance_ready(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_speech_system_on_spch_event(c: &mut Cpu) {
    adapt(c, e_speech_system_on_spch_event)
}

fn e_speech_system_on_spch_event(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(speech_system_on_spch_event(c, a.w(0), a.w(1))?))
}

fn a_speech_system_spch_event_callback(c: &mut Cpu) {
    adapt(c, e_speech_system_spch_event_callback)
}

fn e_speech_system_spch_event_callback(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(speech_system_spch_event_callback(c, a.w(0))?))
}

fn a_speech_system_clear_prebuffer(c: &mut Cpu) {
    adapt(c, e_speech_system_clear_prebuffer)
}

fn e_speech_system_clear_prebuffer(c: &mut Cpu, a: &Args) -> Done {
    speech_system_clear_prebuffer(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_speech_system_stream_start_callback(c: &mut Cpu) {
    adapt(c, e_speech_system_stream_start_callback)
}

fn e_speech_system_stream_start_callback(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(speech_system_stream_start_callback(
        c,
        a.w(0),
        a.w(1),
    )?))
}

/// The replacements of this unit: (address, adapter, name).
/// BankMonitor_TimerKill called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_monitor_timer_kill(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ad940;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_monitor_timer_kill)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = bank_monitor_timer_kill(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SpeechSystem_IsInstanceReady called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_speech_system_is_instance_ready(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b0e28;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_speech_system_is_instance_ready)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = speech_system_is_instance_ready(c, x0, x1);
        done_ret(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SpeechSystem_OnSpchEvent called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_speech_system_on_spch_event(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b0f48;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_speech_system_on_spch_event)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = speech_system_on_spch_event(c, x0, x1);
        done_ret(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SpeechSystem_ClearPrebuffer called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_speech_system_clear_prebuffer(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b1248;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_speech_system_clear_prebuffer)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = speech_system_clear_prebuffer(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SpeechSystem_StreamStartCallback called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_speech_system_stream_start_callback(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002b1268;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_speech_system_stream_start_callback)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = speech_system_stream_start_callback(c, x0, x1);
        done_ret(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PATH_SetVolumePercent called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_set_volume_percent(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d5508;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_set_volume_percent)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [ssx3_ee_rt::cpu::sx(x0), x1 as u64, 0, 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = path_set_volume_percent(c, ssx3_ee_rt::cpu::sx(x0), x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x003d_5508,
        a_path_set_volume_percent,
        "PATH_SetVolumePercent",
    ),
    (0x002a_d888, a_bankmonitor_timer_set, "BankMonitor_TimerSet"),
    (
        0x002a_dc30,
        a_bank_monitor_find_free_timer,
        "BankMonitor_FindFreeTimer",
    ),
    (
        0x002b_03b8,
        a_speech_get_language_from_suffix,
        "Speech_GetLanguageFromSuffix",
    ),
    (
        0x002b_1348,
        a_speech_system_stream_wait_callback,
        "SpeechSystem_StreamWaitCallback",
    ),
    (
        0x002b_1520,
        a_speech_system_apply_event_context,
        "SpeechSystem_ApplyEventContext",
    ),
    (
        0x002a_d940,
        a_bank_monitor_timer_kill,
        "BankMonitor_TimerKill",
    ),
    (
        0x002b_0e28,
        a_speech_system_is_instance_ready,
        "SpeechSystem_IsInstanceReady",
    ),
    (
        0x002b_0f48,
        a_speech_system_on_spch_event,
        "SpeechSystem_OnSpchEvent",
    ),
    (
        0x002a_f8a8,
        a_speech_system_spch_event_callback,
        "SpeechSystem_SpchEventCallback",
    ),
    (
        0x002b_1248,
        a_speech_system_clear_prebuffer,
        "SpeechSystem_ClearPrebuffer",
    ),
    (
        0x002b_1268,
        a_speech_system_stream_start_callback,
        "SpeechSystem_StreamStartCallback",
    ),
];

// ---------------------------------------------------------------------------
// Tests: each function against its generated twin through `fakes::boundary_mapped`.
// The fakes are gated by `GATE` and hooked into the callees' override slots; their answers sit
// in the fixture area, and the eight-argument AddTimer call journals its registers into RAM.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;

    const GATE: u32 = DATA + 0x21d0;
    const MAGIC: u32 = 0x5e20_000e;

    const FIX: u32 = DATA + 0x1_0000;
    const RESULT: u32 = FIX;
    const J_ADD_TIMER: u32 = FIX + 0x40;
    const S_SELECT: u32 = FIX + 0x100;
    const S_PLAY: u32 = FIX + 0x150;
    const ANS_STATE: u32 = FIX + 0x1a0;
    const ANS_PLAYING: u32 = FIX + 0x1a4;
    const ANS_TIME_BITS: u32 = FIX + 0x1a8;
    const ANS_INSTANCE_SLOT: u32 = FIX + 0x1ac;
    const ANS_CURRENT: u32 = FIX + 0x1b0;
    const ANS_START_CB: u32 = FIX + 0x1b4;
    const ANS_VOLUME: u32 = FIX + 0x1b8;
    const ANS_CLEAR_CB: u32 = FIX + 0x1bc;
    const ANS_STREAM_READY: u32 = FIX + 0x1c0;
    const ANS_ON_SPCH: u32 = FIX + 0x1c4;
    const ANS_ADD_TIMER: u32 = FIX + 0x1c8;

    const SELF_A: u32 = FIX + 0x1000;
    const MSG: u32 = FIX + 0x1100;
    const ENTRY: u32 = FIX + 0x1200;
    const SELF_B: u32 = FIX + 0x2000;
    const INSTANCES: u32 = FIX + 0x2100;
    const EV: u32 = FIX + 0x2200;
    const P_CHAIN: u32 = FIX + 0x3300;
    const Q_CHAIN: u32 = FIX + 0x3310;
    const BASE_CHAIN: u32 = FIX + 0x3320;
    const VT: u32 = FIX + 0x3500;
    const STRING: u32 = FIX + 0x3600;
    const SELF_AE: u32 = FIX + 0x6000;
    const TIMER_REC: u32 = FIX + 0x6000;
    const TIMERS_SELF: u32 = FIX + 0x6000;
    const SLOTS_ARR: u32 = FIX + 0x5000;
    const SLOTS_OBJS: u32 = DATA + 0x2_0000;
    const RIDER: u32 = DATA + 0x2_4000;
    const VT_RIDER: u32 = DATA + 0x2_8000;

    fn ret_v(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn script(c: &mut Cpu, base: u32, vals: &[u32]) {
        c.bus.write32(base, 0);
        let last = vals.last().copied().unwrap_or(0);
        for i in 0..16u32 {
            let v = vals.get(i as usize).copied().unwrap_or(last);
            c.bus.write32(base + 8 + 4 * i, v);
        }
    }

    fn next_script(c: &mut Cpu, base: u32) -> u32 {
        let n = c.bus.read32(base);
        c.bus.write32(base, n + 1);
        c.bus.read32(base + 8 + 4 * (n & 15))
    }

    macro_rules! gated {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:block)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(
                    hook(
                        ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                        $name);
                )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated! {
        fake_select_player s14 OVERRIDE_003D5450 f_003d5450__generated |c| {
            let v = next_script(c, S_SELECT);
            ret_v(c, v);
        }
        fake_track_volume s14 OVERRIDE_003D62C8 f_003d62c8__generated |c| {
            ret_v(c, 0);
        }
        fake_get_state s08 OVERRIDE_002AAE08 f_002aae08__generated |c| {
            let v = c.bus.read32(ANS_STATE);
            ret_v(c, v);
        }
        fake_is_playing s08 OVERRIDE_002AB028 f_002ab028__generated |c| {
            let v = c.bus.read32(ANS_PLAYING);
            ret_v(c, v);
        }
        fake_time_remaining s08 OVERRIDE_002AAE78 f_002aae78__generated |c| {
            let bits = c.bus.read32(ANS_TIME_BITS);
            c.f[0] = bits;
            ret_v(c, 0);
        }
        fake_instance_slot s08 OVERRIDE_002B1220 f_002b1220__generated |c| {
            let v = c.bus.read32(ANS_INSTANCE_SLOT);
            ret_v(c, v);
        }
        fake_current_request s08 OVERRIDE_002AB150 f_002ab150__generated |c| {
            let v = c.bus.read32(ANS_CURRENT);
            ret_v(c, v);
        }
        fake_add_timer s08 OVERRIDE_002ADCA0 f_002adca0__generated |c| {
            for (i, r) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
                c.bus.write64(J_ADD_TIMER + 8 * i as u32, c.g[r][0]);
            }
            let v = c.bus.read32(ANS_ADD_TIMER);
            ret_v(c, v);
        }
        fake_stream_start s08 OVERRIDE_002B1268 f_002b1268__generated |c| {
            let v = c.bus.read32(ANS_START_CB);
            ret_v(c, v);
        }
        fake_volume s08 OVERRIDE_002BACF8 f_002bacf8__generated |c| {
            let v = c.bus.read32(ANS_VOLUME);
            ret_v(c, v);
        }
        fake_volume_scale s08 OVERRIDE_002AB0D0 f_002ab0d0__generated |c| {
            ret_v(c, 0);
        }
        fake_clear_callback s08 OVERRIDE_002AB1A0 f_002ab1a0__generated |c| {
            let v = c.bus.read32(ANS_CLEAR_CB);
            ret_v(c, v);
        }
        fake_stream_ready s08 OVERRIDE_002B0290 f_002b0290__generated |c| {
            let v = c.bus.read32(ANS_STREAM_READY);
            ret_v(c, v);
        }
        fake_play_event s08 OVERRIDE_002B04D8 f_002b04d8__generated |c| {
            let v = next_script(c, S_PLAY);
            ret_v(c, v);
        }
        fake_on_spch s08 OVERRIDE_002B0F48 f_002b0f48__generated |c| {
            let v = c.bus.read32(ANS_ON_SPCH);
            ret_v(c, v);
        }
    }

    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                arm(c);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    macro_rules! wrapped {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RESULT, v);
            }
        };
    }

    // Branches: INITED=0; SELECTED!=0; first SelectPlayer 0/1; clamp >100 / <0 / in range;
    // mask -1 (64-bit) and 32-bit -1, other masks; per map not loaded, flag high nibble
    // mismatch, group nibble mismatch, select 0, select 1; inner loop over 24 tracks with null
    // slots, set bits (track call) and clear bits.
    #[test]
    fn path_set_volume_percent_boundary() {
        run(
            a_path_set_volume_percent,
            0x003d_5508,
            300,
            &|c, r, seed| {
                c.pc = 0x003d_5508;
                c.bus
                    .write8(PATH_INITED, if seed % 11 == 0 { 0 } else { 1 });
                c.bus.write32(
                    PATH_SELECTED,
                    if seed % 13 == 1 { r.next_u32() | 1 } else { 0 },
                );
                let cur_map = (seed % 4) as u32;
                c.bus.write32(
                    PATH_CURRENT_MAP,
                    PATH_MAPS + PATH_MAP_SIZE.wrapping_mul(cur_map),
                );
                c.bus.write8(PATH_MASTER_VOLUME, r.next_u32() as u8);
                let mask = match seed % 8 {
                    0 => u64::MAX,
                    1 => 0x0000_0000_ffff_ffff,
                    2 => 0x0f00_0000,
                    3 => 0xf000_0000,
                    4 => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
                    5 => r.next_u32() as u64,
                    6 => 0,
                    _ => 0xffff_ffff_0000_0000,
                };
                for i in 0..4u32 {
                    let map = PATH_MAPS + PATH_MAP_SIZE.wrapping_mul(i);
                    let loaded = if (seed + i * 3) % 5 == 0 { 0 } else { 1 };
                    c.bus.write32(map + PATH_MAP_LOADED, loaded);
                    let flags = match (seed + i) % 8 {
                        0 => 0,
                        1 => 0x0f00_0000,
                        2 => 0xf000_0000,
                        3 => 0xff00_0000,
                        4 => mask as u32,
                        5 => (mask as u32 & 0xff00_0000) | 1,
                        6 => (mask as u32) & 0x0f00_0000,
                        _ => r.next_u32(),
                    };
                    c.bus.write32(map + PATH_MAP_FLAGS, flags);
                    for j in 0..PATH_TRACK_COUNT {
                        let track = if r.next_u32() % 3 == 0 {
                            0
                        } else {
                            FIX + 0x2_0000 + 0x10 * ((i * 24 + j) % 400)
                        };
                        c.bus.write32(map + PATH_MAP_TRACKS + 4 * j, track);
                    }
                }
                let mut vals = [0u32; 16];
                vals[0] = if seed % 17 == 0 { 0 } else { 1 };
                for k in 1..16 {
                    vals[k] = if (seed as usize + k * 3) % 7 == 0 {
                        0
                    } else {
                        1
                    };
                }
                script(c, S_SELECT, &vals);
                c.g[A0][0] = mask;
                c.g[A1][0] = match seed % 5 {
                    0 => sx(0x80),
                    1 => sx(0x7f),
                    2 => sx(100),
                    3 => 0,
                    _ => r.next_u32() as u64,
                };
            },
        );
    }

    // Straight-line timer create: kill (which calls disable and set-period(-1)), set period,
    // unaligned 8-byte key copy at +0xc, five payload words, enable.
    #[test]
    fn bankmonitor_timer_set_boundary() {
        run(a_bankmonitor_timer_set, 0x002a_d888, 80, &|c, r, seed| {
            c.pc = 0x002a_d888;
            let timer = TIMER_REC;
            fill(c, r, timer, 0x30);
            c.g[A0][0] = sx(timer);
            c.g[A1][0] = sx(match seed % 5 {
                0 => 0,
                1 => 0xffff_ffff,
                2 => r.next_u32() % 5000,
                _ => r.next_u32(),
            });
            c.g[A2][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            c.g[A3][0] = sx(r.next_u32());
            c.g[T0][0] = sx(r.next_u32());
            c.g[T1][0] = sx(r.next_u32());
            c.g[T2][0] = sx(r.next_u32());
            c.g[T3][0] = sx(r.next_u32());
        });
    }

    // Branches: timer is free / not free; the n-th free found before the end (n=1,2,3,47) or
    // not found (n=0, 48, 200, no free timers -> -1); the 48-iteration loop bound.
    #[test]
    fn bank_monitor_find_free_timer_boundary() {
        wrapped!(new_free, a_bank_monitor_find_free_timer);
        run(new_free, 0x002a_dc30, 160, &|c, r, seed| {
            c.pc = 0x002a_dc30;
            let self_ = TIMERS_SELF;
            fill(c, r, self_, 0x240);
            let none_free = seed % 8 == 0;
            for i in 0..48u32 {
                let t = self_ + 0x98 + 0x2c * i;
                let free = !none_free && (i + seed) % (2 + (seed % 4)) == 0;
                let v = if free {
                    0xffff_ffff
                } else {
                    (r.next_u32() & 0x7fff_fffe) | 1
                };
                c.bus.write32(t + 4, v);
            }
            let n = match seed % 6 {
                0 => 0,
                1 => 1 + seed % 3,
                2 => 48,
                3 => 200,
                4 => 47,
                _ => r.next_u32() % 4,
            };
            c.g[A0][0] = sx(self_);
            c.g[A1][0] = sx(n);
        });
    }

    // Branches: name longer/shorter than 4 (reads before `name`), suffix `_eng`, `_frn`,
    // `_grm`, `_spn`, unknown suffix, matching prefix nibble then mismatch at each position
    // (`enx`, `frm`), and no underscore.
    #[test]
    fn speech_get_language_from_suffix_boundary() {
        wrapped!(new_lang, a_speech_get_language_from_suffix);
        run(new_lang, 0x002b_03b8, 120, &|c, r, seed| {
            c.pc = 0x002b_03b8;
            fill(c, r, STRING - 0x40, 0x60);
            if seed % 9 == 8 {
                c.bus.write8(STRING - 1, b'_');
                for (i, b) in b"eng\0".iter().enumerate() {
                    c.bus.write8(STRING + i as u32, *b);
                }
            } else {
                let suffix: &[u8] = match seed % 8 {
                    0 => &b"eng"[..],
                    1 => &b"frn"[..],
                    2 => &b"grm"[..],
                    3 => &b"spn"[..],
                    4 => &b"xyz"[..],
                    5 => &b""[..],
                    6 => &b"enx"[..],
                    _ => &b"frm"[..],
                };
                let mut p = STRING;
                for _ in 0..((seed / 8) % 4) {
                    c.bus.write8(p, b'a' + (r.next_u32() % 26) as u8);
                    p += 1;
                }
                if seed % 2 == 0 {
                    c.bus.write8(p, b'_');
                    p += 1;
                }
                for (i, b) in suffix.iter().enumerate() {
                    c.bus.write8(p + i as u32, *b);
                }
                c.bus.write8(p + suffix.len() as u32, 0);
            }
            c.g[A0][0] = sx(STRING);
        });
    }

    // Branches: stream state 0/1/2+/negative (first state); past it, playing -> monitor timer
    // with the remaining float (positive, negative, zero, infinity bits) and the 8-argument
    // call; not playing -> current request equal (start callback) or different (0).
    #[test]
    fn speech_system_stream_wait_callback_boundary() {
        wrapped!(new_wait, a_speech_system_stream_wait_callback);
        run(new_wait, 0x002b_1348, 160, &|c, r, seed| {
            c.pc = 0x002b_1348;
            c.bus.write32(GAME_GP + STREAM_GP_SND, P_CHAIN);
            c.bus.write32(P_CHAIN, Q_CHAIN);
            c.bus.write32(Q_CHAIN, BASE_CHAIN);
            let self_ = SELF_A;
            let msg = MSG;
            let entry = ENTRY;
            c.bus.write32(self_, FIX + 0x2800);
            let request = r.next_u32();
            c.bus.write32(msg + STREAM_MSG_ENTRY, entry);
            c.bus.write32(msg + STREAM_MSG_REQUEST, request);
            c.bus.write32(msg + STREAM_MSG_SLOT, r.next_u32());
            c.bus.write32(entry + STREAM_ENTRY_SLOT, r.next_u32() % 4);
            c.bus.write32(entry + STREAM_ENTRY_STREAM, r.next_u32() % 8);
            let state = match seed % 4 {
                0 => 0,
                1 => 1,
                2 => 2 + (r.next_u32() % 3),
                _ => 0xffff_ffff,
            };
            c.bus.write32(ANS_STATE, state);
            c.bus.write32(ANS_PLAYING, (seed % 2) as u32);
            let bits = match seed % 8 {
                0 => 0,
                1 => 0x42f0_0000,
                2 => 0xbf80_0000,
                3 => 0x3f80_0000,
                4 => 0x7f80_0000,
                5 => 0x0000_0001,
                6 => 0xc2f0_0000,
                _ => r.edge_f32(),
            };
            c.bus.write32(ANS_TIME_BITS, bits);
            c.bus.write32(ANS_INSTANCE_SLOT, r.next_u32() % 4);
            c.bus.write32(
                ANS_CURRENT,
                if seed % 3 == 0 { request } else { request ^ 1 },
            );
            c.bus.write32(ANS_START_CB, r.next_u32());
            c.bus.write32(ANS_ADD_TIMER, 0);
            let desc = match seed % 4 {
                0 => 0x002b_1268_ffff_5560,
                1 => 0xffff_5560_0000_0000,
                _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
            };
            store_u64_at(c, STREAM_DESC_WAIT, desc);
            // About half the seeds: the three vbase words of the chain are typed objects.
            if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
                ssx3_game_base::vbase::adopt_vbases(c, 0, &[SELF_A, P_CHAIN, Q_CHAIN]);
            }
            c.g[A0][0] = sx(self_);
            c.g[A1][0] = sx(msg);
        });
    }

    // Branches: current request equal / different; different path AddTimer with the 64-bit
    // descriptor, request and slot lanes; equal path slot -1, slot present with volume method
    // returning 0 or a scale pointer (SetVolumeScalePtr), then ClearPrebuffer and its result;
    // null object entry, object present with position/isHuman leaves and mViewIndex; k=0 and
    // nonzero; matched at each table position and no match; 64-bit id/key high words.
    #[test]
    fn speech_system_apply_event_context_boundary() {
        wrapped!(new_apply, a_speech_system_apply_event_context);
        run(new_apply, 0x002b_1520, 260, &|c, r, seed| {
            c.pc = 0x002b_1520;
            let self_ = SELF_AE;
            c.bus.write32(self_ + SPEECH_INSTANCES, SLOTS_ARR);
            for i in 0..4u32 {
                c.bus.write32(SLOTS_ARR + 4 * i, SLOTS_OBJS + 0x1000 * i);
            }
            let id32 = r.next_u32() % 4;
            let key32 = r.next_u32();
            let match_pos = seed % 11; // 10 = no match
            for j in 0..10u32 {
                let e = self_ + j * 0x20;
                fill(c, r, e + ENTRY_USED, 8);
                let (used, eid, ekey) = if j == match_pos {
                    (1, id32, key32)
                } else {
                    match (j + seed) % 4 {
                        0 => (0, id32, key32),
                        1 => (1, id32.wrapping_add(1), key32),
                        2 => (1, id32, key32.wrapping_add(1)),
                        _ => (1, id32 ^ 1, key32 ^ 1),
                    }
                };
                c.bus.write32(e + ENTRY_USED, used);
                c.bus.write32(e + ENTRY_ID, eid);
                c.bus.write32(e + ENTRY_KEY, ekey);
                let obj = if j == match_pos && seed % 2 == 1 {
                    fill(c, r, RIDER, 0x800);
                    c.bus.write32(RIDER + RIDER_BEING_VPTR, VT_RIDER);
                    let d1 = (((r.next_u32() % 0x40) as i32) - 0x20) & !3;
                    let d2 = (((r.next_u32() % 0x40) as i32) - 0x20) & !3;
                    c.bus.write16(VT_RIDER + BEING_SLOT_GET_POSITION, d1 as u16);
                    c.bus
                        .write32(VT_RIDER + BEING_SLOT_GET_POSITION + 4, 0x0014_08f0);
                    c.bus.write16(VT_RIDER + BEING_SLOT_IS_HUMAN, d2 as u16);
                    c.bus
                        .write32(VT_RIDER + BEING_SLOT_IS_HUMAN + 4, 0x0014_0bc0);
                    RIDER
                } else if j == match_pos {
                    0
                } else {
                    r.next_u32() % 2 * RIDER
                };
                c.bus.write32(e + ENTRY_OBJ, obj);
                c.bus.write32(e + ENTRY_W, r.next_u32());
                c.bus.write32(e + ENTRY_T, r.edge_f32());
                c.bus.write32(
                    e + ENTRY_K,
                    if j == match_pos && seed % 3 == 0 {
                        0
                    } else {
                        r.next_u32() | 1
                    },
                );
            }
            let mut id64 = sx(id32);
            let mut key64 = sx(key32);
            if seed % 13 == 2 {
                id64 |= 1u64 << 32;
            }
            if seed % 17 == 3 {
                key64 |= 1u64 << 32;
            }
            c.g[A0][0] = sx(self_);
            c.g[A1][0] = id64;
            c.g[A2][0] = key64;
        });
    }

    // Branches: stream id/instance lookup and current request equal or different; different
    // path AddTimer with the 64-bit descriptor, 200 period and request/slot lanes; equal path
    // slot -1, slot present with volume method returning 0 or a scale pointer (SetVolumeScalePtr
    // with the entry's stream index) and ClearPrebuffer's answer returned.
    #[test]
    fn speech_system_stream_start_callback_boundary() {
        wrapped!(new_start, a_speech_system_stream_start_callback);
        run(new_start, 0x002b_1268, 200, &|c, r, seed| {
            c.pc = 0x002b_1268;
            let self_ = SELF_A;
            let msg = MSG;
            let entry = ENTRY;
            let vt = VT;
            c.bus.write32(GAME_GP + STREAM_GP_SND, P_CHAIN);
            c.bus.write32(P_CHAIN, Q_CHAIN);
            c.bus.write32(Q_CHAIN, BASE_CHAIN);
            fill(c, r, self_, 0x80);
            c.bus.write32(self_ + SPEECH_VTABLE, vt);
            let delta = (((r.next_u32() % 0x40) as i32) - 0x20) & !3;
            c.bus.write16(vt + 0x18, delta as u16);
            c.bus.write32(vt + 0x1c, 0x002b_acf8);
            fill(c, r, entry, 4);
            c.bus.write32(entry + STREAM_ENTRY_STREAM, r.next_u32() % 8);
            c.bus.write32(entry + STREAM_ENTRY_USER, r.next_u32());
            let request = r.next_u32();
            let slot = if seed % 4 == 0 {
                0xffff_ffff
            } else {
                r.next_u32() % 4
            };
            c.bus.write32(msg + STREAM_MSG_ENTRY, entry);
            c.bus.write32(msg + STREAM_MSG_REQUEST, request);
            c.bus.write32(msg + STREAM_MSG_SLOT, slot);
            c.bus.write32(ANS_INSTANCE_SLOT, r.next_u32());
            c.bus.write32(
                ANS_CURRENT,
                if seed % 5 == 0 { request ^ 1 } else { request },
            );
            c.bus.write32(
                ANS_VOLUME,
                match seed % 4 {
                    0 => 0,
                    1 => 0x0020_0000 | (r.next_u32() & 0xffff),
                    2 => 0x8000_0000,
                    _ => r.next_u32(),
                },
            );
            c.bus.write32(ANS_CLEAR_CB, r.next_u32());
            c.bus.write32(ANS_ADD_TIMER, 0);
            let desc = match seed % 3 {
                0 => 0x002b_1348_ffff_5560,
                _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
            };
            store_u64_at(c, STREAM_DESC_START, desc);
            // About half the seeds: the three vbase words of the chain are typed objects.
            if seed.wrapping_mul(0x9e37_79b9) >> 31 == 1 {
                ssx3_game_base::vbase::adopt_vbases(c, 0, &[SELF_A, P_CHAIN, Q_CHAIN]);
            }
            c.g[A0][0] = sx(self_);
            c.g[A1][0] = sx(msg);
        });
    }

    // Straight-line timer kill: disable then set period -1.
    #[test]
    fn bank_monitor_timer_kill_boundary() {
        run(
            a_bank_monitor_timer_kill,
            0x002a_d940,
            50,
            &|c, r, _seed| {
                c.pc = 0x002a_d940;
                let timer = TIMER_REC;
                fill(c, r, timer, 4);
                c.g[A0][0] = sx(timer);
            },
        );
    }

    // Branches: instance slot null (0) or present (callee fault value 0, 1, 5, -1); shifted
    // index including 0x40000000 wrapping to slot 0.
    #[test]
    fn speech_system_is_instance_ready_boundary() {
        wrapped!(new_ready, a_speech_system_is_instance_ready);
        run(new_ready, 0x002b_0e28, 120, &|c, _r, seed| {
            c.pc = 0x002b_0e28;
            let self_ = SELF_A;
            let instances = INSTANCES;
            c.bus.write32(self_ + SPEECH_INSTANCES, instances);
            for i in 0..4u32 {
                let present = (seed + i) % 3 != 0;
                c.bus.write32(
                    instances + 4 * i,
                    if present { SELF_B + 0x100 * i } else { 0 },
                );
            }
            c.bus.write32(
                ANS_STREAM_READY,
                match seed % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 5,
                    _ => 0xffff_ffff,
                },
            );
            let i = if seed % 11 == 0 {
                0x4000_0000
            } else {
                seed % 4
            };
            c.g[A0][0] = sx(self_);
            c.g[A1][0] = sx(i);
        });
    }

    // Branches: instance 0/1 null or present; PlayEvent negative (advance to the second
    // instance, or -1 after both) or non-negative; active instance matching self+0x10 (callback
    // called) or not; callback target is the real cRiderIface leaf returning 0.
    #[test]
    fn speech_system_on_spch_event_boundary() {
        wrapped!(new_on, a_speech_system_on_spch_event);
        run(new_on, 0x002b_0f48, 160, &|c, r, seed| {
            c.pc = 0x002b_0f48;
            let self_ = SELF_A;
            let instances = INSTANCES;
            c.bus.write32(self_ + SPEECH_INSTANCES, instances);
            c.bus.write32(self_ + SPEECH_CALLBACK, 0x0014_06c0);
            c.bus.write32(
                self_ + SPEECH_CALLBACK_INSTANCE,
                match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 0xffff_ffff,
                    _ => r.next_u32(),
                },
            );
            let p0 = (seed & 1) != 0;
            let p1 = (seed & 2) != 0;
            c.bus.write32(instances, if p0 { SELF_B } else { 0 });
            c.bus
                .write32(instances + 4, if p1 { SELF_B + 0x100 } else { 0 });
            let pool = [
                0xffff_ffff,
                0xffff_fffe,
                0x8000_0000,
                0,
                1,
                0x1234,
                r.next_u32(),
                r.next_u32(),
            ];
            let mut vals = [0u32; 16];
            for k in 0..16 {
                vals[k] = pool[((seed as usize) + k * 3) % pool.len()];
            }
            script(c, S_PLAY, &vals);
            c.g[A0][0] = sx(self_);
            c.g[A1][0] = sx(EV);
        });
    }

    // Branches: blocked flag at gp+0x6cc (0 or nonzero) -> -1; otherwise OnSpchEvent's answer
    // passed through (positive, negative, -1).
    #[test]
    fn speech_system_spch_event_callback_boundary() {
        wrapped!(new_cb, a_speech_system_spch_event_callback);
        run(new_cb, 0x002af8a8, 80, &|c, r, seed| {
            c.pc = 0x002a_f8a8;
            c.bus.write32(
                GAME_GP + STREAM_GP_SPCH_BLOCKED,
                if seed % 3 == 0 { r.next_u32() | 1 } else { 0 },
            );
            c.bus.write32(GAME_GP + STREAM_GP_SND, SELF_A);
            c.bus.write32(ANS_ON_SPCH, r.next_u32());
            c.g[A0][0] = sx(EV);
        });
    }

    // Single call with a0 = *self, a1 passed through unchanged to the clear callback.
    #[test]
    fn speech_system_clear_prebuffer_boundary() {
        run(
            a_speech_system_clear_prebuffer,
            0x002b_1248,
            80,
            &|c, r, seed| {
                c.pc = 0x002b_1248;
                let outer = SELF_A;
                let stream = ENTRY;
                let inner = if seed % 4 == 0 {
                    0
                } else {
                    r.next_u32() & 0xffff
                };
                c.bus.write32(outer, inner);
                c.bus.write32(stream + 0x1c, r.next_u32());
                c.bus.write32(ANS_CLEAR_CB, r.next_u32());
                // Half the seeds: the speech system's vbase word is a typed object.
                if seed / 4 % 2 == 1 {
                    ssx3_game_base::vbase::adopt_vbase(c, outer);
                }
                c.g[A0][0] = sx(outer);
                c.g[A1][0] = sx(stream);
            },
        );
    }
}
