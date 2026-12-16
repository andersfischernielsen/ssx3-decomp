//! `soundsys_13` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-13`): the crowd
//! source-parameter setter and pitch-bend callback, the listener-view distance test, the
//! ambience loop start and the wipeout-recovery speech.
//!
//! The audio system, bank monitor, crowd voice, rider scripting objects, speech system and its
//! event contexts stay in guest RAM at their addresses and layout because other areas are still
//! register-level; fields are accessed through the named offsets below. Calls to every other
//! function stay `gcall`/`call_ptr` by address, so the call logs match the old bodies' (same-unit
//! calls included).
//!
//! `SSXAudioSystem_RiderSay207D` (0x2a0560) is held out of `TYPED` (rule 4): its typed body
//! would have to pass the two stack pointers (`sp+0x10`, `sp+0x14`) to the legacy
//! `Math_SinCos` (0x31be50), read the sine/cosine back into VU0 vectors and feed the direction
//! dot product (`0x2a076c`..`0x2a0794`). That private guest-stack out-record belongs to a
//! register-level callee and is not typed native scratch.
//!
//! Floats: the VU0 distance math of `IsCloserToSecondView` keeps the exact VU0 macro sequence and
//! stack-vector scratch of the old body; the wipeout progress test uses `FpuF32` (`c.le.s` total
//! order) and the speech context compares through the explicit `f12`.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers (apart from the
//! scratch vectors of `IsCloserToSecondView`), the stale argument registers left for callees that
//! ignore them, the `v0` leftovers of void functions and the stack-local key copy of
//! `StartAmbienceLoop` (the same unaligned 8-byte copy goes straight from `.data` to the queue
//! slot). Kernel services: none (all calls are game functions).

use crate::abi::{arg, arg64, mult, ret, set_ret};
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::vu0::{Src, W, Y, Z};
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const CROWD_UPDATE_PITCH_BEND: u32 = 0x002a_68b0;
const GET_LISTENER_COUNT: u32 = 0x0028_8ce8;
const GET_VIEW_POS: u32 = 0x0028_8ac0;
const MEMSET: u32 = 0x0041_6210;
const PLAY_PUSHED_SOUND: u32 = 0x0029_06b8;
const IS_SPEECH_VOLUME_ON: u32 = 0x0029_f0a0;
const IS_REPLAY_PLAYING: u32 = 0x0028_8ae0;
const FIND_RIDER: u32 = 0x0028_5d98;
const SPEECH_IS_INSTANCE_READY: u32 = 0x002b_0e28;
const GET_RIDER_SPEECH_MASK: u32 = 0x0029_f330;
const IS_TRACK_GROUP5: u32 = 0x002a_3f90;
const IS_EVENT_MODE4: u32 = 0x002a_4040;
const FIND_VIEW_IN_RANGE: u32 = 0x0028_8b40;
const GET_BE_LIBRARY: u32 = 0x0028_b1e8;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const RACE_GET_TRACK: u32 = 0x0014_4bc0;
const TRACK_TO_CATEGORY: u32 = 0x002a_1e20;
const RIDER_GET_CHARACTER: u32 = 0x0012_3128;
const SET_EVENT_CONTEXT: u32 = 0x002b_1458;
const SPCH_MAKE_ID: u32 = 0x003d_8008;

// --- Guest state. ------------------------------------------------------------------------------

/// `CrowdAudio` instance: 12-byte sources from `+0x20` (`+0` active, `+4` the value).
const CROWD_SOURCE_SIZE: u32 = 0xc;
const CROWD_SOURCE_ACTIVE: u32 = 0x20;
const CROWD_SOURCE_PARAM: u32 = 0x24;

/// `BankMonitorInstance`: the crowd-audio owner pointer read by the pitch-bend callback.
const VOICE_OWNER: u32 = 0x80;

/// `SSXAudioSystem` fields: the monitor (`+0`), push bank/sample arrays (`+4`, `+8`), the sound
/// root whose first word is the monitor (`+0x118`), the speech system subobject (`+0x5560`), the
/// ambience loop gain (`+0x5830`) and started flag (`+0x5834`).
const AUDIO_MONITOR: u32 = 0x0;
const AUDIO_PUSH_BANK: u32 = 0x4;
const AUDIO_PUSH_SAMPLE: u32 = 0x8;
const AUDIO_SND_ROOT: u32 = 0x118;
const AUDIO_SPEECH_SYS: u32 = 0x5560;
const AMBIENCE_LOOP_GAIN: u32 = 0x5830;
const AMBIENCE_LOOP_STARTED: u32 = 0x5834;

/// `BankMonitor` / its push queue (at monitor `+0x1d8`): count (`+0x1f4`), 24-byte entry template
/// (`+0x1dc`), record table (`+0x1f8`), inline handle table (`+0x1fc`), slot array (`+0x40` of
/// the queue), and table pointers (`+0x34`, `+0x38`, `+0x3c` = gains, `+0x60`..`+0x84`).
const MON_QUEUE: u32 = 0x1d8;
const MON_PUSH_COUNT: u32 = 0x1f4;
const MON_PUSH_RECORDS: u32 = 0x1f8;
const MON_PUSH_HANDLES: u32 = 0x1fc;
const MON_PUSH_TEMPLATE: u32 = 0x1dc;
const MON_PUSH_RECORD_SIZE: u32 = 0x18;
const MON_PUSH_SLOTS: u32 = 0x40;
const MON_GAINS_PTR: u32 = 0x214;
const MON_TABLE_7C: u32 = 0x254;
/// The 8-byte callback key the ambience loop is pushed with (`.data` 0x4a3680).
const AMBIENCE_LOOP_KEY: u32 = 0x004a_3680;

/// `Rider`: the scripting-object vtable pointer (`+0x6c0`), the progress float (`+0x470`) and the
/// local-human flag (`+0x87c`).
const RIDER_SCRIPT_OBJ: u32 = 0x6c0;
const RIDER_PROGRESS: u32 = 0x470;
const RIDER_LOCAL: u32 = 0x87c;

/// Scripting-object vtable slots used here: `IsAI` (`+0x48`) and `GetPosition` (`+0x28`).
const VT_IS_AI: u32 = 0x48;
const VT_POSITION: u32 = 0x28;

/// `gp`-relative speech post-hook pointer (`+0x173c`) and listener radius (`+0x5e8`).
const GP_SPEECH_POST_HOOK: u32 = 0x173c;
const GP_LISTENER_RADIUS: u32 = 0x5e8;

/// The speech lines posted by `SpeechWipeoutRecover` for the three track categories.
const LINE_CAT1: u32 = 0x2088;
const LINE_CAT2: u32 = 0x20a0;
const LINE_OTHER: u32 = 0x20a1;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

/// One word-table store of the inlined play-option push: `table[count] = value` (or `+extra`),
/// reading the count and table base from memory each time as the old body does.
fn push_table_store(
    c: &mut Cpu,
    mon: u32,
    queue: u32,
    table: u32,
    shift: u32,
    extra: u32,
    value: u32,
) {
    let count = c.lw(mon.wrapping_add(MON_PUSH_COUNT)) as u32;
    let base = c.lw(queue.wrapping_add(table)) as u32;
    let at = base
        .wrapping_add(count.wrapping_shl(shift))
        .wrapping_add(extra);
    c.sw(at, value as u64);
}

/// Run `f` with a scratch buffer of `size` bytes below `sp`; restore `sp` when `f` succeeded.
fn with_stack<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(size) & !0xf;
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

// --- CrowdAudio_InstanceSetSourceParam (0x2a5cd8). ---------------------------------------------

/// `void CrowdAudio_InstanceSetSourceParam(Instance* inst, int source, int value)` (0x2a5cd8):
/// set an active source's parameter; a negative 64-bit source index is ignored.
pub fn crowd_audio_instance_set_source_param(c: &mut Cpu, inst: u32, source: u64, value: u64) {
    if (source as i64) < 0 {
        return;
    }
    let index = source as u32;
    let offset = mult(c, index, CROWD_SOURCE_SIZE);
    let at = inst.wrapping_add(offset);
    let active = c.lw(at.wrapping_add(CROWD_SOURCE_ACTIVE)) != 0;
    if active {
        c.sw(at.wrapping_add(CROWD_SOURCE_PARAM), value);
    }
}

// --- CrowdAudio_PitchBendCallback (0x2a77a8). --------------------------------------------------

/// `void CrowdAudio_PitchBendCallback(void* ctx, BankMonitorInstance* voice, float dt)`
/// (0x2a77a8): call `CrowdAudio_UpdatePitchBend(voice->owner, voice, dt)`; `ctx`, `a2`/`a3` and
/// `f12` are not read beyond the forwarded voice and float.
pub fn crowd_audio_pitch_bend_callback(c: &mut Cpu, voice: u32) -> R<()> {
    let owner = c.lw(voice.wrapping_add(VOICE_OWNER)) as u32;
    let _ = gcall(c, CROWD_UPDATE_PITCH_BEND, [owner, voice])?;
    Ok(())
}

// --- SSXAudioSystem_IsCloserToSecondView (0x288940). -------------------------------------------

/// `int SSXAudioSystem_IsCloserToSecondView(SSXAudioSystem* self, const Vec4* pos)`
/// (0x288940): 0 with fewer than two listener views, else 1 when view 1's squared distance to
/// `pos` is not greater than view 0's (the old `!(dot0 < dot1)` test).
pub fn ssx_audio_is_closer_to_second_view(c: &mut Cpu, this: u32, pos: u32) -> R<u32> {
    let _ = gcall(c, GET_LISTENER_COUNT, [this])?;
    if (c.g[V0][0] as i64) < 2 {
        return Ok(0);
    }
    with_stack(c, 0x30, |c, base| -> R<u32> {
        let _ = gcall(c, GET_VIEW_POS, [this, 0])?;
        let p0 = c.g[V0][0] as u32;
        c.lqc2(3, p0);
        c.lqc2(4, pos);
        c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
        c.sqc2(5, base.wrapping_add(0x10));
        c.lq(2, base.wrapping_add(0x10));
        c.sq(2, base);
        let _ = gcall(c, GET_VIEW_POS, [this, 1])?;
        let p1 = c.g[V0][0] as u32;
        c.lqc2(3, p1);
        c.lqc2(4, pos);
        c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
        c.sqc2(5, base.wrapping_add(0x20));
        c.lq(3, base.wrapping_add(0x20));
        c.sq(3, base.wrapping_add(0x10));
        // dot0 (f1)
        c.lqc2(3, base);
        c.lqc2(5, base);
        c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
        c.vu0().mul(0b1111, 4, 3, Src::Vec(5));
        c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
        c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
        c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
        c.qmfc2(A0, 4);
        c.mtc1(A0, 1);
        // dot1 (f0)
        c.lqc2(3, base.wrapping_add(0x10));
        c.lqc2(5, base.wrapping_add(0x10));
        c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
        c.vu0().mul(0b1111, 4, 3, Src::Vec(5));
        c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
        c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
        c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
        c.qmfc2(V1, 4);
        c.mtc1(V1, 0);
        c.c_lt_s(1, 0);
        let r = if !c.fcc() { 1 } else { 0 };
        Ok(r)
    })
}

// --- SSXAudioSystem_StartAmbienceLoop (0x2910e0). ---------------------------------------------

/// `void SSXAudioSystem_StartAmbienceLoop(SSXAudioSystem* sys)` (0x2910e0): once, push sample
/// 0x20 of bank 0 on the monitor's play queue (volume/pan 100/90/50/127, the system's ambience
/// gain, the ambience key), play it (`Audio_PlayPushedSound`) and mark it started.
pub fn ssx_audio_system_start_ambience_loop(c: &mut Cpu, sys: u32) -> R<()> {
    if rd32(c, sys.wrapping_add(AMBIENCE_LOOP_STARTED)) != 0 {
        return Ok(());
    }
    let mon = rd32(c, sys.wrapping_add(AUDIO_MONITOR));
    let queue = mon.wrapping_add(MON_QUEUE);
    // New queue entry: count += 1, then copy the 24-byte template into the record.
    let count = rd32(c, mon.wrapping_add(MON_PUSH_COUNT));
    wr32(c, mon.wrapping_add(MON_PUSH_COUNT), count.wrapping_add(1));
    let count = rd32(c, mon.wrapping_add(MON_PUSH_COUNT));
    let records = rd32(c, mon.wrapping_add(MON_PUSH_RECORDS));
    let off = mult(c, count, MON_PUSH_RECORD_SIZE);
    let record = records.wrapping_add(off);
    let w0 = Addr(mon.wrapping_add(MON_PUSH_TEMPLATE)).read_u64_unaligned(c);
    let w1 = Addr(mon.wrapping_add(MON_PUSH_TEMPLATE + 8)).read_u64_unaligned(c);
    let w2 = Addr(mon.wrapping_add(MON_PUSH_TEMPLATE + 16)).read_u64_unaligned(c);
    Addr(record).write_u64_unaligned(c, w0);
    Addr(record.wrapping_add(8)).write_u64_unaligned(c, w1);
    Addr(record.wrapping_add(16)).write_u64_unaligned(c, w2);
    // Inline handle array entry = 0.
    let count = rd32(c, mon.wrapping_add(MON_PUSH_COUNT));
    wr32(
        c,
        mon.wrapping_add(MON_PUSH_HANDLES)
            .wrapping_add(count.wrapping_shl(2)),
        0,
    );
    // Table 0x34 entry = 0.
    let count = rd32(c, mon.wrapping_add(MON_PUSH_COUNT));
    let t34 = rd32(c, queue.wrapping_add(0x34));
    wr32(c, t34.wrapping_add(count.wrapping_shl(2)), 0);
    // Table 0x38 entry = sign-extended first byte of the new record.
    let count = rd32(c, mon.wrapping_add(MON_PUSH_COUNT));
    let base38 = rd32(c, queue.wrapping_add(0x38));
    let records = rd32(c, mon.wrapping_add(MON_PUSH_RECORDS));
    let rec_off = mult(c, count, MON_PUSH_RECORD_SIZE);
    let first = c.lb(records.wrapping_add(rec_off)) as u32;
    wr32(c, base38.wrapping_add(count.wrapping_shl(2)), first);
    // Table 0x3c entry = 0.
    let count = rd32(c, mon.wrapping_add(MON_PUSH_COUNT));
    let t3c = rd32(c, queue.wrapping_add(0x3c));
    wr32(c, t3c.wrapping_add(count.wrapping_shl(2)), 0);
    // memset(&queue.slots[count], 0, 8).
    let count = rd32(c, mon.wrapping_add(MON_PUSH_COUNT));
    let slot = mon
        .wrapping_add(MON_QUEUE)
        .wrapping_add(MON_PUSH_SLOTS)
        .wrapping_add(count.wrapping_shl(3));
    let _ = gcall(c, MEMSET, [slot, 0, 8])?;
    // The remaining entry parameters.
    push_table_store(c, mon, queue, 0x60, 2, 0, 0);
    push_table_store(c, mon, queue, 0x64, 2, 0, 0);
    push_table_store(c, mon, queue, 0x68, 2, 0, 0);
    push_table_store(c, mon, queue, 0x6c, 2, 0, 0);
    push_table_store(c, mon, queue, 0x70, 4, 4, 0);
    push_table_store(c, mon, queue, 0x70, 4, 0, 0x64);
    push_table_store(c, mon, queue, 0x70, 4, 8, 0x5a);
    push_table_store(c, mon, queue, 0x70, 4, 0xc, 0x32);
    push_table_store(c, mon, queue, 0x74, 2, 0, 0);
    push_table_store(c, mon, queue, 0x80, 2, 0, 0);
    push_table_store(c, mon, queue, 0x84, 2, 0, 0);
    push_table_store(c, mon, queue, 0x78, 2, 0, 0x7f);
    push_table_store(c, mon, queue, 0x7c, 2, 0, 1);
    // pushBank[count] = 0; pushSample[count] = 0x20.
    let mon_now = rd32(c, sys.wrapping_add(AUDIO_MONITOR));
    let bank_base = rd32(c, sys.wrapping_add(AUDIO_PUSH_BANK));
    let count = rd32(c, mon_now.wrapping_add(MON_PUSH_COUNT));
    wr32(c, bank_base.wrapping_add(count.wrapping_shl(2)), 0);
    let mon_now = rd32(c, sys.wrapping_add(AUDIO_MONITOR));
    let sample_base = rd32(c, sys.wrapping_add(AUDIO_PUSH_SAMPLE));
    let count = rd32(c, mon_now.wrapping_add(MON_PUSH_COUNT));
    wr32(c, sample_base.wrapping_add(count.wrapping_shl(2)), 0x20);
    // Through (*sys->sndRoot): gains[count] = &sys->ambienceGain.
    let root = rd32(c, sys.wrapping_add(AUDIO_SND_ROOT));
    let root_mon = rd32(c, root);
    let count = rd32(c, root_mon.wrapping_add(MON_PUSH_COUNT));
    let gains = rd32(c, root_mon.wrapping_add(MON_GAINS_PTR));
    wr32(
        c,
        gains.wrapping_add(count.wrapping_shl(2)),
        sys.wrapping_add(AMBIENCE_LOOP_GAIN),
    );
    // Table 0x7c[count] = 0.
    let root = rd32(c, sys.wrapping_add(AUDIO_SND_ROOT));
    let root_mon = rd32(c, root);
    let count = rd32(c, root_mon.wrapping_add(MON_PUSH_COUNT));
    let table = rd32(c, root_mon.wrapping_add(MON_TABLE_7C));
    wr32(c, table.wrapping_add(count.wrapping_shl(2)), 0);
    // Slots[count] = the 8-byte ambience key (the old body copied it from .data through a
    // stack-local pair of ldl/ldr and sdl/sdr).
    let root = rd32(c, sys.wrapping_add(AUDIO_SND_ROOT));
    let root_mon = rd32(c, root);
    let key = Addr(AMBIENCE_LOOP_KEY).read_u64_unaligned(c);
    let count = rd32(c, root_mon.wrapping_add(MON_PUSH_COUNT));
    let slot = root_mon
        .wrapping_add(MON_QUEUE)
        .wrapping_add(MON_PUSH_SLOTS)
        .wrapping_add(count.wrapping_shl(3));
    Addr(slot).write_u64_unaligned(c, key);
    let _ = gcall(c, PLAY_PUSHED_SOUND, [sys])?;
    wr32(c, sys.wrapping_add(AMBIENCE_LOOP_STARTED), 1);
    Ok(())
}

// --- SSXAudioSystem_SpeechWipeoutRecover (0x2a02d8). -------------------------------------------

/// Register a speech event context for `line`: `SetEventContext(speech, 0, line, rider,
/// Rider_GetCharacter(rider), 0, 0, f12 = 0.0f)`; whether it was accepted.
fn speech_set_context(c: &mut Cpu, speech: u32, rider: u32, line: u32) -> R<bool> {
    let _ = gcall(c, RIDER_GET_CHARACTER, [rider])?;
    let character = c.g[V0][0];
    c.f[12] = 0;
    c.g[A0][0] = sx(speech);
    c.g[A1][0] = 0;
    c.g[A2][0] = line as u64;
    c.g[A3][0] = sx(rider);
    c.g[T0][0] = character;
    c.g[T1][0] = 0;
    c.g[T2][0] = 0;
    call_ptr(c, SET_EVENT_CONTEXT, JOB_RA)?;
    Ok(c.g[V0][0] != 0)
}

/// Post a line through the speech post hook (`gp+0x173c`) with speech mask and priority.
fn speech_post_line(c: &mut Cpu, line: u32, mask: u64, priority: u64) -> R<()> {
    let _ = gcall(c, SPCH_MAKE_ID, [1, 0, line])?;
    let id = c.g[V0][0];
    let hook = c.lw(gp(c).wrapping_add(GP_SPEECH_POST_HOOK)) as u32;
    c.g[A0][0] = id;
    c.g[A1][0] = 2;
    c.g[A2][0] = mask;
    c.g[A3][0] = priority;
    call_ptr(c, hook, JOB_RA)?;
    Ok(())
}

/// `void SSXAudioSystem_SpeechWipeoutRecover(SSXAudioSystem* sys, Rider* rider)` (0x2a02d8):
/// the "back on the board" speech after a wipeout. Only with speech volume on, outside replays,
/// before the finish, for the followed rider when the rider is an AI or not a local human, with
/// the speech instance ready and a listener view in range; then posts the line for the track's
/// category (1: 0x2088, 2: 0x20a0, else 0x20a1) with priority 1 (track group 5 or event mode 4)
/// or 3.
pub fn ssx_audio_speech_wipeout_recover(c: &mut Cpu, sys: u32, rider: u32) -> R<()> {
    let _ = gcall(c, IS_SPEECH_VOLUME_ON, [sys])?;
    if c.g[V0][0] == 0 {
        return Ok(());
    }
    let _ = gcall(c, IS_REPLAY_PLAYING, [sys])?;
    if c.g[V0][0] != 0 {
        return Ok(());
    }
    let progress = FpuF32(c.lw(rider.wrapping_add(RIDER_PROGRESS)) as u32);
    if FpuF32::ZERO.le(progress) {
        return Ok(());
    }
    let obj = rider.wrapping_add(RIDER_SCRIPT_OBJ);
    let vt = rd32(c, obj);
    let delta = c.lh(vt.wrapping_add(VT_IS_AI)) as u32;
    let target = rd32(c, vt.wrapping_add(VT_IS_AI).wrapping_add(4));
    let _ = gcall(c, target, [obj.wrapping_add(delta)])?;
    let mut ai_or_nonlocal = c.g[V0][0] != 0;
    if !ai_or_nonlocal {
        let local = c.lw(rider.wrapping_add(RIDER_LOCAL)) as u32;
        if local == 0 {
            ai_or_nonlocal = true;
        }
    }
    if ai_or_nonlocal {
        let _ = gcall(c, FIND_RIDER, [sys, u32::MAX])?;
        if c.g[V0][0] != sx(rider) {
            return Ok(());
        }
    }
    let speech = sys.wrapping_add(AUDIO_SPEECH_SYS);
    let _ = gcall(c, SPEECH_IS_INSTANCE_READY, [speech, 0])?;
    if c.g[V0][0] == 0 {
        return Ok(());
    }
    let _ = gcall(c, GET_RIDER_SPEECH_MASK, [rider])?;
    let mask = c.g[V0][0];
    let _ = gcall(c, IS_TRACK_GROUP5, [sys])?;
    let mut priority = 1u64;
    if c.g[V0][0] == 0 {
        let _ = gcall(c, IS_EVENT_MODE4, [sys])?;
        if c.g[V0][0] == 0 {
            priority = 3;
        }
    }
    // Heard by a listener view?
    let vt = rd32(c, obj);
    let delta = c.lh(vt.wrapping_add(VT_POSITION)) as u32;
    let target = rd32(c, vt.wrapping_add(VT_POSITION).wrapping_add(4));
    let _ = gcall(c, target, [obj.wrapping_add(delta)])?;
    let pos = c.g[V0][0] as u32;
    c.lwc1(12, gp(c).wrapping_add(GP_LISTENER_RADIUS));
    let _ = gcall(c, FIND_VIEW_IN_RANGE, [sys, pos])?;
    if (c.g[V0][0] as i64) < 0 {
        return Ok(());
    }
    // Track category picks the line.
    let _ = gcall(c, GET_BE_LIBRARY, [])?;
    let lib = c.g[V0][0] as u32;
    let _ = gcall(c, BE_GET_INTERFACE, [lib, 0])?;
    let iface = c.g[V0][0] as u32;
    let _ = gcall(c, RACE_GET_TRACK, [iface])?;
    let track_ptr = c.g[V0][0] as u32;
    let track_id = rd32(c, track_ptr);
    let _ = gcall(c, TRACK_TO_CATEGORY, [sys, track_id])?;
    let category = c.g[V0][0];
    if category == 1 {
        if !speech_set_context(c, speech, rider, LINE_CAT1)? {
            return Ok(());
        }
        speech_post_line(c, LINE_CAT1, mask, priority)?;
        return Ok(());
    }
    if category == 2 {
        if !speech_set_context(c, speech, rider, LINE_CAT2)? {
            return Ok(());
        }
        speech_post_line(c, LINE_CAT2, mask, priority)?;
        return Ok(());
    }
    if !speech_set_context(c, speech, rider, LINE_OTHER)? {
        return Ok(());
    }
    speech_post_line(c, LINE_OTHER, mask, priority)?;
    Ok(())
}

/// Read a 32-bit word as a `lw` leaves it (sign-extended).
#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// Store the low 32 bits of `v` with `sw`.
#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

// --- Adapters. ---------------------------------------------------------------------------------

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

fn a_crowd_audio_instance_set_source_param(c: &mut Cpu) {
    crowd_audio_instance_set_source_param(c, arg(c, 0), arg64(c, 1), arg64(c, 2));
    ret(c);
}

fn a_crowd_audio_pitch_bend_callback(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = crowd_audio_pitch_bend_callback(c, arg(c, 1));
    done_void(c, ra, r);
}

fn a_ssx_audio_is_closer_to_second_view(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_is_closer_to_second_view(c, arg(c, 0), arg(c, 1));
    done_u32(c, ra, r);
}

fn a_ssx_audio_system_start_ambience_loop(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_start_ambience_loop(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_ssx_audio_speech_wipeout_recover(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_speech_wipeout_recover(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002a_5cd8,
        a_crowd_audio_instance_set_source_param,
        "CrowdAudio_InstanceSetSourceParam",
    ),
    (
        0x002a_77a8,
        a_crowd_audio_pitch_bend_callback,
        "CrowdAudio_PitchBendCallback",
    ),
    (
        0x0028_8940,
        a_ssx_audio_is_closer_to_second_view,
        "SSXAudioSystem_IsCloserToSecondView",
    ),
    (
        0x0029_10e0,
        a_ssx_audio_system_start_ambience_loop,
        "SSXAudioSystem_StartAmbienceLoop",
    ),
    (
        0x002a_02d8,
        a_ssx_audio_speech_wipeout_recover,
        "SSXAudioSystem_SpeechWipeoutRecover",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;

    /// This module's gate word and magic (`target/gate/native/n20/gates.tsv` row `soundsys_13`).
    const GATE: u32 = DATA + 0x23a0;
    const MAGIC: u32 = 0x5e20_002b;

    // Script/counter/result words: DATA + 0x10000 .. 0x10000 + 0x200.
    const RES: u32 = DATA + 0x10000;
    const CFG: u32 = DATA + 0x10040;
    const CTX_JOURNAL: u32 = DATA + 0x18000;

    // Config words.
    const CFG_COUNT: u32 = 0x00;
    const CFG_VIEW0: u32 = 0x04;
    const CFG_VIEW1: u32 = 0x08;
    const CFG_VOL_ON: u32 = 0x0c;
    const CFG_REPLAY: u32 = 0x10;
    const CFG_FIND_RIDER: u32 = 0x14;
    const CFG_INSTANCE_READY: u32 = 0x18;
    const CFG_SPEECH_MASK: u32 = 0x1c;
    const CFG_GROUP5: u32 = 0x20;
    const CFG_MODE4: u32 = 0x24;
    const CFG_VIEW_RESULT: u32 = 0x28;
    const CFG_BE_LIB: u32 = 0x2c;
    const CFG_IFACE: u32 = 0x30;
    const CFG_TRACK_PTR: u32 = 0x34;
    const CFG_CATEGORY: u32 = 0x38;
    const CFG_CTX_ACCEPT: u32 = 0x3c;
    const CFG_CHARACTER: u32 = 0x40;
    const CFG_CTX_CALLS: u32 = 0x44;

    // Fixture objects: DATA + 0x20000 .. 0x30000 (the rider spans +0x21000..+0x218a0).
    const SYS: u32 = DATA + 0x20000;
    const VOICE: u32 = DATA + 0x20200;
    const INST: u32 = DATA + 0x20300;
    const RIDER: u32 = DATA + 0x21000;
    const VT: u32 = DATA + 0x21a00;
    const VIEW0: u32 = DATA + 0x21b00;
    const VIEW1: u32 = DATA + 0x21c00;
    const POS: u32 = DATA + 0x21d00;
    const TRACK: u32 = DATA + 0x21e00;

    const MON: u32 = DATA + 0x22000;
    const MON2: u32 = DATA + 0x22400;
    const ROOT: u32 = DATA + 0x22800;
    const PUSH_BANK: u32 = DATA + 0x22900;
    const PUSH_SAMPLE: u32 = DATA + 0x22a00;
    const TABLES: u32 = DATA + 0x23000;

    /// The callback addresses used through the miss hook (unregistered -> fake_det).
    const HOOK_PTR: u32 = fakes::FAKE;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// Gated fake for a callee that answers a word from `CFG+reg` (sign-extended like an int
    /// result), or runs a small body.
    macro_rules! gated_fake {
        ($name:ident, $shard:ident, $slot:ident, $gen:ident, $cfg:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                }
                let v = c.bus.read32(CFG + $cfg);
                answer(c, v);
            }
        };
        ($name:ident, $shard:ident, $slot:ident, $gen:ident |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                }
                $body
            }
        };
    }

    // --- CrowdAudio_InstanceSetSourceParam fake-free boundary. ---------------------------------

    gated_fake!(
        fake_crowd_update,
        s08,
        OVERRIDE_002A68B0,
        f_002a68b0__generated | c | {
            answer(c, 0);
        }
    );

    // --- IsCloserToSecondView fakes. -----------------------------------------------------------

    gated_fake!(
        fake_listener_count,
        s07,
        OVERRIDE_00288CE8,
        f_00288ce8__generated,
        CFG_COUNT
    );

    gated_fake!(
        fake_view_pos,
        s07,
        OVERRIDE_00288AC0,
        f_00288ac0__generated | c | {
            let index = c.g[A1][0] as u32 & 1;
            let v = c
                .bus
                .read32(CFG + if index == 0 { CFG_VIEW0 } else { CFG_VIEW1 });
            answer(c, v);
        }
    );

    // --- StartAmbienceLoop fakes. --------------------------------------------------------------

    gated_fake!(
        fake_memset,
        s15,
        OVERRIDE_00416210,
        f_00416210__generated | c | {
            let dest = c.g[A0][0] as u32;
            let val = c.g[A1][0] as u8;
            let count = c.g[A2][0] as u32;
            for i in 0..count {
                c.bus.write8(dest.wrapping_add(i), val);
            }
            c.g[V0][0] = c.g[A0][0];
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated_fake!(
        fake_play_pushed,
        s07,
        OVERRIDE_002906B8,
        f_002906b8__generated | c | {
            answer(c, 0);
        }
    );

    // --- SpeechWipeoutRecover fakes. -----------------------------------------------------------

    gated_fake!(
        fake_volume_on,
        s08,
        OVERRIDE_0029F0A0,
        f_0029f0a0__generated,
        CFG_VOL_ON
    );
    gated_fake!(
        fake_replay,
        s07,
        OVERRIDE_00288AE0,
        f_00288ae0__generated,
        CFG_REPLAY
    );
    gated_fake!(
        fake_find_rider,
        s07,
        OVERRIDE_00285D98,
        f_00285d98__generated,
        CFG_FIND_RIDER
    );
    gated_fake!(
        fake_instance_ready,
        s08,
        OVERRIDE_002B0E28,
        f_002b0e28__generated,
        CFG_INSTANCE_READY
    );
    gated_fake!(
        fake_speech_mask,
        s08,
        OVERRIDE_0029F330,
        f_0029f330__generated,
        CFG_SPEECH_MASK
    );
    gated_fake!(
        fake_group5,
        s08,
        OVERRIDE_002A3F90,
        f_002a3f90__generated,
        CFG_GROUP5
    );
    gated_fake!(
        fake_mode4,
        s08,
        OVERRIDE_002A4040,
        f_002a4040__generated,
        CFG_MODE4
    );
    gated_fake!(
        fake_view_result,
        s07,
        OVERRIDE_00288B40,
        f_00288b40__generated,
        CFG_VIEW_RESULT
    );
    gated_fake!(
        fake_be_library,
        s07,
        OVERRIDE_0028B1E8,
        f_0028b1e8__generated,
        CFG_BE_LIB
    );
    gated_fake!(
        fake_iface,
        s01,
        OVERRIDE_0014DD58,
        f_0014dd58__generated,
        CFG_IFACE
    );
    gated_fake!(
        fake_track,
        s01,
        OVERRIDE_00144BC0,
        f_00144bc0__generated,
        CFG_TRACK_PTR
    );
    gated_fake!(
        fake_category,
        s08,
        OVERRIDE_002A1E20,
        f_002a1e20__generated,
        CFG_CATEGORY
    );
    gated_fake!(
        fake_character,
        s00,
        OVERRIDE_00123128,
        f_00123128__generated,
        CFG_CHARACTER
    );

    // `SpeechSystem_SetEventContext`: journal all argument lanes (including t0-t2 and f12)
    // and answer the scripted acceptance.
    gated_fake!(
        fake_set_event_context,
        s08,
        OVERRIDE_002B1458,
        f_002b1458__generated | c | {
            let idx = c.bus.read32(CFG + CFG_CTX_CALLS);
            c.bus.write32(CFG + CFG_CTX_CALLS, idx.wrapping_add(1));
            let base = CTX_JOURNAL + (idx & 7) * 0x40;
            for (i, r) in [A0, A1, A2, A3, T0, T1, T2].into_iter().enumerate() {
                c.bus.write64(base + 8 * i as u32, c.g[r][0]);
            }
            c.bus.write32(base + 0x38, c.f[12]);
            let accepted = c.bus.read32(CFG + CFG_CTX_ACCEPT);
            answer(c, accepted);
        }
    );

    // `SPCH_MakeId(1, 0, line)`: build the id from the line argument and answer it.
    gated_fake!(
        fake_make_id,
        s14,
        OVERRIDE_003D8008,
        f_003d8008__generated | c | {
            let a0 = c.g[A0][0] as u32;
            let a1 = c.g[A1][0] as u32;
            let line = c.g[A2][0] as u32;
            let id = (a0 & 0xff) << 24 | (a1 & 0xff) << 16 | (line & 0xffff);
            c.g[V0][0] = sx(id);
            c.pc = c.g[RA][0] as u32;
        }
    );

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A68B0),
                fake_crowd_update,
                prev_cell(fake_crowd_update),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s07::OVERRIDE_00288CE8),
                fake_listener_count,
                prev_cell(fake_listener_count),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s07::OVERRIDE_00288AC0),
                fake_view_pos,
                prev_cell(fake_view_pos),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416210),
                fake_memset,
                prev_cell(fake_memset),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s07::OVERRIDE_002906B8),
                fake_play_pushed,
                prev_cell(fake_play_pushed),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_0029F0A0),
                fake_volume_on,
                prev_cell(fake_volume_on),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s07::OVERRIDE_00288AE0),
                fake_replay,
                prev_cell(fake_replay),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s07::OVERRIDE_00285D98),
                fake_find_rider,
                prev_cell(fake_find_rider),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B0E28),
                fake_instance_ready,
                prev_cell(fake_instance_ready),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_0029F330),
                fake_speech_mask,
                prev_cell(fake_speech_mask),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A3F90),
                fake_group5,
                prev_cell(fake_group5),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A4040),
                fake_mode4,
                prev_cell(fake_mode4),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s07::OVERRIDE_00288B40),
                fake_view_result,
                prev_cell(fake_view_result),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s07::OVERRIDE_0028B1E8),
                fake_be_library,
                prev_cell(fake_be_library),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DD58),
                fake_iface,
                prev_cell(fake_iface),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_00144BC0),
                fake_track,
                prev_cell(fake_track),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A1E20),
                fake_category,
                prev_cell(fake_category),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s00::OVERRIDE_00123128),
                fake_character,
                prev_cell(fake_character),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B1458),
                fake_set_event_context,
                prev_cell(fake_set_event_context),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003D8008),
                fake_make_id,
                prev_cell(fake_make_id),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    /// A table pointer array inside the fixture range: the 14 queue table pointers.
    const TABLE_OFFSETS: [u32; 14] = [
        0x20, 0x34, 0x38, 0x3c, 0x60, 0x64, 0x68, 0x6c, 0x70, 0x74, 0x78, 0x7c, 0x80, 0x84,
    ];

    fn setup_monitor(c: &mut Cpu, r: &mut Rng, mon: u32, tables: u32, count: u32) {
        fill(c, r, mon, 0x280 / 4);
        put32(c, mon + MON_PUSH_COUNT, count);
        fill(c, r, mon + MON_PUSH_TEMPLATE, 6);
        for (i, off) in TABLE_OFFSETS.iter().enumerate() {
            let table = tables + 0x80 * i as u32;
            fill(c, r, table, 0x80 / 4);
            put32(c, mon + MON_QUEUE + *off, table);
        }
        let records = tables + 0x1000;
        fill(c, r, records, 0x80 / 4);
        put32(c, mon + MON_PUSH_RECORDS, records);
    }

    // --- CrowdAudio_InstanceSetSourceParam boundary. -------------------------------------------

    // Branches: negative 64-bit source (directly negative and high-word negative with a zero low
    // word: both return without any store), non-negative source (low word 0..8) with active or
    // inactive source slot; full 64-bit value stored low word.
    #[test]
    fn crowd_audio_instance_set_source_param_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s08::f_002a5cd8__generated,
            a_crowd_audio_instance_set_source_param,
            120,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x2a5cd8, 0);
                c.pc = 0x002a_5cd8;
                arm(c);
                fill(c, &mut r, INST, 0x100 / 4);
                let source: u64 = match seed % 8 {
                    0 => u64::MAX,
                    1 => 0xffff_ffff_0000_0000,
                    2 => 0,
                    3 => 0x0000_0001_0000_0002,
                    _ => (r.next_u32() % 8) as u64,
                };
                if (source as i64) >= 0 {
                    let idx = source as u32 % 8;
                    let active = if (seed / 8) % 2 == 0 { 1 } else { 0 };
                    put32(c, INST + CROWD_SOURCE_ACTIVE + 0xc * idx, active);
                }
                c.g[A0][0] = sx(INST);
                c.g[A1][0] = source;
                c.g[A2][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- CrowdAudio_PitchBendCallback boundary. ------------------------------------------------

    // One branch (tail call): owner at voice+0x80 becomes a0, the voice stays a1 and f12 stays
    // dt; voice owner 0, fixture pointer or noncanonical; the callee is a fake.
    #[test]
    fn crowd_audio_pitch_bend_callback_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_002a77a8__generated,
            a_crowd_audio_pitch_bend_callback,
            120,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x2a77a8, 0);
                c.pc = 0x002a_77a8;
                arm(c);
                fill(c, &mut r, VOICE, 0x90 / 4);
                let owner = match seed % 4 {
                    0 => 0,
                    1 => DATA + 0x20200,
                    2 => 0x8000_0000 | r.next_u32(),
                    _ => r.next_u32(),
                };
                put32(c, VOICE + VOICE_OWNER, owner);
                c.g[A0][0] = sx(r.next_u32());
                c.g[A1][0] = sx(VOICE);
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
                c.f[12] = r.next_u32();
                c.f[13] = r.next_u32();
            },
        );
    }

    // --- SSXAudioSystem_IsCloserToSecondView boundary. -----------------------------------------

    fn old_is_closer(c: &mut Cpu) {
        ssx3_ee::s07::f_00288940__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RES, v);
    }

    fn new_is_closer(c: &mut Cpu) {
        a_ssx_audio_is_closer_to_second_view(c);
        let v = c.g[V0][0];
        c.bus.write64(RES, v);
    }

    // Branches: listener counts below two (0, 1, negative full values), two/three; view vectors
    // ordered closer/farther/equal (dot0 < dot1 and not, including equal distances and a far
    // view); the result is stored in RES for comparison as well.
    #[test]
    fn ssx_audio_is_closer_to_second_view_boundary() {
        fakes::boundary(old_is_closer, new_is_closer, 160, &|c, seed| {
            let mut r = fakes::machine(c, seed, 0x288940, 0);
            c.pc = 0x0028_8940;
            arm(c);
            fill(c, &mut r, POS, 4);
            fill(c, &mut r, VIEW0, 4);
            fill(c, &mut r, VIEW1, 4);
            let w = r.next_u32();
            for (base, d) in [
                (POS, 0u32),
                (VIEW0, [0u32, 1, 2, 3, 0x8000_0000, 4][(seed % 6) as usize]),
                (
                    VIEW1,
                    [0u32, 2, 1, 3, 0x8000_0000, 5][(seed / 6 % 6) as usize],
                ),
            ] {
                put32(c, base, d);
                put32(c, base + 4, 0);
                put32(c, base + 8, 0);
                put32(c, base + 12, w);
            }
            put32(
                c,
                CFG + CFG_COUNT,
                match seed % 11 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff,
                    3 => 0x8000_0000,
                    4 => 2,
                    _ => 2 + (r.next_u32() % 2),
                },
            );
            put32(c, CFG + CFG_VIEW0, VIEW0);
            put32(c, CFG + CFG_VIEW1, VIEW1);
            c.g[A0][0] = sx(SYS);
            c.g[A1][0] = sx(POS);
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            c.bus.write64(RES, 0);
        });
    }

    // --- SSXAudioSystem_StartAmbienceLoop boundary. --------------------------------------------

    // Branches: already started (nonzero flag, no calls), or the full push with 0..2 entries
    // queued before and the root monitor equal to or different from sys->monitor; the key is read
    // unaligned from .data, the queue tables/records/slots receive their fields, then memset and
    // play (fakes).
    #[test]
    fn ssx_audio_system_start_ambience_loop_boundary() {
        fakes::boundary(
            ssx3_ee::s07::f_002910e0__generated,
            a_ssx_audio_system_start_ambience_loop,
            120,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x2910e0, 0);
                c.pc = 0x0029_10e0;
                arm(c);
                put32(c, SYS + AUDIO_MONITOR, MON);
                put32(c, SYS + AUDIO_PUSH_BANK, PUSH_BANK);
                put32(c, SYS + AUDIO_PUSH_SAMPLE, PUSH_SAMPLE);
                put32(c, SYS + AUDIO_SND_ROOT, ROOT);
                put32(c, SYS + AMBIENCE_LOOP_GAIN, r.next_u32());
                put32(
                    c,
                    SYS + AMBIENCE_LOOP_STARTED,
                    if seed % 4 == 0 {
                        1 + r.next_u32() % 3
                    } else {
                        0
                    },
                );
                let root_mon = if seed % 2 == 0 { MON } else { MON2 };
                put32(c, ROOT, root_mon);
                fill(c, &mut r, MON, 0x280 / 4);
                fill(c, &mut r, MON2, 0x280 / 4);
                fill(c, &mut r, PUSH_BANK, 0x100 / 4);
                fill(c, &mut r, PUSH_SAMPLE, 0x100 / 4);
                setup_monitor(c, &mut r, MON, TABLES, (seed / 2) % 3);
                setup_monitor(c, &mut r, MON2, TABLES + 0x2000, (seed / 3) % 3);
                let key = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                c.bus.write64(AMBIENCE_LOOP_KEY, key);
                c.g[A0][0] = sx(SYS);
            },
        );
    }

    // --- SSXAudioSystem_SpeechWipeoutRecover boundary. -----------------------------------------

    fn vtable_slot(c: &mut Cpu, vt: u32, slot: u32, delta: i16, target: u32) {
        c.bus.write16(vt + slot, delta as u16);
        c.bus.write32(vt + slot + 4, target);
    }

    // Branches: speech volume off; replay; progress >= 0 (1.0, 0.0) vs negative; AI result true
    // or false with local flag zero/nonzero; follower match/mismatch (or no follower check);
    // speech instance not ready; track group 5 / event mode 4 / neither (priority 1 or 3);
    // listener view just in range (negative reject, zero or positive); all three track
    // categories with the event context accepted or rejected; the MakeId and post hook calls.
    // The post hook is an unregistered fake address (miss hook), so its arguments are compared by
    // the boundary trace; the event-context fake journals t0-t2 and f12 in RAM.
    #[test]
    fn ssx_audio_speech_wipeout_recover_boundary() {
        const RETURN_0: u32 = 0x0014_06c0;
        const GET_SELF: u32 = 0x0014_0ce0;
        fakes::boundary(
            ssx3_ee::s08::f_002a02d8__generated,
            a_ssx_audio_speech_wipeout_recover,
            240,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x2a02d8, 0);
                c.pc = 0x002a_02d8;
                arm(c);
                fill(c, &mut r, SYS, 0x80 / 4);
                fill(c, &mut r, RIDER, 0x8a0 / 4);
                fill(c, &mut r, VT, 0x60 / 4);
                put32(c, GAME_GP + GP_SPEECH_POST_HOOK, HOOK_PTR);
                put32(c, GAME_GP + GP_LISTENER_RADIUS, r.next_u32());
                let group = seed % 12;
                let progress = match group {
                    2 => 1.0f32,
                    3 => 0.0,
                    _ => -1.0 - (r.next_u32() % 100) as f32,
                };
                put32(c, RIDER + RIDER_PROGRESS, progress.to_bits());
                let pick = seed / 12;
                // AI / local check.
                let ai_mode = pick % 4;
                let target = match ai_mode {
                    0 | 1 => RETURN_0,
                    _ => GET_SELF,
                };
                vtable_slot(c, VT, VT_IS_AI, ((pick / 4) % 2) as i16 * 8 - 4, target);
                put32(c, RIDER + RIDER_LOCAL, (ai_mode % 2) as u32);
                put32(c, RIDER + RIDER_SCRIPT_OBJ, VT);
                // Position slot.
                let pos_target = if pick % 2 == 0 { RETURN_0 } else { GET_SELF };
                vtable_slot(
                    c,
                    VT,
                    VT_POSITION,
                    ((pick / 4) % 3) as i16 * 4 - 4,
                    pos_target,
                );
                // Configuration words.
                put32(c, CFG + CFG_VOL_ON, if group == 0 { 0 } else { 1 });
                put32(c, CFG + CFG_REPLAY, if group == 1 { 1 } else { 0 });
                put32(
                    c,
                    CFG + CFG_FIND_RIDER,
                    if (pick / 4) % 4 == 0 { 0 } else { RIDER },
                );
                put32(
                    c,
                    CFG + CFG_INSTANCE_READY,
                    if pick % 7 == 0 { 0 } else { 1 },
                );
                put32(c, CFG + CFG_SPEECH_MASK, r.next_u32());
                let (g5, mode4) = match pick % 6 {
                    0 | 1 => (1, 0),
                    2 | 3 => (0, 1),
                    _ => (0, 0),
                };
                put32(c, CFG + CFG_GROUP5, g5);
                put32(c, CFG + CFG_MODE4, mode4);
                put32(
                    c,
                    CFG + CFG_VIEW_RESULT,
                    if pick % 9 == 5 {
                        0xffff_ffff
                    } else if pick % 9 == 6 {
                        0x8000_0000
                    } else {
                        r.next_u32() % 8
                    },
                );
                put32(c, CFG + CFG_BE_LIB, DATA + 0x24000);
                put32(c, CFG + CFG_IFACE, DATA + 0x24100);
                put32(c, CFG + CFG_TRACK_PTR, TRACK);
                put32(c, TRACK, r.next_u32() % 22);
                let cat = [1u32, 2, 0, 3][((pick / 2) % 4) as usize];
                put32(c, CFG + CFG_CATEGORY, cat);
                put32(c, CFG + CFG_CTX_ACCEPT, (pick % 2) as u32);
                put32(c, CFG + CFG_CHARACTER, r.next_u32() % 16);
                put32(c, CFG + CFG_CTX_CALLS, 0);
                fill(c, &mut r, CTX_JOURNAL, 0x200 / 4);
                c.g[A0][0] = sx(SYS);
                c.g[A1][0] = sx(RIDER);
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
                c.g[GP][0] = GAME_GP as u64;
            },
        );
    }
}
