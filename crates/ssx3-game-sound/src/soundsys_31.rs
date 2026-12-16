//! `soundsys_31` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-31`):
//! `SSXAudioSystem_OnMissionStart`, `SSXAudioSystem_PlayHandplantSfx`,
//! `SSXAudioSystem_SetAvalancheSound` and `SSXAudioSystem_CalcAvalancheVolume`.
//!
//! The audio system, its bank monitor's push queue, the music-player vtable holder, the rider and
//! the avalanche instance stay in guest RAM at their addresses and layout where register-level
//! code still reads them, through the named offsets below. Calls to every other function stay
//! `gcall`s by address, so the call logs match the old bodies' (same-unit calls included, e.g.
//! `CalcAvalancheVolume` inside the held `SetAvalancheSound`).
//!
//! `OnMissionStart` and `PlayHandplantSfx` share the inlined voice push (the monitor record
//! template, per-entry tables, `memset`, push bank/sample arrays, channel gain pointer and
//! `Audio_PlayPushedSound`); the old body's explicit `a3` lanes are passed too. `CalcAvalancheVolume`
//! uses `FpuF32` for the five PS2 FPU operations and the int/float round trip before the clamp.
//!
//! **Held (rule 4; not in `TYPED`).**
//!
//! - `SSXAudioSystem_SetAvalancheSound` (`0x0029def0`): its old frame has a private guest-stack
//!   out-record. `cAvalanche_getAvalancheDataByPosition` (`0x002da1c0`) writes the 32-byte
//!   proximity record at `sp+0` from the position vector the typed code places at `sp+0x20`, and
//!   the typed code then reads that record back (two `lq` pairs) and copies it into
//!   `self+0x6050..+0x606f`, where `CalcAvalancheVolume` and the pushed sound read it. Until the
//!   avalanche proximity query owns a typed result, the old body stays installed and this entry
//!   stays out of `TYPED`. The exact frontier is `cAvalanche_getAvalancheDataByPosition(sp,
//!   sp+0x20)` writing the out-record at `sp..sp+0x1f`, read back at `lq sp` / `lq sp+0x10` and
//!   stored to `self+0x6050`/`self+0x6060`; the only other guest-stack use is the dead
//!   doubleword stack round-trip of the `.rodata` constant at `0x004a36d0` (a plain unaligned
//!   read/write in the held typed body).
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers (apart from the
//! held entry's bridge frame), event delivery in the held release loop beyond the old back-edge
//! check, the stale argument/FPU register lanes left for callees that do not read them, and `v0`
//! leftovers of void functions. Kernel services: none (the sound work is guest calls).

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const IS_REPLAY_PLAYING: u32 = 0x0028_8ae0;
const FIND_RIDER: u32 = 0x0028_5d98;
const AVALANCHE_PROXIMITY: u32 = 0x002d_a1c0;
const CALC_AVALANCHE_VOLUME: u32 = 0x0029_e438;
const GET_CHANNEL_GAIN: u32 = 0x0028_7968;
const SNDPLAY_RADIUS_VANISH: u32 = 0x002a_9988;
const GET_CLOSEST_CAMERA: u32 = 0x0028_8a20;
const PLAY_PUSHED: u32 = 0x0029_06b8;
const BANK_MONITOR_STOP_HANDLE: u32 = 0x002a_d5f0;
const MEMSET: u32 = 0x0041_6210;
const GET_RACE_MAN: u32 = 0x0028_b1d8;
const ARCADE_SAY: u32 = 0x002a_3c00;

// --- Guest data. -------------------------------------------------------------------------------

/// `SSXAudioSystem`: the monitor (`+0`), push bank/sample array pointers (`+4`/`+8`), the sound
/// root holder (`+0x118`), the music-system vtable pointer (`+0x5558`), the mission-loop words
/// (`+0x5fd0`/`+0x5fd4`), the avalanche playing handle (`+0x5ff4`), the three slot ids
/// (`+0x6030..+0x6038`), the avalanche reference count (`+0x6040`), the copied avalanche data
/// (`+0x6050..+0x606f`), the active sound index (`+0x6070`).
const AUDIO_MONITOR: u32 = 0x0;
const AUDIO_PUSH_BANK: u32 = 0x4;
const AUDIO_PUSH_SAMPLE: u32 = 0x8;
const AUDIO_SND_ROOT: u32 = 0x118;
const AUDIO_MUSIC_VT: u32 = 0x5558;
const MISSION_HANDLE: u32 = 0x5fd0;
const MISSION_ACTIVE: u32 = 0x5fd4;
const AVALANCHE_PLAYING_HANDLE: u32 = 0x5ff4;
const AVALANCHE_SLOT_FIRST: u32 = 0x6038;
const AVALANCHE_REFCOUNT: u32 = 0x6040;
const AVALANCHE_DATA: u32 = 0x6050;
const AVALANCHE_INDEX: u32 = 0x6070;

/// `cRider`: the human/local audio flags.
const RIDER_HUMAN: u32 = 0x874;
const RIDER_LOCAL: u32 = 0x87c;

/// `cRider`/listener virtual base: the vtable pointer is at `+0x6c0`; the two methods used here
/// are slots `+0x28` (listener position) and `+0x38` (listener index).
const LISTENER_VT: u32 = 0x6c0;
const LISTENER_VT_SLOT_28: u32 = 0x28;
const LISTENER_VT_SLOT_38: u32 = 0x38;

/// `BankMonitor`/sound bank: the inline push queue at `+0x1d8` (queue count at `+0x1c` is the
/// monitor count `+0x1f4`), the 24-byte template at `+0x1dc`, the inline handle array at
/// `+0x1fc`, the per-entry tables at `+0x20`..`+0x84`, the owner arrays at `+0x214`, `+0x23c`,
/// `+0x24c`, and the avalanche callback vtable at `+0xab0` (slot `+0x18`).
const MONITOR_QUEUE: u32 = 0x1d8;
const MONITOR_TEMPLATE: u32 = 0x1dc;
const MONITOR_COUNT: u32 = 0x1f4;
const MONITOR_HANDLES: u32 = 0x1fc;
const QUEUE_RECORDS: u32 = 0x20;
const QUEUE_COUNT: u32 = 0x1c;
const QUEUE_TABLE_34: u32 = 0x34;
const QUEUE_TABLE_38: u32 = 0x38;
const QUEUE_TABLE_3C: u32 = 0x3c;
const QUEUE_TABLE_60: u32 = 0x60;
const QUEUE_TABLE_64: u32 = 0x64;
const QUEUE_TABLE_68: u32 = 0x68;
const QUEUE_TABLE_6C: u32 = 0x6c;
const QUEUE_TABLE_70: u32 = 0x70;
const QUEUE_TABLE_74: u32 = 0x74;
const QUEUE_TABLE_78: u32 = 0x78;
const QUEUE_TABLE_7C: u32 = 0x7c;
const QUEUE_TABLE_80: u32 = 0x80;
const QUEUE_TABLE_84: u32 = 0x84;
const OWNER_HANDLES: u32 = 0x214;
const OWNER_TABLE_23C: u32 = 0x23c;
const OWNER_TABLE_24C: u32 = 0x24c;
const AVALANCHE_VTABLE: u32 = 0xab0;
const AVALANCHE_VT_SLOT: u32 = 0x18;
const RECORD_SIZE: u32 = 0x18;

/// The 64-bit avalanche callback key in `.rodata`.
const AVALANCHE_CALLBACK_KEY: u32 = 0x004a_36d0;

/// The three GP-relative float constants of `CalcAvalancheVolume`.
const GP_AVALANCHE_K0: u32 = 0x4588;
const GP_AVALANCHE_K1: u32 = 0x4584;
const GP_AVALANCHE_K2: u32 = 0x4580;
const F32_100: u32 = 0x42c8_0000;
const F32_MINUS_ONE: u32 = 0xbf80_0000;
const F32_TWO: u32 = 0x4000_0000;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call `target` with whole 64-bit argument registers `a0..a3`, `t0..t3` (unspecified lanes
/// zeroed) and return the whole 64-bit `v0`.
fn call_words(c: &mut Cpu, target: u32, args: &[u64]) -> R<u64> {
    for i in 0..8 {
        c.g[A0 + i][0] = args.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` with a scratch frame of `size` bytes below `sp`, restoring `sp` on success.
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

/// `table[count] = value` with a fresh count/table-pointer read each time (the old body's
/// `lw count; lw ptr; shift; add; sw` sequence, including the 16-byte table's extra offset).
fn queue_store(
    c: &mut Cpu,
    monitor: u32,
    queue: u32,
    table: u32,
    shift: u32,
    extra: u32,
    value: u32,
) {
    let count = rd32(c, monitor.wrapping_add(MONITOR_COUNT));
    let base = rd32(c, queue.wrapping_add(table));
    let at = base
        .wrapping_add(count.wrapping_shl(shift))
        .wrapping_add(extra);
    wr32(c, at, value);
}

/// The shared inline voice-push prologue: bump the monitor queue count, copy the 24-byte
/// template into the new record, clear the handle and side tables, clear the 8-byte delay slot
/// with `memset`, then fill the option words (`0x60`..`0x7c`; volume 100, pan 90, 50, 127,
/// priority 1). Returns after the stores; the `a3` passed to `memset` is the old body's
/// `table38[count]` address.
fn push_common_entry(c: &mut Cpu, monitor: u32) -> R<()> {
    let queue = monitor.wrapping_add(MONITOR_QUEUE);
    let bumped = rd32(c, monitor.wrapping_add(MONITOR_COUNT)).wrapping_add(1);
    wr32(c, monitor.wrapping_add(MONITOR_COUNT), bumped);
    let count = rd32(c, monitor.wrapping_add(MONITOR_COUNT));
    let records = rd32(c, queue.wrapping_add(QUEUE_RECORDS));
    let dest = records.wrapping_add(count.wrapping_mul(RECORD_SIZE));
    let q0 = Addr(monitor.wrapping_add(MONITOR_TEMPLATE)).read_u64_unaligned(c);
    let q1 = Addr(monitor.wrapping_add(MONITOR_TEMPLATE + 8)).read_u64_unaligned(c);
    let q2 = Addr(monitor.wrapping_add(MONITOR_TEMPLATE + 0x10)).read_u64_unaligned(c);
    Addr(dest).write_u64_unaligned(c, q0);
    Addr(dest.wrapping_add(8)).write_u64_unaligned(c, q1);
    Addr(dest.wrapping_add(0x10)).write_u64_unaligned(c, q2);
    // Inline handle array entry = 0.
    let count = rd32(c, monitor.wrapping_add(MONITOR_COUNT));
    wr32(
        c,
        monitor
            .wrapping_add(MONITOR_HANDLES)
            .wrapping_add(count.wrapping_shl(2)),
        0,
    );
    // Table 0x34 entry = 0.
    queue_store(c, monitor, queue, QUEUE_TABLE_34, 2, 0, 0);
    // Table 0x38 entry = sign-extended first byte of the new record.
    let count_a = rd32(c, monitor.wrapping_add(MONITOR_COUNT));
    let count_b = rd32(c, monitor.wrapping_add(MONITOR_COUNT));
    let records_38 = rd32(c, queue.wrapping_add(QUEUE_RECORDS));
    let table38 = rd32(c, queue.wrapping_add(QUEUE_TABLE_38));
    let first = c.lb(records_38.wrapping_add(count_b.wrapping_mul(RECORD_SIZE))) as u32;
    let dst38 = table38.wrapping_add(count_a.wrapping_shl(2));
    wr32(c, dst38, first);
    // Table 0x3c entry = 0.
    queue_store(c, monitor, queue, QUEUE_TABLE_3C, 2, 0, 0);
    // memset(&queue->slots[count] (8 bytes at queue+0x40), 0, 8).
    let count = rd32(c, monitor.wrapping_add(MONITOR_COUNT));
    let slot = queue.wrapping_add(count.wrapping_shl(3)).wrapping_add(0x40);
    gcall(c, MEMSET, [slot, 0, 8, dst38])?;
    for off in [
        QUEUE_TABLE_60,
        QUEUE_TABLE_64,
        QUEUE_TABLE_68,
        QUEUE_TABLE_6C,
    ] {
        queue_store(c, monitor, queue, off, 2, 0, 0);
    }
    queue_store(c, monitor, queue, QUEUE_TABLE_70, 4, 4, 0);
    queue_store(c, monitor, queue, QUEUE_TABLE_70, 4, 0, 100);
    queue_store(c, monitor, queue, QUEUE_TABLE_70, 4, 8, 90);
    queue_store(c, monitor, queue, QUEUE_TABLE_70, 4, 0xc, 50);
    queue_store(c, monitor, queue, QUEUE_TABLE_74, 2, 0, 0);
    queue_store(c, monitor, queue, QUEUE_TABLE_80, 2, 0, 0);
    queue_store(c, monitor, queue, QUEUE_TABLE_84, 2, 0, 0);
    queue_store(c, monitor, queue, QUEUE_TABLE_78, 2, 0, 127);
    queue_store(c, monitor, queue, QUEUE_TABLE_7C, 2, 0, 1);
    Ok(())
}

/// Push and play one voice of bank 9 with the given sample on `this`'s monitor queue: the
/// common push entry, `pushBank[count] = 0`, `pushSample[count] = sample`, the channel gain
/// pointer from `GetChannelGainPtr(this, 9, 0)` stored into the root monitor's gain array, and
/// `Audio_PlayPushedSound(this, owner, gains, sample_table)`. The old body's explicit lanes are
/// passed in full (`a3` = push-sample table pointer on the gain call).
fn push_voice_and_play(c: &mut Cpu, this: u32, sample: u32) -> R<()> {
    let monitor = rd32(c, this.wrapping_add(AUDIO_MONITOR));
    push_common_entry(c, monitor)?;
    // sys->pushBank[count] = 0; sys->pushSample[count] = sample.
    let monitor_b = rd32(c, this.wrapping_add(AUDIO_MONITOR));
    let push_bank = rd32(c, this.wrapping_add(AUDIO_PUSH_BANK));
    let count = rd32(c, monitor_b.wrapping_add(MONITOR_COUNT));
    wr32(c, push_bank.wrapping_add(count.wrapping_shl(2)), 0);
    let monitor_s = rd32(c, this.wrapping_add(AUDIO_MONITOR));
    let push_sample_tbl = rd32(c, this.wrapping_add(AUDIO_PUSH_SAMPLE));
    let count = rd32(c, monitor_s.wrapping_add(MONITOR_COUNT));
    wr32(
        c,
        push_sample_tbl.wrapping_add(count.wrapping_shl(2)),
        sample,
    );
    // The holder cell is read before the gain call; the gain call returns the pointer stored in
    // the root monitor's handle array.
    let holder = rd32(c, this.wrapping_add(AUDIO_SND_ROOT));
    let gain = gcall(c, GET_CHANNEL_GAIN, [this, 9, 0, push_sample_tbl])?;
    let owner = rd32(c, holder);
    let count = rd32(c, owner.wrapping_add(MONITOR_COUNT));
    let handles = rd32(c, owner.wrapping_add(OWNER_HANDLES));
    wr32(c, handles.wrapping_add(count.wrapping_shl(2)), gain);
    gcall(c, PLAY_PUSHED, [this, owner, handles, push_sample_tbl])?;
    Ok(())
}

// --- SSXAudioSystem_OnMissionStart (0x29d8e0). -------------------------------------------------

/// `void SSXAudioSystem_OnMissionStart(SSXAudioSystem* self)` (0x29d8e0): when a mission loop
/// effect is pending (`+0x5fd4`), invoke the music-system vtable slot 0x20 with the adjusted
/// `self+0x118` object, event `0x27` and the object pointer, then clear `+0x5fd0`/`+0x5fd4`;
/// push and play voice sample `0x6d` of bank 9; then call `GetRaceMan()` and
/// `ArcadeSay20A8(self, raceMan->+0x28, 1)`.
pub fn ssx_audio_system_on_mission_start(c: &mut Cpu, this: u32) -> R<()> {
    if rd32(c, this.wrapping_add(MISSION_ACTIVE)) != 0 {
        let vt = rd32(c, this.wrapping_add(AUDIO_MUSIC_VT));
        let obj = this.wrapping_add(AUDIO_SND_ROOT);
        let delta = c.lh(vt.wrapping_add(0x20)) as u32;
        let target = rd32(c, vt.wrapping_add(0x24));
        let method_this = obj.wrapping_add(delta);
        gcall(c, target, [method_this, 0x27, obj])?;
        wr32(c, this.wrapping_add(MISSION_HANDLE), 0);
        wr32(c, this.wrapping_add(MISSION_ACTIVE), 0);
    }
    push_voice_and_play(c, this, 0x6d)?;
    let race = gcall(c, GET_RACE_MAN, [])?;
    let rider = rd32(c, race.wrapping_add(0x28));
    gcall(c, ARCADE_SAY, [this, rider, 1])?;
    Ok(())
}

// --- SSXAudioSystem_PlayHandplantSfx (0x29dc48). -----------------------------------------------

/// `void SSXAudioSystem_PlayHandplantSfx(SSXAudioSystem* self, cRider* rider)` (0x29dc48): when
/// the rider's `+0x874` and `+0x87c` words are both nonzero, push and play voice sample `0x61`
/// of bank 9 on the monitor queue.
pub fn ssx_audio_system_play_handplant_sfx(c: &mut Cpu, this: u32, rider: u32) -> R<()> {
    if rd32(c, rider.wrapping_add(RIDER_HUMAN)) == 0 {
        return Ok(());
    }
    if rd32(c, rider.wrapping_add(RIDER_LOCAL)) == 0 {
        return Ok(());
    }
    push_voice_and_play(c, this, 0x61)
}

// --- SSXAudioSystem_SetAvalancheSound (0x29def0, held rule 4). --------------------------------

/// `void SSXAudioSystem_SetAvalancheSound(SSXAudioSystem* self, int on)` (0x29def0): reference
/// counted avalanche rumble. `on != 0` raises the count at `self+0x6040`; the first user creates
/// the voice (choosing listener `FindRider(self, replay ? 0 : -1)`, querying its proximity data,
/// pushing bank 8/sample 2 with priority 1, reading the volume from `CalcAvalancheVolume`, and
/// storing the playing handle at `self+0x5ff4`). `on == 0` lowers the count; the last user stops
/// the handle through `BankMonitor_StopHandle(self+0x118's monitor queue, handle, 1, f12=2.0)`,
/// calls the avalanche callback vtable slot `+0x18` with the `.rodata` key and clears the three
/// slot ids at `self+0x6038..`.
///
/// Held under Rule 4: see the module note for the legacy guest-stack out-record at `sp..sp+0x1f`.
pub fn ssx_audio_system_set_avalanche_sound(c: &mut Cpu, this: u32, on: u64) -> R<()> {
    if on != 0 {
        let count = rd32(c, this.wrapping_add(AVALANCHE_REFCOUNT));
        let new_count = count.wrapping_add(1);
        wr32(c, this.wrapping_add(AVALANCHE_REFCOUNT), new_count);
        if new_count != 1 {
            return Ok(());
        }
        return with_stack(c, 0xd0, |c, frame| {
            let replay = call_words(c, IS_REPLAY_PLAYING, &[sx(this), on])?;
            let find_arg: u64 = if replay == 0 { u64::MAX } else { 0 };
            let fp = call_words(c, FIND_RIDER, &[sx(this), find_arg])? as u32;
            let vt_base = fp.wrapping_add(LISTENER_VT);
            // First listener virtual call (slot 0x38), then the active sound index store.
            let vt1 = rd32(c, fp.wrapping_add(LISTENER_VT));
            let delta1 = c.lh(vt1.wrapping_add(LISTENER_VT_SLOT_38)) as u32;
            let target1 = rd32(c, vt1.wrapping_add(LISTENER_VT_SLOT_38 + 4));
            let method1 = vt_base.wrapping_add(delta1);
            let index = call_words(c, target1, &[sx(method1)])? as u32;
            wr32(c, this.wrapping_add(AVALANCHE_INDEX), index);
            // Second listener virtual call (slot 0x28), whose result points at the 3-float
            // position copied to the stack input vector at frame+0x20.
            let vt2 = rd32(c, fp.wrapping_add(LISTENER_VT));
            let delta2 = c.lh(vt2.wrapping_add(LISTENER_VT_SLOT_28)) as u32;
            let target2 = rd32(c, vt2.wrapping_add(LISTENER_VT_SLOT_28 + 4));
            let method2 = vt_base.wrapping_add(delta2);
            let vec = call_words(c, target2, &[sx(method2)])? as u32;
            let f1 = rd32(c, vec);
            wr32(c, frame.wrapping_add(0x20), f1);
            let f0 = rd32(c, vec.wrapping_add(4));
            wr32(c, frame.wrapping_add(0x24), f0);
            let f2 = rd32(c, vec.wrapping_add(8));
            wr32(c, frame.wrapping_add(0x28), f2);
            // Legacy proximity query: writes the 32-byte out-record at frame..frame+0x1f.
            let _ = call_words(
                c,
                AVALANCHE_PROXIMITY,
                &[sx(frame), sx(frame.wrapping_add(0x20))],
            )?;
            let lo = c.bus.read128(frame);
            let hi = c.bus.read128(frame.wrapping_add(0x10));
            let monitor = rd32(c, this.wrapping_add(AUDIO_MONITOR));
            let pos_ptr = this.wrapping_add(AVALANCHE_DATA);
            c.bus.write128(pos_ptr, lo);
            c.bus.write128(pos_ptr.wrapping_add(0x10), hi);
            push_common_entry(c, monitor)?;
            // Push bank 8 / sample 2.
            let monitor_b = rd32(c, this.wrapping_add(AUDIO_MONITOR));
            let push_bank = rd32(c, this.wrapping_add(AUDIO_PUSH_BANK));
            let count = rd32(c, monitor_b.wrapping_add(MONITOR_COUNT));
            wr32(c, push_bank.wrapping_add(count.wrapping_shl(2)), 8);
            let monitor_s = rd32(c, this.wrapping_add(AUDIO_MONITOR));
            let push_sample = rd32(c, this.wrapping_add(AUDIO_PUSH_SAMPLE));
            let count = rd32(c, monitor_s.wrapping_add(MONITOR_COUNT));
            wr32(c, push_sample.wrapping_add(count.wrapping_shl(2)), 2);
            // CalcAvalancheVolume(self, self+0x6050); the old body leaves the sample-table
            // pointer in a2 and 0x5a in a3.
            let holder = rd32(c, this.wrapping_add(AUDIO_SND_ROOT));
            let volume = gcall(c, CALC_AVALANCHE_VOLUME, [this, pos_ptr, push_sample, 0x5a])?;
            // Store the volume into the root monitor queue's table38[count], then clamp it into
            // the record's volume byte.
            let owner = rd32(c, holder);
            let count = rd32(c, owner.wrapping_add(MONITOR_COUNT));
            let oq = owner.wrapping_add(MONITOR_QUEUE);
            let table38_0 = rd32(c, oq.wrapping_add(QUEUE_TABLE_38));
            wr32(c, table38_0.wrapping_add(count.wrapping_shl(2)), volume);
            let count_a = rd32(c, owner.wrapping_add(MONITOR_COUNT));
            let count_b = rd32(c, oq.wrapping_add(QUEUE_COUNT));
            let table38 = rd32(c, oq.wrapping_add(QUEUE_TABLE_38));
            let rec_off = count_a.wrapping_mul(RECORD_SIZE);
            let records = rd32(c, oq.wrapping_add(QUEUE_RECORDS));
            let at = table38.wrapping_add(count_b.wrapping_shl(2));
            let vol_word = c.lw(at);
            let record_ptr = records.wrapping_add(rec_off);
            let byte: u32;
            if (vol_word as i64) >= 127 {
                let at2 =
                    table38.wrapping_add(rd32(c, oq.wrapping_add(QUEUE_COUNT)).wrapping_shl(2));
                if (c.lw(at2) as i64) < 127 {
                    let at3 =
                        table38.wrapping_add(rd32(c, oq.wrapping_add(QUEUE_COUNT)).wrapping_shl(2));
                    byte = c.lbu(at3) as u32;
                } else {
                    byte = 0x7f;
                }
            } else {
                let at2 =
                    table38.wrapping_add(rd32(c, oq.wrapping_add(QUEUE_COUNT)).wrapping_shl(2));
                if (c.lw(at2) as i64) < 0 {
                    byte = 0;
                } else {
                    let at3 =
                        table38.wrapping_add(rd32(c, oq.wrapping_add(QUEUE_COUNT)).wrapping_shl(2));
                    if (c.lw(at3) as i64) < 127 {
                        let at4 = table38
                            .wrapping_add(rd32(c, oq.wrapping_add(QUEUE_COUNT)).wrapping_shl(2));
                        byte = c.lbu(at4) as u32;
                    } else {
                        byte = 0x7f;
                    }
                }
            }
            c.sb(record_ptr, byte as u64);
            // Channel gain pointer (channel 5, index 0); a3 = the owner queue's table38 ptr.
            let holder2 = rd32(c, this.wrapping_add(AUDIO_SND_ROOT));
            let gain = gcall(c, GET_CHANNEL_GAIN, [this, 5, 0, table38])?;
            let owner2 = rd32(c, holder2);
            c.f[13] = F32_MINUS_ONE;
            c.f[12] = F32_100;
            let count = rd32(c, owner2.wrapping_add(MONITOR_COUNT));
            let handles = rd32(c, owner2.wrapping_add(OWNER_HANDLES));
            wr32(c, handles.wrapping_add(count.wrapping_shl(2)), gain);
            let holder3 = rd32(c, this.wrapping_add(AUDIO_SND_ROOT));
            let owner3 = rd32(c, holder3);
            let count = rd32(c, owner3.wrapping_add(MONITOR_COUNT));
            wr32(
                c,
                owner3
                    .wrapping_add(count.wrapping_shl(2))
                    .wrapping_add(MONITOR_HANDLES),
                pos_ptr,
            );
            let holder4 = rd32(c, this.wrapping_add(AUDIO_SND_ROOT));
            let owner4 = rd32(c, holder4);
            let params = owner4.wrapping_add(MONITOR_QUEUE);
            gcall(c, SNDPLAY_RADIUS_VANISH, [params, handles, 0, table38])?;
            // Copy the callback key from .rodata into the new queue slot at owner+0x1d8 +
            // 0x40 + 8*count.
            let holder5 = rd32(c, this.wrapping_add(AUDIO_SND_ROOT));
            let owner5 = rd32(c, holder5);
            let key = Addr(AVALANCHE_CALLBACK_KEY).read_u64_unaligned(c);
            let count = rd32(c, owner5.wrapping_add(MONITOR_COUNT));
            let slot = owner5
                .wrapping_add(MONITOR_QUEUE)
                .wrapping_add(count.wrapping_shl(3))
                .wrapping_add(0x40);
            Addr(slot).write_u64_unaligned(c, key);
            // Closest camera query; its handle goes into owner table 0x23c[count], and 1 into
            // table 0x24c[count], then play the pushed sound and remember the handle.
            let holder6 = rd32(c, this.wrapping_add(AUDIO_SND_ROOT));
            let cam = gcall(c, GET_CLOSEST_CAMERA, [this, fp, owner5, 0x004a_0000])?;
            let owner6 = rd32(c, holder6);
            let count = rd32(c, owner6.wrapping_add(MONITOR_COUNT));
            let table23c = rd32(c, owner6.wrapping_add(OWNER_TABLE_23C));
            wr32(c, table23c.wrapping_add(count.wrapping_shl(2)), cam);
            let holder7 = rd32(c, this.wrapping_add(AUDIO_SND_ROOT));
            let owner7 = rd32(c, holder7);
            let count = rd32(c, owner7.wrapping_add(MONITOR_COUNT));
            let table24c = rd32(c, owner7.wrapping_add(OWNER_TABLE_24C));
            wr32(c, table24c.wrapping_add(count.wrapping_shl(2)), 1);
            let played = gcall(c, PLAY_PUSHED, [this, table24c, owner6, 1])?;
            wr32(c, this.wrapping_add(AVALANCHE_PLAYING_HANDLE), played);
            Ok(())
        });
    }
    // Release path.
    let count = rd32(c, this.wrapping_add(AVALANCHE_REFCOUNT));
    let new_count = count.wrapping_sub(1);
    wr32(c, this.wrapping_add(AVALANCHE_REFCOUNT), new_count);
    if new_count != 0 {
        return Ok(());
    }
    let holder = rd32(c, this.wrapping_add(AUDIO_SND_ROOT));
    let handle = rd32(c, this.wrapping_add(AVALANCHE_PLAYING_HANDLE));
    let owner = rd32(c, holder);
    c.f[12] = F32_TWO;
    gcall(
        c,
        BANK_MONITOR_STOP_HANDLE,
        [owner.wrapping_add(MONITOR_QUEUE), handle, 1],
    )?;
    let holder2 = rd32(c, this.wrapping_add(AUDIO_SND_ROOT));
    let key = Addr(AVALANCHE_CALLBACK_KEY).read_u64_unaligned(c);
    let owner2 = rd32(c, holder2);
    let vt = rd32(c, owner2.wrapping_add(AVALANCHE_VTABLE));
    let params = owner2.wrapping_add(MONITOR_QUEUE);
    let delta = c.lh(vt.wrapping_add(AVALANCHE_VT_SLOT)) as u32;
    let target = rd32(c, vt.wrapping_add(AVALANCHE_VT_SLOT + 4));
    call_words(
        c,
        target,
        &[sx(params.wrapping_add(delta)), key, sx(target), 0],
    )?;
    // Clear the three slot ids with -1 (the old loop writes 0x6038, 0x6034, 0x6030).
    let mut v0: u32 = 2;
    let mut v1 = this.wrapping_add(AVALANCHE_SLOT_FIRST);
    loop {
        wr32(c, v1, 0xffff_ffff);
        v0 = v0.wrapping_sub(1);
        let more = (sx(v0) as i64) >= 0;
        v1 = v1.wrapping_sub(4);
        if more {
            if event_due(c) {
                deliver_event_here(c, 0x0029_e3e8);
            }
        } else {
            break;
        }
    }
    Ok(())
}

// --- SSXAudioSystem_CalcAvalancheVolume (0x29e438). --------------------------------------------

/// `int SSXAudioSystem_CalcAvalancheVolume(void* self, Avalanche* a)` (0x29e438): the avalanche
/// sound volume from the float fields at `a+0x10` and `a+0x14` and the three GP-relative float
/// constants (`100 - (a+0x14)*k0`, then `* k1 * (a+0x10) * k2`), converted to int and clamped to
/// 0..127. All FPU operations use the PS2 helpers; the old body's int/float round trip is kept.
pub fn ssxaudio_calc_avalanche_volume(c: &mut Cpu, _self: u32, a: u32) -> u32 {
    let gp = c.g[GP][0] as u32;
    let k0 = FpuF32(rd32(c, gp.wrapping_sub(GP_AVALANCHE_K0)));
    let k1 = FpuF32(rd32(c, gp.wrapping_sub(GP_AVALANCHE_K1)));
    let k2 = FpuF32(rd32(c, gp.wrapping_sub(GP_AVALANCHE_K2)));
    let x14 = FpuF32(rd32(c, a.wrapping_add(0x14)));
    let x10 = FpuF32(rd32(c, a.wrapping_add(0x10)));
    let mut f1 = FpuF32(F32_100) - x14 * k0;
    f1 = f1 * k1;
    f1 = f1 * x10;
    let f0 = f1 * k2;
    let raw = f0.to_i32();
    let mut v: i64 = sx(raw as u32) as i64;
    if v >= 128 {
        v = 0x7f;
    }
    if !(v > -1) {
        v = 0;
    }
    FpuF32::from_i32(v as i32).to_i32() as u32
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ssx_audio_system_on_mission_start(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_on_mission_start(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_ssx_audio_system_play_handplant_sfx(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_play_handplant_sfx(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

#[allow(dead_code)]
fn a_ssx_audio_system_set_avalanche_sound(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_set_avalanche_sound(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_ssxaudio_calc_avalanche_volume(c: &mut Cpu) {
    let v = ssxaudio_calc_avalanche_volume(c, arg(c, 0), arg(c, 1));
    set_ret(c, v);
    ret(c);
}

/// The replacements of this unit: (address, adapter, name). `SSXAudioSystem_SetAvalancheSound`
/// is held (rule 4: the legacy `0x002da1c0` guest-stack out-record), so its entry is not
/// installed yet.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0029_d8e0,
        a_ssx_audio_system_on_mission_start,
        "SSXAudioSystem_OnMissionStart",
    ),
    (
        0x0029_dc48,
        a_ssx_audio_system_play_handplant_sfx,
        "SSXAudioSystem_PlayHandplantSfx",
    ),
    (
        0x0029_e438,
        a_ssxaudio_calc_avalanche_volume,
        "SSXAudioSystem_CalcAvalancheVolume",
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

    const GATE: u32 = DATA + 0x24c0;
    const MAGIC: u32 = 0x5e20_003d;

    // Configuration/result words: DATA + 0x10000 .. 0x10400.
    const CFG: u32 = DATA + 0x10000;
    const CFG_GAIN: u32 = CFG + 0x00;
    const CFG_GAIN_MUTATE: u32 = CFG + 0x04;
    const CFG_HOLDER: u32 = CFG + 0x08;
    const CFG_ALT_OWNER: u32 = CFG + 0x0c;
    const CFG_THIS: u32 = CFG + 0x10;
    const CFG_ALT_HOLDER: u32 = CFG + 0x14;
    const CFG_PLAY: u32 = CFG + 0x18;
    const CFG_RACE: u32 = CFG + 0x1c;
    const CFG_REPLAY: u32 = CFG + 0x20;
    const CFG_FP: u32 = CFG + 0x24;
    const CFG_CAM: u32 = CFG + 0x28;
    const CFG_OUT: u32 = CFG + 0x40;
    const CFG_JOURNAL: u32 = CFG + 0x80;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn reset_cfg(c: &mut Cpu) {
        for i in 0..(0x400u32 / 4) {
            put32(c, CFG + 4 * i, 0);
        }
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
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
        fake_memset s15 OVERRIDE_00416210 f_00416210__generated |c| {
            let dst = c.g[A0][0] as u32;
            let val = c.g[A1][0] as u8;
            let len = c.g[A2][0] as u32;
            for i in 0..len.min(0x100) {
                c.bus.write8(dst.wrapping_add(i), val);
            }
            answer(c, dst)
        };
        fake_gain s07 OVERRIDE_00287968 f_00287968__generated |c| {
            let v = c.bus.read32(CFG_GAIN);
            let mode = c.bus.read32(CFG_GAIN_MUTATE);
            if mode == 1 {
                let holder = c.bus.read32(CFG_HOLDER);
                let alt = c.bus.read32(CFG_ALT_OWNER);
                c.bus.write32(holder, alt);
            } else if mode == 2 {
                let this = c.bus.read32(CFG_THIS);
                let alt_holder = c.bus.read32(CFG_ALT_HOLDER);
                c.bus.write32(this.wrapping_add(AUDIO_SND_ROOT), alt_holder);
            }
            answer(c, v)
        };
        fake_play_pushed s07 OVERRIDE_002906B8 f_002906b8__generated |c| {
            let v = c.bus.read32(CFG_PLAY);
            c.g[A0][0] = 0;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            answer(c, v)
        };
        fake_get_race_man s07 OVERRIDE_0028B1D8 f_0028b1d8__generated |c| {
            let v = c.bus.read32(CFG_RACE);
            answer(c, v)
        };
        fake_arcade_say s08 OVERRIDE_002A3C00 f_002a3c00__generated |c| answer(c, 0);
        fake_replay s07 OVERRIDE_00288AE0 f_00288ae0__generated |c| {
            let v = c.bus.read32(CFG_REPLAY);
            answer(c, v)
        };
        fake_find_rider s07 OVERRIDE_00285D98 f_00285d98__generated |c| {
            let v = c.bus.read32(CFG_FP);
            c.g[V0][0] = sx(v);
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_proximity s09 OVERRIDE_002DA1C0 f_002da1c0__generated |c| {
            let out = c.g[A0][0] as u32;
            let pos = c.g[A1][0] as u32;
            for i in 0..3u32 {
                let v = c.bus.read32(pos.wrapping_add(4 * i));
                c.bus.write32(CFG_JOURNAL.wrapping_add(4 * i), v);
            }
            for i in 0..8u32 {
                let v = c.bus.read32(CFG_OUT.wrapping_add(4 * i));
                c.bus.write32(out.wrapping_add(4 * i), v);
            }
            answer(c, 0)
        };
        fake_sndplay_radius s08 OVERRIDE_002A9988 f_002a9988__generated |c| answer(c, 0);
        fake_closest_camera s07 OVERRIDE_00288A20 f_00288a20__generated |c| {
            let v = c.bus.read32(CFG_CAM);
            answer(c, v)
        };
        fake_stop_handle s08 OVERRIDE_002AD5F0 f_002ad5f0__generated |c| answer(c, 0);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416210),
                fake_memset,
                prev_cell(fake_memset),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00287968),
                fake_gain,
                prev_cell(fake_gain),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_002906B8),
                fake_play_pushed,
                prev_cell(fake_play_pushed),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_0028B1D8),
                fake_get_race_man,
                prev_cell(fake_get_race_man),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A3C00),
                fake_arcade_say,
                prev_cell(fake_arcade_say),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00288AE0),
                fake_replay,
                prev_cell(fake_replay),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00285D98),
                fake_find_rider,
                prev_cell(fake_find_rider),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002DA1C0),
                fake_proximity,
                prev_cell(fake_proximity),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A9988),
                fake_sndplay_radius,
                prev_cell(fake_sndplay_radius),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00288A20),
                fake_closest_camera,
                prev_cell(fake_closest_camera),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AD5F0),
                fake_stop_handle,
                prev_cell(fake_stop_handle),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn base(c: &mut Cpu, seed: u32, salt: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ salt as u64, 0);
        arm(c);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        reset_cfg(c);
        r
    }

    // --- SSXAudioSystem_CalcAvalancheVolume (0x29e438). -----------------------------------------

    const C_AVALANCHE: u32 = DATA + 0x20000;
    const C_RESULT: u32 = DATA + 0x10000;

    fn setup_calc(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0029_e438, 0);
        c.pc = 0x0029_e438;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        // Constants: k0 = 0, k1 = k2 = 1.0 -> volume = trunc(100 * x10).
        c.bus.write32(GAME_GP.wrapping_sub(GP_AVALANCHE_K0), 0);
        c.bus
            .write32(GAME_GP.wrapping_sub(GP_AVALANCHE_K1), 0x3f80_0000);
        c.bus
            .write32(GAME_GP.wrapping_sub(GP_AVALANCHE_K2), 0x3f80_0000);
        let (x10, x14) = match seed % 12 {
            0 => (0xbd4c_cccd, 0u32), // -0.05 -> clamp 0
            1 => (0x0000_0000, 0),    // 0
            2 => (0x3f00_0000, 0),    // 50
            3 => (0x3f7f_0000, 0),    // ~126.5 -> 126
            4 => (0x3fa2_8f5c, 0),    // ~127.0
            5 => (0x4000_0000, 0),    // 200 -> clamp 127
            6 => (0x8000_0000, 0),    // -0.0
            7 => (0x7f80_0000, 0),    // exponent-255 edge
            8 => (r.edge_f32(), r.edge_f32()),
            9 => (r.f32(2.0), r.f32(1.0)),
            10 => (0xffff_ffff, 0),
            _ => (r.edge_f32(), 0),
        };
        c.bus.write32(C_AVALANCHE.wrapping_add(0x10), x10);
        c.bus.write32(C_AVALANCHE.wrapping_add(0x14), x14);
        c.f[12] = r.next_u32();
        c.f[13] = r.next_u32();
        c.g[A0][0] = sx(DATA + 0x21000);
        c.g[A1][0] = sx(C_AVALANCHE);
        c.bus.write64(C_RESULT, 0);
    }

    fn old_calc(c: &mut Cpu) {
        ssx3_ee::s08::f_0029e438__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(C_RESULT, v);
    }

    fn new_calc(c: &mut Cpu) {
        a_ssxaudio_calc_avalanche_volume(c);
        let v = c.g[V0][0];
        c.bus.write64(C_RESULT, v);
    }

    // Branches: x10 negative -> 0 (lower clamp), 0/50/126 -> kept (the <127 and >=0 paths),
    // 127 -> 127 (upper clamp boundary), 200 -> 127, exponent-255/random edge bit patterns;
    // negative/zero/high-bit x14 with k0 = 0; both the 128 comparison and the -1 comparison.
    #[test]
    fn ssxaudio_calc_avalanche_volume_boundary() {
        fakes::boundary_mapped(
            old_calc,
            new_calc,
            120,
            &|c, seed| setup_calc(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    // --- Shared voice-world fixture for OnMissionStart / PlayHandplantSfx. -----------------------

    // This object spans +0..+0x6070 (DATA+0x20000..+0x26100).
    const W_THIS: u32 = DATA + 0x20000;
    const W_MON: u32 = DATA + 0x28000;
    const W_ALT_MON: u32 = DATA + 0x29000;
    const W_HOLDER: u32 = DATA + 0x2a000;
    const W_ALT_HOLDER: u32 = DATA + 0x2a040;
    const W_PUSH_BANK: u32 = DATA + 0x2a100;
    const W_PUSH_SAMPLE: u32 = DATA + 0x2a200;
    const W_RIDER: u32 = DATA + 0x2b000;
    const W_RACE: u32 = DATA + 0x2c000;
    const W_VT: u32 = DATA + 0x2c100;
    const W_TABLES: u32 = DATA + 0x30000;
    const W_TABLES_ALT: u32 = DATA + 0x32000;
    const W_FP: u32 = DATA + 0x34000;
    const W_VT_FP: u32 = DATA + 0x34800;
    const W_VT_AV: u32 = DATA + 0x34900;
    const W_JOURNAL: u32 = DATA + 0x35000;

    const W_COUNT_INIT: u32 = CFG + 0x200;

    fn init_bank(c: &mut Cpu, base: u32, tables: u32, count: u32) {
        put32(c, base.wrapping_add(MONITOR_COUNT), count);
        let q = base.wrapping_add(MONITOR_QUEUE);
        let ptrs = [
            (QUEUE_RECORDS, 0x000),
            (QUEUE_TABLE_34, 0x400),
            (QUEUE_TABLE_38, 0x500),
            (QUEUE_TABLE_3C, 0x600),
            (QUEUE_TABLE_60, 0x700),
            (QUEUE_TABLE_64, 0x800),
            (QUEUE_TABLE_68, 0x900),
            (QUEUE_TABLE_6C, 0xa00),
            (QUEUE_TABLE_70, 0xb00),
            (QUEUE_TABLE_74, 0xc00),
            (QUEUE_TABLE_78, 0xd00),
            (QUEUE_TABLE_7C, 0xe00),
            (QUEUE_TABLE_80, 0xf00),
            (QUEUE_TABLE_84, 0x1000),
        ];
        for (off, toff) in ptrs {
            put32(c, q.wrapping_add(off), tables.wrapping_add(toff));
        }
        put32(
            c,
            base.wrapping_add(OWNER_HANDLES),
            tables.wrapping_add(0x1100),
        );
        put32(
            c,
            base.wrapping_add(OWNER_TABLE_23C),
            tables.wrapping_add(0x1200),
        );
        put32(
            c,
            base.wrapping_add(OWNER_TABLE_24C),
            tables.wrapping_add(0x1300),
        );
        put32(c, base.wrapping_add(AVALANCHE_VTABLE), W_VT_AV);
    }

    fn fill_voice_world(c: &mut Cpu, r: &mut Rng, seed: u32, with_race: bool) {
        fill(c, r, W_THIS, 0x6100 / 4);
        fill(c, r, W_MON, 0x1000 / 4);
        fill(c, r, W_ALT_MON, 0x1000 / 4);
        fill(c, r, W_HOLDER, 0x10 / 4);
        fill(c, r, W_ALT_HOLDER, 0x10 / 4);
        fill(c, r, W_PUSH_BANK, 0x40 / 4);
        fill(c, r, W_PUSH_SAMPLE, 0x40 / 4);
        fill(c, r, W_RIDER, 0x900 / 4);
        fill(c, r, W_RACE, 0x80 / 4);
        fill(c, r, W_VT, 0x40 / 4);
        fill(c, r, W_TABLES, 0x1800 / 4);
        fill(c, r, W_TABLES_ALT, 0x1800 / 4);
        fill(c, r, W_FP, 0x800 / 4);
        fill(c, r, W_VT_FP, 0x80 / 4);
        fill(c, r, W_VT_AV, 0x80 / 4);
        fill(c, r, W_JOURNAL, 0x100 / 4);

        let count = (seed % 4) as u32;
        put32(c, W_COUNT_INIT, count);
        put32(c, W_THIS.wrapping_add(AUDIO_MONITOR), W_MON);
        put32(c, W_THIS.wrapping_add(AUDIO_PUSH_BANK), W_PUSH_BANK);
        put32(c, W_THIS.wrapping_add(AUDIO_PUSH_SAMPLE), W_PUSH_SAMPLE);
        put32(c, W_THIS.wrapping_add(AUDIO_SND_ROOT), W_HOLDER);
        put32(c, W_HOLDER, W_MON);
        put32(c, W_ALT_HOLDER, W_ALT_MON);
        put32(c, W_THIS.wrapping_add(AVALANCHE_REFCOUNT), 0);
        put32(
            c,
            W_THIS.wrapping_add(AVALANCHE_PLAYING_HANDLE),
            r.next_u32(),
        );
        put32(c, W_THIS.wrapping_add(MISSION_HANDLE), r.next_u32());
        put32(
            c,
            W_THIS.wrapping_add(MISSION_ACTIVE),
            if seed % 4 == 1 {
                0
            } else {
                1 + r.next_u32() % 3
            },
        );
        init_bank(c, W_MON, W_TABLES, count);
        init_bank(c, W_ALT_MON, W_TABLES_ALT, (count + 1) % 4);
        // FP listener vtable slots.
        put32(c, W_FP.wrapping_add(LISTENER_VT), W_VT_FP);
        let d1 = (r.next_u32() as i16 as i32 & !3) as u16;
        let d2 = (r.next_u32() as i16 as i32 & !3) as u16;
        c.bus.write16(W_VT_FP.wrapping_add(0x28), d2);
        put32(
            c,
            W_VT_FP.wrapping_add(0x2c),
            fakes::FAKE.wrapping_add(0x20),
        );
        c.bus.write16(W_VT_FP.wrapping_add(0x38), d1);
        put32(
            c,
            W_VT_FP.wrapping_add(0x3c),
            fakes::FAKE.wrapping_add(0x10),
        );
        // Avalanche callback vtable slot +0x18.
        c.bus.write16(
            W_VT_AV.wrapping_add(AVALANCHE_VT_SLOT),
            (r.next_u32() as i16 & !3) as u16,
        );
        put32(c, W_VT_AV.wrapping_add(AVALANCHE_VT_SLOT + 4), fakes::FAKE);
        // Rider flags.
        put32(
            c,
            W_RIDER.wrapping_add(RIDER_HUMAN),
            if seed % 5 == 0 {
                0
            } else {
                [1u32, 2, 0xffff_ffff][(seed as usize / 2) % 3]
            },
        );
        put32(
            c,
            W_RIDER.wrapping_add(RIDER_LOCAL),
            if seed % 7 == 0 {
                0
            } else {
                [1u32, 3, 0x8000_0000][(seed as usize / 3) % 3]
            },
        );
        // GetRaceMan result and raceMan+0x28.
        put32(c, CFG_RACE, W_RACE);
        put32(c, W_RACE.wrapping_add(0x28), r.next_u32());
        put32(c, CFG_FP, W_FP);
        put32(c, CFG_CAM, W_VT_FP.wrapping_add(0x40));
        put32(c, CFG_GAIN, r.next_u32());
        put32(c, CFG_PLAY, r.next_u32());
        put32(
            c,
            CFG_REPLAY,
            if seed % 6 == 0 { 0 } else { r.next_u32() | 1 },
        );
        put32(c, CFG_THIS, W_THIS);
        put32(c, CFG_HOLDER, W_HOLDER);
        put32(c, CFG_ALT_OWNER, W_ALT_MON);
        put32(c, CFG_ALT_HOLDER, W_ALT_HOLDER);
        let mode = if seed % 6 == 0 {
            1
        } else if seed % 6 == 1 {
            2
        } else {
            0
        };
        put32(c, CFG_GAIN_MUTATE, mode);
        // Avalanche proximity input/output words.
        for i in 0..8u32 {
            put32(c, CFG_OUT.wrapping_add(4 * i), r.next_u32());
        }
        for i in 0..3u32 {
            put32(c, CFG_JOURNAL.wrapping_add(4 * i), r.next_u32());
        }
        // Avalanche sound volume inputs: k0=0, k1=k2=1.0; output +0x10 is the x10 field.
        c.bus.write32(GAME_GP.wrapping_sub(GP_AVALANCHE_K0), 0);
        c.bus
            .write32(GAME_GP.wrapping_sub(GP_AVALANCHE_K1), 0x3f80_0000);
        c.bus
            .write32(GAME_GP.wrapping_sub(GP_AVALANCHE_K2), 0x3f80_0000);
        let x10 = match (seed / 4) % 7 {
            0 => 0xbd4c_cccdu32, // -0.05 -> negative -> 0
            1 => 0x0000_0000,    // 0
            2 => 0x3f00_0000,    // 50
            3 => 0x3f7f_0000,    // ~126
            4 => 0x3fa2_8f5c,    // ~127
            5 => 0x4000_0000,    // 200 -> 127
            _ => r.edge_f32(),
        };
        put32(c, CFG_OUT.wrapping_add(0x10), x10);
        put32(c, CFG_OUT.wrapping_add(0x14), 0);
        // Callback key constant.
        put32(c, AVALANCHE_CALLBACK_KEY, r.next_u32());
        put32(c, AVALANCHE_CALLBACK_KEY.wrapping_add(4), r.next_u32());
        if with_race {
            put32(c, W_THIS.wrapping_add(AUDIO_MUSIC_VT), W_VT);
            let delta: u16 = match seed % 3 {
                0 => 0,
                1 => 8,
                _ => (-4i16) as u16,
            };
            c.bus.write16(W_VT.wrapping_add(0x20), delta);
            put32(c, W_VT.wrapping_add(0x24), fakes::FAKE);
        }
    }

    // --- SSXAudioSystem_OnMissionStart (0x29d8e0). ---------------------------------------------

    fn setup_on_mission_start(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x0029_d8e0, 0x0029_d8e0);
        fill_voice_world(c, &mut r, seed, true);
        c.g[A0][0] = sx(W_THIS);
        c.g[A1][0] = r.next_u32() as u64;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        c.f[12] = r.next_u32();
        c.f[13] = r.next_u32();
    }

    // Branches: +0x5fd4 zero (skip vtable call) and nonzero (music vtable slot 0x20 with three
    // deltas, call args logged); clear +0x5fd0/+0x5fd4; voice push sample 0x6d with monitor
    // count 0..3, memset side record, push bank/sample, gain store (with the gain fake mutating
    // the holder cell or the holder pointer), PlayPushedSound, GetRaceMan (args zeroed by the
    // previous fake), and ArcadeSay20A8 with raceMan+0x28 varied.
    #[test]
    fn ssx_audio_system_on_mission_start_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_0029d8e0__generated,
            a_ssx_audio_system_on_mission_start,
            160,
            &|c, seed| setup_on_mission_start(c, seed),
        );
    }

    // --- SSXAudioSystem_PlayHandplantSfx (0x29dc48). -------------------------------------------

    fn setup_play_handplant(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x0029_dc48, 0x0029_dc48);
        fill_voice_world(c, &mut r, seed, false);
        c.g[A0][0] = sx(W_THIS);
        c.g[A1][0] = sx(W_RIDER);
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        c.f[12] = r.next_u32();
        c.f[13] = r.next_u32();
    }

    // Branches: rider+0x874 zero (skip), nonzero + rider+0x87c zero (skip), both nonzero (push
    // sample 0x61 with monitor count 0..3, gain mutation modes, PlayPushedSound); high-bit flag
    // values count as nonzero.
    #[test]
    fn ssx_audio_system_play_handplant_sfx_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_0029dc48__generated,
            a_ssx_audio_system_play_handplant_sfx,
            160,
            &|c, seed| setup_play_handplant(c, seed),
        );
    }

    // --- SSXAudioSystem_SetAvalancheSound (0x29def0, held rule 4). ------------------------------

    fn setup_set_avalanche(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x0029_def0, 0x0029_def0);
        fill_voice_world(c, &mut r, seed, false);
        let case = seed % 10;
        let (on, refcount) = match case {
            0..=4 => (
                if case == 0 && (seed / 10) % 2 == 0 {
                    1u64 << 32
                } else {
                    1 + ((seed / 10) % 3) as u64
                },
                0u32,
            ),
            5 => (1, 1 + (seed % 3)),
            6 => (0, 2 + (seed % 2)),
            _ => (0, 1),
        };
        put32(c, W_THIS.wrapping_add(AVALANCHE_REFCOUNT), refcount);
        c.g[A0][0] = sx(W_THIS);
        c.g[A1][0] = on;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        c.f[12] = r.next_u32();
        c.f[13] = r.next_u32();
    }

    // Branches: on nonzero with count so new count != 1 (return), new count == 1 first-user path
    // (replay zero/nonzero selecting FindRider arg -1/0; two listener vtable calls with deltas;
    // stack position copy; proximity query with out-record; voice push bank 8/sample 2; volume
    // -200/0/50/126/127/200 and clamp branches; gain mutation modes; SndPlayParams radius;
    // .rodata key copy; closest-camera table; PlayPushedSound and handle store), on zero
    // non-last release, and on zero last-user path (StopHandle with f12=2.0, callback vtable
    // call with the 64-bit key, three -1 stores). The unreachable clamp-high `lbu` re-read
    // branch (`volume >= 127` then re-read `< 127`) is converted but not reachable.
    #[test]
    fn ssx_audio_system_set_avalanche_sound_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_0029def0__generated,
            a_ssx_audio_system_set_avalanche_sound,
            200,
            &|c, seed| setup_set_avalanche(c, seed),
        );
    }
}
