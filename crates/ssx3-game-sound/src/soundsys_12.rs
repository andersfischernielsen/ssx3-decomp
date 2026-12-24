//! `soundsys_12` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-soundsys-12`): the board-edge
//! loop start, the object-loop start and the speech-volume query.
//!
//! The audio system, its bank monitor, the sound root and the riders/objects stay in guest RAM
//! at their addresses and layout because register-level code still reads them; fields are
//! accessed through named offsets. Calls to every other function stay `gcall` by address so the
//! call logs match the old bodies (same-unit calls included). The pushed-sound queue is filled
//! in the old order, re-reading the queue count and table pointers at every store; the board
//! edge loop's volume clamp re-reads its value as the original does (a store of 0 followed by the
//! clamp repeatedly reads the same slot when the fixture's tables are separate, so its
//! out-of-range branches are kept but only reachable by aliasing the fixture tables).
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers, the dead stack
//! copy of the entry position (`StartObjectLoop`) and the key temporary (`StartBoardEdgeLoop`),
//! the stale argument registers left for callees that do not read them, and event delivery in
//! the object-loop back edges is made with `deliver_event_here` (the old body's dispatcher
//! unwind/resume at the loop heads is not reproduced). Kernel services: none (all calls are
//! guest functions).

use crate::abi::{arg, arg64, set_fcc, set_ret};
use crate::call::{Unwound, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const GET_BE: u32 = 0x0014_dc80;
const GET_INTERFACE: u32 = 0x0014_dd58;
const GET_TRACK_RECORD: u32 = 0x0014_4bc0;
const GET_BE_LIBRARY: u32 = 0x0028_b1e8;
const IS_REPLAY_PLAYING: u32 = 0x0028_8ae0;
const GET_SURFACE_BANK: u32 = 0x0029_17b8;
const GET_CHANNEL_GAIN_PTR: u32 = 0x0028_7968;
const GET_RIDER_LISTENER_INDEX: u32 = 0x0028_8a20;
const BANK_MONITOR_STOP_HANDLE: u32 = 0x002a_d5f0;
const SET_RADIUS_VANISH: u32 = 0x002a_9988;
const PLAY_PUSHED_SOUND: u32 = 0x0029_06b8;
const MEMSET: u32 = 0x0041_6210;
const GET_CHANNEL_VOLUME: u32 = 0x0028_7920;

// --- Guest data. -------------------------------------------------------------------------------

/// `SSXAudioSystem`: the bank monitor (`+0`), the pushed bank/sample arrays (`+4`/`+8`), the
/// sound root pointer (`+0x118`) and the object-loop gate (`+0x62a8`, starts loops while
/// negative).
const SYS_BANK_MONITOR: u32 = 0x0;
const SYS_PUSH_BANK: u32 = 0x4;
const SYS_PUSH_SAMPLE: u32 = 0x8;
const SYS_SND_ROOT: u32 = 0x118;
const SYS_LOOP_GATE: u32 = 0x62a8;

/// `Rider`: human (`+0x874`), local (`+0x87c`), listener index (`+0x870`) and sound position
/// (`+0x110`).
const RIDER_HUMAN: u32 = 0x874;
const RIDER_LOCAL: u32 = 0x87c;
const RIDER_LISTENER: u32 = 0x870;
const RIDER_SOUND_POS: u32 = 0x110;

/// Object scene node (`obj + 0xc`) and fallback position (`obj + 0x40`); the node's vtable is at
/// `node + 0xc`, slot deltas are signed 16-bit.
const OBJ_NODE: u32 = 0xc;
const OBJ_POSITION: u32 = 0x40;
const NODE_VTABLE: u32 = 0xc;
const VT_TRANSFORM: u32 = 0xc0;
const VT_HAS_BONE: u32 = 0xd0;
const VT_BONE_TRANSFORM: u32 = 0xe8;

/// Object-loop slots: 30 records of 0x30 bytes at `sys + 0x5a00`.
const SLOTS: u32 = 0x5a00;
const SLOT_SIZE: u32 = 0x30;
const SLOT_COUNT: u32 = 30;
#[cfg(all(test, feature = "ee-reference"))]
const SLOT_ACTIVE: u32 = 0x0;
const SLOT_OBJECT: u32 = 0x4;
const SLOT_BONE: u32 = 0x8;
const SLOT_POSITION: u32 = 0x10;
const SLOT_SOUND: u32 = 0x20;
const SLOT_HANDLE: u32 = 0x24;

/// `BankMonitor` push queue (`monitor + 0x1d8`): the entry count (queue `+0x1c`), the 24-byte
/// template (`monitor + 0x1dc`), the inline position-pointer array (`monitor + 0x1fc`) and the
/// per-entry tables indexed by the count (queue `+0x20` is the record ring base).
const MON_QUEUE: u32 = 0x1d8;
const MON_COUNT: u32 = 0x1f4;
const MON_TEMPLATE: u32 = 0x1dc;
const MON_POSITION_PTRS: u32 = 0x1fc;
const MON_RING: u32 = 0x1f8;
const MON_TABLE_34: u32 = 0x20c;
const MON_TABLE_38: u32 = 0x210;
const MON_TABLE_3C: u32 = 0x214;
const MON_TABLE_60: u32 = 0x238;
const MON_TABLE_64: u32 = 0x23c;
const MON_TABLE_68: u32 = 0x240;
const MON_TABLE_6C: u32 = 0x244;
const MON_TABLE_70: u32 = 0x248;
const MON_TABLE_74: u32 = 0x24c;
const MON_TABLE_78: u32 = 0x250;
const MON_TABLE_7C: u32 = 0x254;
const MON_TABLE_80: u32 = 0x258;
const MON_TABLE_84: u32 = 0x25c;
const MON_GAINS: u32 = MON_TABLE_3C;
const MON_PRIORITIES: u32 = MON_TABLE_78;
const MON_TABLE_238: u32 = MON_TABLE_60;
const MON_TABLE_23C: u32 = MON_TABLE_64;
const MON_TABLE_254: u32 = MON_TABLE_7C;
const MON_TABLE_258: u32 = MON_TABLE_80;
const MON_TABLE_25C: u32 = MON_TABLE_84;
const QUEUE_COUNT: u32 = 0x1c;
const QUEUE_RING: u32 = 0x20;
const QUEUE_TABLE_38: u32 = 0x38;
const QUEUE_SLOTS: u32 = 0x40;

/// The game-mode byte (2: replays possible) and the 8-byte board-edge callback key constant.
const MODE_BYTE: u32 = 0x0053_5c11;
const EDGE_CALLBACK_KEY: u32 = 0x004a_36a0;

/// The board-edge loop's radius and vanish, and the push parameters.
const RADIUS_100: u32 = 0x42c8_0000;
const RADIUS_300: u32 = 0x4396_0000;
const RADIUS_400: u32 = 0x43c8_0000;
const MINUS_ONE_F32: u32 = 0xbf80_0000;
const PRIORITY_80: u32 = 0x50;
const PRIORITY_50: u32 = 0x32;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Store `value` into the count-indexed table `field` of `monitor`:
/// `ptr = lw(monitor + field); *(ptr + (count << shift) + extra) = value`, re-reading the count
/// and the pointer at this point like the original.
fn store_table(
    c: &mut Cpu,
    monitor: u32,
    field: u32,
    count: u32,
    shift: u32,
    extra: u32,
    value: u32,
) {
    let ptr = rd32(c, monitor.wrapping_add(field));
    let at = ptr
        .wrapping_add(count.wrapping_shl(shift))
        .wrapping_add(extra);
    wr32(c, at, value);
}

/// The pushed-sound queue entry common to both loop starts: increment the monitor's count, copy
/// the 24-byte template into the ring record, zero/fill the entry tables, memset the entry's
/// 8-byte slot and write the bank/sample into the system's push arrays.
fn push_new_entry(c: &mut Cpu, sys: u32, monitor: u32, bank: u32, sample: u32) -> R<()> {
    let queue = monitor.wrapping_add(MON_QUEUE);
    let count_old = rd32(c, monitor.wrapping_add(MON_COUNT));
    wr32(
        c,
        monitor.wrapping_add(MON_COUNT),
        count_old.wrapping_add(1),
    );
    // Template copy: read all three unaligned qwords, then store them into the ring record.
    let count = rd32(c, monitor.wrapping_add(MON_COUNT));
    let ring = rd32(c, monitor.wrapping_add(MON_RING));
    let record = ring.wrapping_add(count.wrapping_mul(0x18));
    let q0 = Addr(monitor.wrapping_add(MON_TEMPLATE)).read_u64_unaligned(c);
    let q1 = Addr(monitor.wrapping_add(MON_TEMPLATE + 8)).read_u64_unaligned(c);
    let q2 = Addr(monitor.wrapping_add(MON_TEMPLATE + 0x10)).read_u64_unaligned(c);
    Addr(record).write_u64_unaligned(c, q0);
    Addr(record.wrapping_add(8)).write_u64_unaligned(c, q1);
    Addr(record.wrapping_add(0x10)).write_u64_unaligned(c, q2);
    // positions[count] = 0.
    let n = rd32(c, monitor.wrapping_add(MON_COUNT));
    let at = monitor.wrapping_add(n.wrapping_shl(2));
    wr32(c, at.wrapping_add(MON_POSITION_PTRS), 0);
    // table 0x34[count] = 0; table 0x38[count] = the record's first signed byte; 0x3c[count] = 0.
    let n = rd32(c, monitor.wrapping_add(MON_COUNT));
    store_table(c, monitor, MON_TABLE_34, n, 2, 0, 0);
    let n = rd32(c, monitor.wrapping_add(MON_COUNT));
    let ring = rd32(c, queue.wrapping_add(QUEUE_RING));
    let record_at = ring.wrapping_add(n.wrapping_mul(0x18));
    let first = c.lb(record_at);
    store_table(c, monitor, MON_TABLE_38, n, 2, 0, first as u32);
    let n = rd32(c, monitor.wrapping_add(MON_COUNT));
    store_table(c, monitor, MON_TABLE_3C, n, 2, 0, 0);
    // memset(&queue->slots[count], 0, 8).
    let n = rd32(c, monitor.wrapping_add(MON_COUNT));
    let slots_at = queue
        .wrapping_add(n.wrapping_shl(3))
        .wrapping_add(QUEUE_SLOTS);
    gcall(c, MEMSET, [slots_at, 0, 8])?;
    // Entry parameters (volume 100, pan 90, 50, 127, flag 1).
    let n = rd32(c, monitor.wrapping_add(MON_COUNT));
    store_table(c, monitor, MON_TABLE_60, n, 2, 0, 0);
    let n = rd32(c, monitor.wrapping_add(MON_COUNT));
    store_table(c, monitor, MON_TABLE_64, n, 2, 0, 0);
    let n = rd32(c, monitor.wrapping_add(MON_COUNT));
    store_table(c, monitor, MON_TABLE_68, n, 2, 0, 0);
    let n = rd32(c, monitor.wrapping_add(MON_COUNT));
    store_table(c, monitor, MON_TABLE_6C, n, 2, 0, 0);
    let n = rd32(c, monitor.wrapping_add(MON_COUNT));
    store_table(c, monitor, MON_TABLE_70, n, 4, 4, 0);
    let n = rd32(c, monitor.wrapping_add(MON_COUNT));
    store_table(c, monitor, MON_TABLE_70, n, 4, 0, 0x64);
    let n = rd32(c, monitor.wrapping_add(MON_COUNT));
    store_table(c, monitor, MON_TABLE_70, n, 4, 8, 0x5a);
    let n = rd32(c, monitor.wrapping_add(MON_COUNT));
    store_table(c, monitor, MON_TABLE_70, n, 4, 0xc, 0x32);
    let n = rd32(c, monitor.wrapping_add(MON_COUNT));
    store_table(c, monitor, MON_TABLE_74, n, 2, 0, 0);
    let n = rd32(c, monitor.wrapping_add(MON_COUNT));
    store_table(c, monitor, MON_TABLE_80, n, 2, 0, 0);
    let n = rd32(c, monitor.wrapping_add(MON_COUNT));
    store_table(c, monitor, MON_TABLE_84, n, 2, 0, 0);
    let n = rd32(c, monitor.wrapping_add(MON_COUNT));
    store_table(c, monitor, MON_TABLE_78, n, 2, 0, 0x7f);
    let n = rd32(c, monitor.wrapping_add(MON_COUNT));
    store_table(c, monitor, MON_TABLE_7C, n, 2, 0, 1);
    // sys->pushBank[count] = bank; sys->pushSample[count] = sample.
    let mon_a = rd32(c, sys.wrapping_add(SYS_BANK_MONITOR));
    let push_bank = rd32(c, sys.wrapping_add(SYS_PUSH_BANK));
    let n = rd32(c, mon_a.wrapping_add(MON_COUNT));
    wr32(c, push_bank.wrapping_add(n.wrapping_shl(2)), bank);
    let mon_b = rd32(c, sys.wrapping_add(SYS_BANK_MONITOR));
    let push_sample = rd32(c, sys.wrapping_add(SYS_PUSH_SAMPLE));
    let n = rd32(c, mon_b.wrapping_add(MON_COUNT));
    wr32(c, push_sample.wrapping_add(n.wrapping_shl(2)), sample);
    Ok(())
}

/// `node->vtable[slot](node + delta)`: reload the object's node and its vtable, then call the
/// signed-delta-adjusted method through the function table.
fn node_call(c: &mut Cpu, obj: u32, slot: u32) -> R<()> {
    let node = rd32(c, obj.wrapping_add(OBJ_NODE));
    let vt = rd32(c, node.wrapping_add(NODE_VTABLE));
    let delta = c.lh(vt.wrapping_add(slot)) as u32;
    let target = rd32(c, vt.wrapping_add(slot).wrapping_add(4));
    let this = node.wrapping_add(delta);
    gcall(c, target, [this])?;
    Ok(())
}

// --- SSXAudioSystem_StartBoardEdgeLoop (0x292508). ---------------------------------------------

/// `void SSXAudioSystem_StartBoardEdgeLoop(SSXAudioSystem* sys, Rider* rider, int surface)`
/// (0x292508): for a human local rider, push the board-edge loop (bank from `GetSurfaceBank`,
/// sample `surface * 8 + 3`), clamp its record byte from the root monitor's 0x38 table, attach
/// the channel-6 gain, the rider's sound-position pointer, the callback key and the listener
/// index, set radius 100 / vanish -1, mark it as a replay sound of the rider's listener only
/// when the mode byte is 2 and `IsReplayPlaying` returns 0, then `Audio_PlayPushedSound(sys)`.
pub fn ssx_audio_system_start_board_edge_loop(
    c: &mut Cpu,
    sys: u32,
    rider: u32,
    surface: u32,
) -> R<()> {
    let human = rd32(c, rider.wrapping_add(RIDER_HUMAN));
    let local = if human == 0 {
        0
    } else {
        rd32(c, rider.wrapping_add(RIDER_LOCAL))
    };
    if human == 0 || local == 0 {
        return Ok(());
    }
    let mut s7: u32 = 0;
    gcall(c, GET_BE, [])?;
    let be = c.g[V0][0] as u32;
    gcall(c, GET_INTERFACE, [be, 0])?;
    if c.lb(MODE_BYTE) == 2 {
        gcall(c, IS_REPLAY_PLAYING, [sys])?;
        s7 = (c.g[V0][0] < 1) as u32;
    }
    let bank = gcall(c, GET_SURFACE_BANK, [sys, surface])?;
    let sample = surface.wrapping_shl(3).wrapping_add(3);
    let monitor = rd32(c, sys.wrapping_add(SYS_BANK_MONITOR));
    push_new_entry(c, sys, monitor, bank, sample)?;

    // The root monitor's volume clamp: store 0 into its 0x38 table[count], then read it back.
    let root_ptr = rd32(c, sys.wrapping_add(SYS_SND_ROOT));
    let root_mon = rd32(c, root_ptr);
    let count = rd32(c, root_mon.wrapping_add(MON_COUNT));
    let root_queue = root_mon.wrapping_add(MON_QUEUE);
    let table = rd32(c, root_queue.wrapping_add(QUEUE_TABLE_38));
    wr32(c, table.wrapping_add(count.wrapping_shl(2)), 0);
    let a0_count = rd32(c, root_mon.wrapping_add(MON_COUNT));
    let count2 = rd32(c, root_queue.wrapping_add(QUEUE_COUNT));
    let table2 = rd32(c, root_queue.wrapping_add(QUEUE_TABLE_38));
    let ring = rd32(c, root_queue.wrapping_add(QUEUE_RING));
    let record = ring.wrapping_add(a0_count.wrapping_mul(0x18));
    let value = c.lw(table2.wrapping_add(count2.wrapping_shl(2))) as i64;
    let clamp: u32 = if value < 127 {
        let count3 = rd32(c, root_queue.wrapping_add(QUEUE_COUNT));
        let table3 = rd32(c, root_queue.wrapping_add(QUEUE_TABLE_38));
        let at3 = table3.wrapping_add(count3.wrapping_shl(2));
        if (c.lw(at3) as i64) < 0 {
            0
        } else {
            let count4 = rd32(c, root_queue.wrapping_add(QUEUE_COUNT));
            let table4 = rd32(c, root_queue.wrapping_add(QUEUE_TABLE_38));
            let at4 = table4.wrapping_add(count4.wrapping_shl(2));
            if (c.lw(at4) as i64) < 127 {
                c.lbu(at4) as u32
            } else {
                127
            }
        }
    } else {
        let count4 = rd32(c, root_queue.wrapping_add(QUEUE_COUNT));
        let table4 = rd32(c, root_queue.wrapping_add(QUEUE_TABLE_38));
        let at4 = table4.wrapping_add(count4.wrapping_shl(2));
        if (c.lw(at4) as i64) < 127 {
            c.lbu(at4) as u32
        } else {
            127
        }
    };
    c.sb(record, clamp as u64);

    // gains[count] = GetChannelGainPtr(sys, 6, 0).
    let root_ptr0 = rd32(c, sys.wrapping_add(SYS_SND_ROOT));
    gcall(c, GET_CHANNEL_GAIN_PTR, [sys, 6, 0])?;
    let gain = c.g[V0][0] as u32;
    let root_mon0 = rd32(c, root_ptr0);
    let count_g = rd32(c, root_mon0.wrapping_add(MON_COUNT));
    let gains = rd32(c, root_mon0.wrapping_add(MON_GAINS));
    wr32(c, gains.wrapping_add(count_g.wrapping_shl(2)), gain);
    // positions[count] = &rider->soundPos.
    let rider_pos = rider.wrapping_add(RIDER_SOUND_POS);
    let root_ptr1 = rd32(c, sys.wrapping_add(SYS_SND_ROOT));
    let root_mon1 = rd32(c, root_ptr1);
    let count_p = rd32(c, root_mon1.wrapping_add(MON_COUNT));
    let pos_at = root_mon1.wrapping_add(count_p.wrapping_shl(2));
    wr32(c, pos_at.wrapping_add(MON_POSITION_PTRS), rider_pos);
    // The 8-byte callback key into queue->slots[count] (queue + 0x40 + count * 8).
    let key = Addr(EDGE_CALLBACK_KEY).read_u64_unaligned(c);
    let root_ptr2 = rd32(c, sys.wrapping_add(SYS_SND_ROOT));
    let root_mon2 = rd32(c, root_ptr2);
    let count_k = rd32(c, root_mon2.wrapping_add(MON_COUNT));
    let queue_k = root_mon2.wrapping_add(MON_QUEUE);
    let key_at = queue_k
        .wrapping_add(count_k.wrapping_shl(3))
        .wrapping_add(QUEUE_SLOTS);
    Addr(key_at).write_u64_unaligned(c, key);
    // root table 0x254[count] = 0; root table 0x238[count] = rider.
    let root_ptr3 = rd32(c, sys.wrapping_add(SYS_SND_ROOT));
    let root_mon3 = rd32(c, root_ptr3);
    let count_t = rd32(c, root_mon3.wrapping_add(MON_COUNT));
    let table_254 = rd32(c, root_mon3.wrapping_add(MON_TABLE_254));
    wr32(c, table_254.wrapping_add(count_t.wrapping_shl(2)), 0);
    let root_ptr4 = rd32(c, sys.wrapping_add(SYS_SND_ROOT));
    let root_mon4 = rd32(c, root_ptr4);
    let count_r = rd32(c, root_mon4.wrapping_add(MON_COUNT));
    let table_238 = rd32(c, root_mon4.wrapping_add(MON_TABLE_238));
    wr32(c, table_238.wrapping_add(count_r.wrapping_shl(2)), rider);
    // root table 0x23c[count] = GetRiderListenerIndex(sys, rider).
    let root_ptr_before_listener = rd32(c, sys.wrapping_add(SYS_SND_ROOT));
    gcall(c, GET_RIDER_LISTENER_INDEX, [sys, rider])?;
    let listener = c.g[V0][0] as u32;
    let root_mon5 = rd32(c, root_ptr_before_listener);
    let count_l = rd32(c, root_mon5.wrapping_add(MON_COUNT));
    let table_23c = rd32(c, root_mon5.wrapping_add(MON_TABLE_23C));
    wr32(c, table_23c.wrapping_add(count_l.wrapping_shl(2)), listener);
    // SndPlayParams_SetRadiusVanish(&root->queue, 100.0f, -1.0f).
    let root_ptr5 = rd32(c, sys.wrapping_add(SYS_SND_ROOT));
    let root_mon6 = rd32(c, root_ptr5);
    let queue_srv = root_mon6.wrapping_add(MON_QUEUE);
    c.f[12] = RADIUS_100;
    c.f[13] = MINUS_ONE_F32;
    gcall(c, SET_RADIUS_VANISH, [queue_srv])?;
    if s7 != 0 {
        // Replay-listener marking: root tables 0x258[count] = 1 and 0x25c[count] =
        // rider->listener.
        let root_ptr6 = rd32(c, sys.wrapping_add(SYS_SND_ROOT));
        let root_mon7 = rd32(c, root_ptr6);
        let count_a = rd32(c, root_mon7.wrapping_add(MON_COUNT));
        let table_258 = rd32(c, root_mon7.wrapping_add(MON_TABLE_258));
        wr32(c, table_258.wrapping_add(count_a.wrapping_shl(2)), 1);
        let root_ptr7 = rd32(c, sys.wrapping_add(SYS_SND_ROOT));
        let rider_listener = rd32(c, rider.wrapping_add(RIDER_LISTENER));
        let root_mon8 = rd32(c, root_ptr7);
        let count_b = rd32(c, root_mon8.wrapping_add(MON_COUNT));
        let table_25c = rd32(c, root_mon8.wrapping_add(MON_TABLE_25C));
        wr32(
            c,
            table_25c.wrapping_add(count_b.wrapping_shl(2)),
            rider_listener,
        );
    }
    gcall(c, PLAY_PUSHED_SOUND, [sys])?;
    Ok(())
}

fn a_ssx_audio_system_start_board_edge_loop(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_start_board_edge_loop(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_void(c, ra, r);
}

// --- SSXAudioSystem_StartObjectLoop (0x297950). ------------------------------------------------

/// `void SSXAudioSystem_StartObjectLoop(SSXAudioSystem* sys, Object* obj, int sound, int bone)`
/// (0x297950): start a looping 3D sound on an object or one of its bones. Sound 0 does nothing;
/// sound 0x66 only when the current track record's first word is nonzero; the system gate must
/// be negative and the object must have a scene node. A matching active slot (same object and
/// sound) is stopped first; the first of 30 free slots is claimed, its position taken from the
/// node transform, the bone transform or the object's position, and the sound id selects bank
/// 2/8/9/4 and the relative sample. Sound 201 reads the track record for radius 300/priority 80
/// or radius 400/priority 50. The entry is pushed on the monitor queue, its gain/position
/// attached, radius/vanish set, its priority stored and `Audio_PlayPushedSound` called; the
/// handle goes into the slot.
pub fn ssx_audio_system_start_object_loop(
    c: &mut Cpu,
    sys: u32,
    obj: u64,
    sound: u64,
    bone: u64,
) -> R<()> {
    if sound == 0 {
        return Ok(());
    }
    if sound == 0x66 {
        gcall(c, GET_BE, [])?;
        let be = c.g[V0][0] as u32;
        gcall(c, GET_INTERFACE, [be, 0])?;
        let iface = c.g[V0][0] as u32;
        let record_ptr = gcall(c, GET_TRACK_RECORD, [iface])?;
        let record = c.lw(record_ptr);
        if record == 0 {
            return Ok(());
        }
        let gate = c.lw(sys.wrapping_add(SYS_LOOP_GATE));
        if (gate as i64) >= 0 {
            return Ok(());
        }
    } else {
        let gate = c.lw(sys.wrapping_add(SYS_LOOP_GATE));
        if (gate as i64) >= 0 {
            return Ok(());
        }
    }
    let obj32 = obj as u32;
    let node = c.lw(obj32.wrapping_add(OBJ_NODE));
    if node == 0 {
        return Ok(());
    }

    // Stop an existing slot playing this sound on this object, then find a free slot.
    let end = sx(sys.wrapping_add(SLOT_COUNT * SLOT_SIZE));
    let mut p = sx(sys);
    'search: loop {
        let p32 = p as u32;
        let active = c.lw(p32.wrapping_add(SLOTS));
        if active == 1 {
            let slot_obj = c.lw(p32.wrapping_add(SLOTS + SLOT_OBJECT));
            if slot_obj == obj {
                let slot_sound = c.lw(p32.wrapping_add(SLOTS + SLOT_SOUND));
                if slot_sound == sound {
                    let root_ptr = rd32(c, sys.wrapping_add(SYS_SND_ROOT));
                    let handle = rd32(c, p32.wrapping_add(SLOTS + SLOT_HANDLE));
                    let root_mon = rd32(c, root_ptr);
                    c.f[12] = 0;
                    gcall(
                        c,
                        BANK_MONITOR_STOP_HANDLE,
                        [root_mon.wrapping_add(MON_QUEUE), handle, 1],
                    )?;
                    wr32(c, p32.wrapping_add(SLOTS), 0);
                    if event_due(c) {
                        deliver_event_here(c, 0x0029_7a1c);
                    }
                    break 'search;
                }
            }
        }
        p = sx(p32.wrapping_add(SLOT_SIZE));
        if !((p as i64) < (end as i64)) {
            break 'search;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0029_79e8);
        }
    }
    let mut s4: u32 = 0;
    if rd32(c, sys.wrapping_add(SLOTS)) == 0 {
        wr32(c, sys.wrapping_add(SLOTS), 1);
    } else {
        s4 = 1;
        loop {
            if !((sx(s4) as i64) < SLOT_COUNT as i64) {
                break;
            }
            let at = sys
                .wrapping_add(s4.wrapping_mul(SLOT_SIZE))
                .wrapping_add(SLOTS);
            let active = c.lw(at);
            if active != 0 {
                s4 = s4.wrapping_add(1);
                if event_due(c) {
                    deliver_event_here(c, 0x0029_7a5c);
                }
            } else {
                c.sw(at, 1);
                break;
            }
        }
    }
    if s4 == SLOT_COUNT {
        return Ok(());
    }

    // Slot position and the rest of the slot record.
    let s0 = sys.wrapping_add(s4.wrapping_mul(SLOT_SIZE));
    let slot = s0.wrapping_add(SLOTS);
    c.sw(slot.wrapping_add(SLOT_OBJECT), obj);
    let position: u128;
    if bone != u64::MAX {
        node_call(c, obj32, VT_HAS_BONE)?;
        if c.g[V0][0] == 0 {
            position = c.bus.read128(obj32.wrapping_add(OBJ_POSITION));
        } else {
            node_call(c, obj32, VT_BONE_TRANSFORM)?;
            let v0 = c.g[V0][0] as u32;
            position = c.bus.read128(v0.wrapping_add(0x30));
        }
    } else {
        node_call(c, obj32, VT_TRANSFORM)?;
        let v0 = c.g[V0][0] as u32;
        position = c.bus.read128(v0.wrapping_add(0x30));
    }
    c.bus
        .write128(s0.wrapping_add(SLOTS + SLOT_POSITION), position);
    c.sw(slot.wrapping_add(SLOT_BONE), bone);

    // Bank/sample from the sound id.
    let (bank, sample): (u32, u32);
    if (sound as i64) < 100 {
        bank = 2;
        sample = sound as u32;
    } else if (sound as i64) < 150 {
        bank = 8;
        sample = (sound as u32).wrapping_sub(100);
    } else if (sound as i64) < 200 {
        bank = 9;
        sample = (sound as u32).wrapping_sub(150);
    } else {
        bank = 4;
        sample = (sound as u32).wrapping_sub(200);
    }
    let mut radius: u32 = RADIUS_300;
    let mut priority: u32 = PRIORITY_80;
    c.sw(slot.wrapping_add(SLOT_SOUND), sound);
    if sound == 0xc9 {
        gcall(c, GET_BE_LIBRARY, [])?;
        let lib = c.g[V0][0] as u32;
        gcall(c, GET_INTERFACE, [lib, 0])?;
        let iface = c.g[V0][0] as u32;
        let record_ptr = gcall(c, GET_TRACK_RECORD, [iface])?;
        let record = c.lw(record_ptr);
        if record == 8 {
            radius = RADIUS_400;
            priority = PRIORITY_50;
        }
    }
    let monitor = rd32(c, sys.wrapping_add(SYS_BANK_MONITOR));
    push_new_entry(c, sys, monitor, bank, sample)?;

    // Root gains/position, radius/vanish and priority.
    let root_ptr = rd32(c, sys.wrapping_add(SYS_SND_ROOT));
    gcall(c, GET_CHANNEL_GAIN_PTR, [sys, 5, 0])?;
    let gain = c.g[V0][0] as u32;
    let root_mon = rd32(c, root_ptr);
    let gains = rd32(c, root_mon.wrapping_add(MON_GAINS));
    let count = rd32(c, root_mon.wrapping_add(MON_COUNT));
    let pos_ptr = s0.wrapping_add(SLOTS + SLOT_POSITION);
    wr32(c, gains.wrapping_add(count.wrapping_shl(2)), gain);
    let root_ptr2 = rd32(c, sys.wrapping_add(SYS_SND_ROOT));
    let root_mon2 = rd32(c, root_ptr2);
    let count2 = rd32(c, root_mon2.wrapping_add(MON_COUNT));
    let pos_at = root_mon2.wrapping_add(count2.wrapping_shl(2));
    wr32(c, pos_at.wrapping_add(MON_POSITION_PTRS), pos_ptr);
    let root_ptr3 = rd32(c, sys.wrapping_add(SYS_SND_ROOT));
    let root_mon3 = rd32(c, root_ptr3);
    let queue_srv = root_mon3.wrapping_add(MON_QUEUE);
    c.f[12] = radius;
    c.f[13] = MINUS_ONE_F32;
    gcall(c, SET_RADIUS_VANISH, [queue_srv])?;
    let root_ptr4 = rd32(c, sys.wrapping_add(SYS_SND_ROOT));
    let root_mon4 = rd32(c, root_ptr4);
    let count_p = rd32(c, root_mon4.wrapping_add(MON_COUNT));
    let priorities = rd32(c, root_mon4.wrapping_add(MON_PRIORITIES));
    wr32(
        c,
        priorities.wrapping_add(count_p.wrapping_shl(2)),
        priority,
    );
    gcall(c, PLAY_PUSHED_SOUND, [sys])?;
    let handle = c.g[V0][0] as u32;
    wr32(c, slot.wrapping_add(SLOT_HANDLE), handle);
    Ok(())
}

fn a_ssx_audio_system_start_object_loop(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_start_object_loop(c, arg(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

// --- SSXAudioSystem_IsSpeechVolumeOn (0x29f0a0). -----------------------------------------------

/// `bool SSXAudioSystem::IsSpeechVolumeOn()` (0x29f0a0): whether this channel 4 volume is not
/// zero, using the PS2 float compare (denormals compare equal to zero).
pub fn ssx_audio_system_is_speech_volume_on(c: &mut Cpu, this: u32) -> R<u32> {
    gcall(c, GET_CHANNEL_VOLUME, [this, 4])?;
    let volume = FpuF32(c.f[0]);
    c.f[1] = 0;
    let silent = volume.eq_s(FpuF32::ZERO);
    set_fcc(c, silent);
    Ok(if silent { 0 } else { 1 })
}

fn a_ssx_audio_system_is_speech_volume_on(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_audio_system_is_speech_volume_on(c, arg(c, 0));
    done_value(c, ra, r);
}

// --- Register adapters. ------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_value(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0029_2508,
        a_ssx_audio_system_start_board_edge_loop,
        "SSXAudioSystem_StartBoardEdgeLoop",
    ),
    (
        0x0029_7950,
        a_ssx_audio_system_start_object_loop,
        "SSXAudioSystem_StartObjectLoop",
    ),
    (
        0x0029_f0a0,
        a_ssx_audio_system_is_speech_volume_on,
        "SSXAudioSystem_IsSpeechVolumeOn",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n20/gates.tsv` row `soundsys_12`).
    const GATE: u32 = DATA + 0x2390;
    const MAGIC: u32 = 0x5e20_002a;

    // Fixture layout: DATA + 0x10000 .. DATA + 0x24000.
    const FIX: u32 = DATA + 0x10000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;
    const CFG_GETBE: u32 = CFG;
    const CFG_GETINTERFACE: u32 = CFG + 8;
    const CFG_TRACKREC: u32 = CFG + 0x10;
    const CFG_REPLAY: u32 = CFG + 0x18;
    const CFG_SURFACE_BANK: u32 = CFG + 0x20;
    const CFG_GAIN: u32 = CFG + 0x28;
    const CFG_LISTENER: u32 = CFG + 0x30;
    const CFG_PLAY: u32 = CFG + 0x38;
    const CFG_HAS_BONE: u32 = CFG + 0x40;
    const CFG_GETBE_LIB: u32 = CFG + 0x48;

    const SYS: u32 = FIX + 0x1000;
    const MONITOR: u32 = FIX + 0x8000;
    const ROOT: u32 = FIX + 0x8800;
    const RIDER: u32 = FIX + 0x9000;
    const OBJ: u32 = FIX + 0xa000;
    const NODE: u32 = FIX + 0xb000;
    const VT: u32 = FIX + 0xc000;
    const TABLES: u32 = FIX + 0x10000;
    const POS_A: u32 = FIX + 0x13000;
    const POS_B: u32 = FIX + 0x13020;
    const POS_RETURN_A: u32 = POS_A - 0x30;
    const POS_RETURN_B: u32 = POS_B - 0x30;
    const BE: u32 = FIX + 0x13100;
    const IFACE: u32 = FIX + 0x13200;
    const TRACK_RECORD: u32 = FIX + 0x13300;
    const GAIN: u32 = FIX + 0x13400;
    const PUSH_BANK: u32 = FIX + 0x13800;
    const PUSH_SAMPLE: u32 = FIX + 0x13900;
    const THIS_SPEECH: u32 = DATA + 0x30000;

    // Real leaf functions used as the node's vtable methods (the fakes below replace them).
    const VT_TRANSFORM_FN: u32 = 0x0014_06c8;
    const VT_BONE_TRANSFORM_FN: u32 = 0x0014_06f0;
    const VT_HAS_BONE_FN: u32 = 0x0014_06f8;

    const MODE_ADDR: u32 = 0x0053_5c11;
    const EDGE_KEY_ADDR: u32 = 0x004a_36a0;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn zero_words(c: &mut Cpu, a: u32, words: u32) {
        for i in 0..words {
            c.bus.write32(a.wrapping_add(i * 4), 0);
        }
    }

    fn cfg64(c: &mut Cpu, off: u32) -> u64 {
        c.bus.read64(CFG + off)
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated_fake {
        ($name:ident, $shard:ident, $slot:ident, $gen:ident, |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                }
                $body
            }
        };
    }

    gated_fake!(
        fake_get_be,
        s01,
        OVERRIDE_0014DC80,
        f_0014dc80__generated,
        |c| {
            let v = cfg64(c, CFG_GETBE);
            answer(c, v);
        }
    );
    gated_fake!(
        fake_get_interface,
        s01,
        OVERRIDE_0014DD58,
        f_0014dd58__generated,
        |c| {
            let v = cfg64(c, CFG_GETINTERFACE);
            answer(c, v);
        }
    );
    gated_fake!(
        fake_track_record,
        s01,
        OVERRIDE_00144BC0,
        f_00144bc0__generated,
        |c| {
            let v = cfg64(c, CFG_TRACKREC);
            answer(c, v);
        }
    );
    gated_fake!(
        fake_get_be_library,
        s07,
        OVERRIDE_0028B1E8,
        f_0028b1e8__generated,
        |c| {
            let v = cfg64(c, CFG_GETBE_LIB);
            answer(c, v);
        }
    );
    gated_fake!(
        fake_is_replay,
        s07,
        OVERRIDE_00288AE0,
        f_00288ae0__generated,
        |c| {
            let v = cfg64(c, CFG_REPLAY);
            answer(c, v);
        }
    );
    gated_fake!(
        fake_get_surface_bank,
        s07,
        OVERRIDE_002917B8,
        f_002917b8__generated,
        |c| {
            let v = cfg64(c, CFG_SURFACE_BANK);
            answer(c, v);
        }
    );
    gated_fake!(
        fake_get_channel_gain,
        s07,
        OVERRIDE_00287968,
        f_00287968__generated,
        |c| {
            let v = cfg64(c, CFG_GAIN);
            answer(c, v);
        }
    );
    gated_fake!(
        fake_get_listener,
        s07,
        OVERRIDE_00288A20,
        f_00288a20__generated,
        |c| {
            let v = cfg64(c, CFG_LISTENER);
            answer(c, v);
        }
    );
    gated_fake!(
        fake_play_pushed,
        s07,
        OVERRIDE_002906B8,
        f_002906b8__generated,
        |c| {
            let v = cfg64(c, CFG_PLAY);
            answer(c, v);
        }
    );
    gated_fake!(
        fake_stop_handle,
        s08,
        OVERRIDE_002AD5F0,
        f_002ad5f0__generated,
        |c| {
            answer(c, 0);
        }
    );
    gated_fake!(
        fake_set_radius,
        s08,
        OVERRIDE_002A9988,
        f_002a9988__generated,
        |c| {
            answer(c, 0);
        }
    );
    gated_fake!(
        fake_memset,
        s15,
        OVERRIDE_00416210,
        f_00416210__generated,
        |c| {
            let a0 = c.g[A0][0] as u32;
            let a1 = c.g[A1][0];
            let a2 = c.g[A2][0];
            let n = (a2 as u32).min(0x100);
            for i in 0..n {
                c.bus.write8(a0.wrapping_add(i), a1 as u8);
            }
            answer(c, sx(a0));
        }
    );
    gated_fake!(
        fake_transform,
        s01,
        OVERRIDE_001406C8,
        f_001406c8__generated,
        |c| {
            answer(c, sx(POS_RETURN_A));
        }
    );
    gated_fake!(
        fake_bone_transform,
        s01,
        OVERRIDE_001406F0,
        f_001406f0__generated,
        |c| {
            answer(c, sx(POS_RETURN_B));
        }
    );
    gated_fake!(
        fake_has_bone,
        s01,
        OVERRIDE_001406F8,
        f_001406f8__generated,
        |c| {
            let v = cfg64(c, CFG_HAS_BONE);
            answer(c, v);
        }
    );

    fn fake_get_channel_volume(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_channel_volume),
                ssx3_ee::s07::f_00287920__generated,
            );
        }
        let this = c.g[A0][0] as u32;
        let channel = c.g[A1][0] as u32;
        let addr = this
            .wrapping_add(channel.wrapping_shl(4))
            .wrapping_add(0x62bc);
        c.f[0] = c.bus.read32(addr);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DC80),
                fake_get_be,
                prev_cell(fake_get_be),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DD58),
                fake_get_interface,
                prev_cell(fake_get_interface),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00144BC0),
                fake_track_record,
                prev_cell(fake_track_record),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_0028B1E8),
                fake_get_be_library,
                prev_cell(fake_get_be_library),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00288AE0),
                fake_is_replay,
                prev_cell(fake_is_replay),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_002917B8),
                fake_get_surface_bank,
                prev_cell(fake_get_surface_bank),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00287968),
                fake_get_channel_gain,
                prev_cell(fake_get_channel_gain),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00288A20),
                fake_get_listener,
                prev_cell(fake_get_listener),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_002906B8),
                fake_play_pushed,
                prev_cell(fake_play_pushed),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AD5F0),
                fake_stop_handle,
                prev_cell(fake_stop_handle),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002A9988),
                fake_set_radius,
                prev_cell(fake_set_radius),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416210),
                fake_memset,
                prev_cell(fake_memset),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001406C8),
                fake_transform,
                prev_cell(fake_transform),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001406F0),
                fake_bone_transform,
                prev_cell(fake_bone_transform),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001406F8),
                fake_has_bone,
                prev_cell(fake_has_bone),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00287920),
                fake_get_channel_volume,
                prev_cell(fake_get_channel_volume),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn base(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * (seed & 0x1ff));
        arm(c);
        // Clear the fixture's common words.
        zero_words(c, FIX, 0x14000 / 4);
        put32(c, EDGE_KEY_ADDR, 0xffff_0000);
        put32(c, EDGE_KEY_ADDR + 4, 0x0029_3018);
        put64(c, CFG_GETBE, sx(BE));
        put64(c, CFG_GETINTERFACE, sx(IFACE));
        put64(c, CFG_TRACKREC, sx(TRACK_RECORD));
        put64(c, CFG_GETBE_LIB, sx(BE));
        put64(c, CFG_GAIN, sx(GAIN));
        put64(c, CFG_PLAY, 0x200 + (r.next_u32() & 0xff) as u64);
        r
    }

    /// Zero the common fixture objects, set up the monitor's queue tables and template, and
    /// zero the system's pushed bank/sample arrays.
    fn setup_common(c: &mut Cpu, r: &mut Rng, count: u32) {
        zero_words(c, MONITOR, 0x400 / 4);
        fill(c, r, MONITOR + MON_TEMPLATE, 6);
        put32(c, MONITOR + MON_COUNT, count);
        let ptrs: [(u32, u32); 14] = [
            (MON_RING, 0x000),
            (MON_TABLE_34, 0x100),
            (MON_TABLE_38, 0x200),
            (MON_TABLE_3C, 0x300),
            (MON_TABLE_60, 0x400),
            (MON_TABLE_64, 0x500),
            (MON_TABLE_68, 0x600),
            (MON_TABLE_6C, 0x700),
            (MON_TABLE_70, 0x800),
            (MON_TABLE_74, 0xb00),
            (MON_TABLE_78, 0xc00),
            (MON_TABLE_7C, 0xd00),
            (MON_TABLE_80, 0xe00),
            (MON_TABLE_84, 0xf00),
        ];
        for (off, toff) in ptrs {
            put32(c, MONITOR + off, TABLES + toff);
        }
        fill(c, r, TABLES, 0x1000 / 4);
        zero_words(c, SYS, 0x6400 / 4);
        put32(c, SYS + SYS_BANK_MONITOR, MONITOR);
        put32(c, SYS + SYS_PUSH_BANK, PUSH_BANK);
        put32(c, SYS + SYS_PUSH_SAMPLE, PUSH_SAMPLE);
        put32(c, SYS + SYS_SND_ROOT, ROOT);
        put32(c, ROOT, MONITOR);
        zero_words(c, PUSH_BANK, 0x100 / 4);
        zero_words(c, PUSH_SAMPLE, 0x100 / 4);
    }

    fn set_slot(c: &mut Cpu, i: u32, active: u32, object: u32, sound: u32, handle: u32) {
        let at = SYS + SLOTS + i * SLOT_SIZE;
        put32(c, at + SLOT_ACTIVE, active);
        put32(c, at + SLOT_OBJECT, object);
        put32(c, at + SLOT_SOUND, sound);
        put32(c, at + SLOT_HANDLE, handle);
    }

    // --- SSXAudioSystem_StartBoardEdgeLoop -----------------------------------------------------
    // Branches: human zero; local zero; human/local nonzero with high bit; mode != 2; mode 2
    // with IsReplayPlaying 0, 1, and a high-word-only nonzero (> 64-bit compare) plus -1; both
    // replay-marking paths; surface 0..5. The clamp always reads the 0 it just stored with
    // separate fixture tables, so only its in-range path runs; the >= 127 and negative branches
    // exist in the typed body for aliased tables.

    #[test]
    fn ssx_audio_system_start_board_edge_loop_boundary() {
        fakes::boundary(
            ssx3_ee::s07::f_00292508__generated,
            a_ssx_audio_system_start_board_edge_loop,
            144,
            &|c, seed| {
                let mut r = base(c, seed, 0x0029_2508);
                let count = (r.next_u32() % 3) as u32;
                setup_common(c, &mut r, count);
                zero_words(c, RIDER, 0x900 / 4);
                put32(c, RIDER + RIDER_LISTENER, r.next_u32() % 4);
                put64(c, CFG_SURFACE_BANK, (r.next_u32() & 0xffff) as u64);
                put64(c, CFG_LISTENER, (r.next_u32() % 4) as u64);
                put64(c, CFG_PLAY, r.next_u32() as u64);
                let case = seed % 12;
                let (human, local, mode, replay): (u32, u32, u8, u64) = match case {
                    0 => (0, 1, 2, 0),
                    1 => (1, 0, 2, 0),
                    2 => (1, 1, 1, 0),
                    3 => (1, 1, 2, 0),
                    4 => (1, 1, 2, 1),
                    5 => (1, 1, 2, 0x1_0000_0000),
                    6 => (0x8000_0000, 1, 2, 0),
                    7 => (1, 0x8000_0000, 1, 0),
                    8 => (1, 1, 0xfe, 0),
                    9 => (1, 1, 2, 0xffff_ffff_ffff_ffff),
                    10 => (1, 1, 0, 0),
                    _ => (1, 1, 2, 0),
                };
                c.bus.write8(MODE_ADDR, mode);
                put64(c, CFG_REPLAY, replay);
                put32(c, RIDER + RIDER_HUMAN, human);
                put32(c, RIDER + RIDER_LOCAL, local);
                fill(c, &mut r, RIDER + RIDER_SOUND_POS, 4);
                let surface = (seed as u32) % 6;
                c.g[A0][0] = sx(SYS);
                c.g[A1][0] = sx(RIDER);
                c.g[A2][0] = sx(surface);
                c.g[A3][0] = 0;
            },
        );
    }

    // --- SSXAudioSystem_StartObjectLoop --------------------------------------------------------
    // Branches: sound 0; sound 0x66 with record 0/1/0x100; gate non-negative/negative; node null;
    // slot search object/sound matches, mismatch paths, existing match stopped, no match, all 30
    // active (full); slot 0 free vs later free; bone -1, 0, positive, -2, high-word-only, has-bone
    // true/false, object position fallback; bank/sample ranges <100, <150, <200, >=200, negative,
    // 201 with record 8/3/0; high-word-only sound; priorities 80/50 and radius 300/400.

    #[test]
    fn ssx_audio_system_start_object_loop_boundary() {
        fakes::boundary(
            ssx3_ee::s08::f_00297950__generated,
            a_ssx_audio_system_start_object_loop,
            240,
            &|c, seed| {
                let mut r = base(c, seed, 0x0029_7950);
                let count = (r.next_u32() % 3) as u32;
                setup_common(c, &mut r, count);
                // Object, node, vtable and positions.
                zero_words(c, OBJ, 0x200 / 4);
                zero_words(c, NODE, 0x200 / 4);
                zero_words(c, VT, 0x200 / 4);
                fill(c, &mut r, OBJ + OBJ_POSITION, 4);
                fill(c, &mut r, POS_A, 4);
                fill(c, &mut r, POS_B, 4);
                let delta = ((r.next_u32() % 9) as i16) - 4;
                put16(c, VT + VT_TRANSFORM, delta as u16);
                put32(c, VT + VT_TRANSFORM + 4, VT_TRANSFORM_FN);
                put16(c, VT + VT_HAS_BONE, (delta ^ 8) as u16);
                put32(c, VT + VT_HAS_BONE + 4, VT_HAS_BONE_FN);
                put16(c, VT + VT_BONE_TRANSFORM, (delta ^ 0x10) as u16);
                put32(c, VT + VT_BONE_TRANSFORM + 4, VT_BONE_TRANSFORM_FN);
                put32(c, OBJ + OBJ_NODE, NODE);
                put32(c, NODE + NODE_VTABLE, VT);

                let case = seed % 24;
                let sound: u64 = match case {
                    0 => 0,
                    1 | 2 | 3 | 19 | 21 => 0x66,
                    4 | 5 | 6 | 23 => 5,
                    7 => 99,
                    8 => 100,
                    9 => 149,
                    10 => 150,
                    11 => 199,
                    12 => 200,
                    13 => 250,
                    14 => (-3i64) as u64,
                    15 | 16 | 17 | 18 => 201,
                    20 => 42,
                    22 => 0x1_0000_0000,
                    _ => 5,
                };
                let bone: u64 = match case {
                    3 | 7 | 10 | 13 | 15 | 18 | 19 | 20 | 21 | 22 => u64::MAX,
                    8 => 0,
                    9 => 1,
                    11 => 2,
                    12 => 3,
                    14 => (-2i64) as u64,
                    16 => 0,
                    17 => 1,
                    23 => 0x1_0000_0001,
                    _ => u64::MAX,
                };
                let has_bone =
                    matches!(case, 8 | 11 | 14 | 16 | 23) && !matches!(case, 9 | 12 | 17);
                put64(c, CFG_HAS_BONE, has_bone as u64);
                let (record, gate_nonneg, node_null, slot_mode): (u32, bool, bool, u32) = match case
                {
                    1 => (0, false, false, 0),
                    2 => (1, true, false, 0),
                    3 => (1, false, false, 0),
                    4 => (0, true, false, 0),
                    5 => (0, false, true, 0),
                    6 => (0, false, false, 1),       // full
                    10 | 18 => (0, false, false, 2), // stop existing
                    13 => (0, false, false, 3),      // free later
                    15 | 17 => (8, false, false, 0),
                    16 => (3, false, false, 0),
                    19 => (1, false, false, 1), // full
                    21 => (0x100, false, false, 0),
                    _ => (0, false, false, 0),
                };
                put32(c, TRACK_RECORD, record);
                let gate = if gate_nonneg {
                    if r.next_u32() % 2 == 0 {
                        0
                    } else {
                        r.next_u32() & 0x7fff_ffff
                    }
                } else {
                    0x8000_0000 | (r.next_u32() & 0x7fff_ffff)
                };
                put32(c, SYS + SYS_LOOP_GATE, gate);
                put32(c, OBJ + OBJ_NODE, if node_null { 0 } else { NODE });

                // Slots.
                match slot_mode {
                    1 => {
                        // All 30 active, never matching this object+sound.
                        for i in 0..30u32 {
                            let object = if i % 3 == 0 { OBJ + 0x100 } else { OBJ };
                            set_slot(c, i, 1, object, 0x7777, r.next_u32() % 0x100);
                        }
                    }
                    2 => {
                        // Slot 2 already plays this object+sound (stop it); slot 1 matches the
                        // object but not the sound.
                        set_slot(c, 0, 1, OBJ + 0x200, 0x1234, r.next_u32() % 0x100);
                        set_slot(c, 1, 1, OBJ, 0x5678, r.next_u32() % 0x100);
                        set_slot(c, 2, 1, OBJ, sound as u32, r.next_u32() % 0x100);
                    }
                    3 => {
                        // Slots 0 and 1 busy, slot 2 free.
                        set_slot(c, 0, 1, OBJ + 0x200, 0x1234, r.next_u32() % 0x100);
                        set_slot(c, 1, 1, OBJ, 0x5678, r.next_u32() % 0x100);
                    }
                    _ => {
                        // Slot 0 free; a few other active non-matching slots exercise the scan.
                        for i in 1..30u32 {
                            if r.next_u32() % 5 == 0 {
                                let object = if i % 2 == 0 { OBJ } else { OBJ + 0x100 };
                                let snd = if object == OBJ { 0x7777 } else { 0x1234 };
                                set_slot(c, i, 1, object, snd, r.next_u32() % 0x100);
                            }
                        }
                    }
                }
                c.g[A0][0] = sx(SYS);
                c.g[A1][0] = sx(OBJ);
                c.g[A2][0] = sound;
                c.g[A3][0] = bone;
            },
        );
    }

    // --- SSXAudioSystem_IsSpeechVolumeOn -------------------------------------------------------
    // Branches: channel volume +0, -0, positive/negative denormals (compare equal to 0 on the
    // PS2), nonzero normal values (return 1); the call passes channel 4.

    #[test]
    fn ssx_audio_system_is_speech_volume_on_boundary() {
        fn old_is_speech(c: &mut Cpu) {
            ssx3_ee::s08::f_0029f0a0__generated(c);
            put32(c, RESULT, c.g[V0][0] as u32);
        }
        fn new_is_speech(c: &mut Cpu) {
            a_ssx_audio_system_is_speech_volume_on(c);
            put32(c, RESULT, c.g[V0][0] as u32);
        }
        fakes::boundary(old_is_speech, new_is_speech, 120, &|c, seed| {
            let mut r = base(c, seed, 0x0029_f0a0);
            let volume = match seed % 6 {
                0 => 0,
                1 => 0x8000_0000,
                2 => 0x0000_0001,
                3 => 0x807f_ffff,
                4 => 0x3f80_0001,
                _ => r.edge_f32() | 0x4000_0000,
            };
            put32(c, THIS_SPEECH + 0x62bc + 4 * 0x10, volume);
            c.g[A0][0] = sx(THIS_SPEECH);
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            c.g[RA][0] = sx(0x0040_0000 + 8 * (seed & 0x1ff));
        });
    }
}
