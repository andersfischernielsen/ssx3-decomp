//! `src/replay/replaycache.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::abi::r32;
use crate::call::call_ptr;
use crate::call::guest;
use crate::call::tail_wrapper;
use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;
use crate::call::Target;
use crate::events::back_edge_unwinds;
use crate::events::deliver_event_here;
use crate::events::event_due;
pub(crate) use crate::game::ai::computer::lh_2 as lh;
pub(crate) use crate::game::ai::computer::sd;
pub(crate) use crate::game::dirtysock::tagsunk::at_3 as at;
pub(crate) use crate::game::fe::fepopup::ld;
pub(crate) use crate::game::fe::fepopup::lw_9 as lw_5;
pub(crate) use crate::game::fe::fepopup::sw_4 as sw_5;
use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// `void WorldStateStream_Reset(WorldStateStream *stream)` (0x26d628):
/// reinitialise the stream fields (a scratch 32-bit zero on the stack is used
/// to store the first list word unaligned).
pub fn world_state_stream_reset(c: &mut Cpu) {
    c.cycles += 20;
    let stream = Addr(abi::arg(c, 0));
    let sp = Addr((c.g[SP][0] as u32).wrapping_sub(0x10));
    c.g[SP][0] = sx(sp.0);
    c.g[V0][0] = u64::MAX; // -1
    sp.sh(c, 0);
    sp.off(2).sb(c, 0);
    sp.off(3).sb(c, 0);
    stream.off(0x30).sw(c, 0);
    stream.off(0x34).sw(c, c.g[V0][0]);
    c.lwl(V1, sp.off(3).0);
    c.lwr(V1, sp.0);
    c.swl(V1, stream.off(0x1f).0);
    c.swr(V1, stream.off(0x1c).0);
    stream.off(0x2c).sw(c, c.g[V0][0]);
    stream.off(0x10).sw(c, 0);
    stream.off(0x20).sw(c, c.g[V0][0]);
    stream.off(0x24).sw(c, c.g[V0][0]);
    stream.off(0x28).sw(c, c.g[V0][0]);
    stream.off(0x8).sw(c, 0);
    stream.off(0xc).sw(c, 0);
    c.g[SP][0] = sx(sp.0.wrapping_add(0x10));
    abi::ret(c);
}

// ---------------------------------------------------------------------------
// Instrument-sequence heap.

pub(crate) mod callee {

    pub(crate) use crate::game::fe::fepopup::callee::C0026D4D8;
    pub(crate) use crate::game::fe::fepopup::callee::C0026DB88;
    pub(crate) use crate::game::fe::fepopup::callee::C0026E448;
    pub(crate) use crate::game::fe::fepopup::callee::C0026F4A0;
    pub(crate) use crate::game::fe::fepopup::callee::C002702F8;
    pub(crate) use crate::game::fe::fepopup::callee::C002703F0;
}

pub(crate) mod in_seq_curve {}

pub(crate) mod table_callee {
    pub(crate) use crate::game::be::bedbreward::table_callee::OPERATOR_DELETE;
}

pub(crate) mod table {}

// ---------------------------------------------------------------------------
// Replay recording.

// ---------------------------------------------------------------------------
// Cubic evaluation.

// ---------------------------------------------------------------------------
// Span tracks.

// ---------------------------------------------------------------------------
// Event tracks.

// ---------------------------------------------------------------------------
// Ramp tracks.

// ---------------------------------------------------------------------------
// Channels.

// ---------------------------------------------------------------------------
// Instances.

// ---------------------------------------------------------------------------
// Sequences.

// ---------------------------------------------------------------------------
// Deleting destructors.

/// The shared body of the `(flags & 1)` deleting destructors: delete `this`
/// when the low bit of `a1` is set (the frame is still opened either way).
pub(crate) fn destroy_if_flag(c: &mut Cpu, ret: u32) -> Flow {
    c.cycles += 4;
    let frame = Frame::open(c, 0x10);
    c.g[A1][0] &= 1;
    frame.save_ra(c, 0);
    if c.g[A1][0] != 0 {
        c.cycles += 2;
        call_ptr(c, table_callee::OPERATOR_DELETE, ret)?;
    }
    c.cycles += 3;
    frame.restore_ra(c, 0);
    frame.close(c);
    Ok(())
}

// ---------------------------------------------------------------------------
// Sequence / audio / object helpers.

// ---------------------------------------------------------------------------
// Script / sequence.

// ---------------------------------------------------------------------------
// InSeq track constructors: install the class vtable at +4 and clear the
// following fields.

// ---------------------------------------------------------------------------
// In-sequence channel data.

// ---------------------------------------------------------------------------
// Sequencer tracks.

// ---------------------------------------------------------------------------
// Replay-cache track event times.

// ---------------------------------------------------------------------------
// Replay.

// ---------------------------------------------------------------------------
// Replay / audio predicates.

// ---------------------------------------------------------------------------
// In-sequence channels.

// ---------------------------------------------------------------------------
// Replay curve tracks.

// MenuSys_SetActive's direct callee is defined in `callee` above.

// ---------------------------------------------------------------------------
// InSeq: unlink and free a sequence instance.

// ---------------------------------------------------------------------------
// `InSeq_EventTrackStart` (0x00273208).
//
// `int InSeq_EventTrackStart(EventTrack* t, void* seq, void* source, void* owner)`:
// start firing the sequence's keys.

// ---------------------------------------------------------------------------
// Sequencing and script processes.

// ---------------------------------------------------------------------------
// Replay hooks.

// ---------------------------------------------------------------------------
// InSeq_HeapFree (0x00002723a8).

/// `void func_002703F0(void* self, int reset)` (0x2703f0): step the replay
/// player one frame: on reset re-find the first snapshot and skip a finished
/// one, re-seek both streams, then either restore the current snapshot (reset)
/// or advance the position, and at the end of the replay loop back to the
/// start or stop at the end.
pub fn replay_step_frame(c: &mut Cpu) {
    let frame = Frame::open(c, 0x40);
    'b_27041c: {
        c.cycles += 8;
        frame.save(c, S0, 0x30);
        frame.save(c, S1, 0x20);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S2, 0x10);
        c.g[S1][0] = c.g[A1][0];
        let t = c.g[S1][0] == 0u64;
        sd(c, r32(c, SP), c.g[RA][0]);
        if t {
            break 'b_27041c;
        } else {
            c.cycles += 3;
            c.g[RA][0] = sx(0x00270418);
            c.g[A1][0] = lw_5(c, at(c, S0, 0x484));
            if callee::C0026E448.call(c, 0x00270418).is_err() {
                return;
            }
            sw_5(c, at(c, S0, 0x488), c.g[V0][0]);
            break 'b_27041c;
        }
    }
    'b_27043c: {
        c.cycles += 3;
        c.g[V1][0] = lw_5(c, at(c, S0, 0x488));
        let t = c.g[V1][0] == 0u64;

        if t {
            break 'b_27043c;
        } else {
            c.cycles += 3;
            c.g[V0][0] = lw_5(c, at(c, S0, 0x3d0));
            let t = c.g[V1][0] != c.g[V0][0];

            if t {
                break 'b_27043c;
            } else {
                c.cycles += 2;
                c.g[V0][0] = lw_5(c, at(c, V1, 0x18));
                sw_5(c, at(c, S0, 0x488), c.g[V0][0]);
                break 'b_27043c;
            }
        }
    }
    'b_270520: {
        'b_27048c: {
            c.cycles += 2;
            let t = c.g[S1][0] == 0u64;
            c.g[S1][0] = sx(at(c, S0, 0x48c));
            if t {
                break 'b_27048c;
            } else {
                c.cycles += 5;
                c.g[V1][0] = lw_5(c, at(c, S0, 0x488));
                c.g[S2][0] = 0x1;
                c.g[V0][0] = lw_5(c, at(c, V1, 0x30));
                sw_5(c, at(c, S0, 0x484), c.g[V0][0]);
                'l_270458: loop {
                    'b_270470: {
                        c.cycles += 3;
                        c.g[A0][0] = lw_5(c, r32(c, S1));
                        if c.g[A0][0] == 0u64 {
                            c.g[S2][0] = sx(r32(c, S2).wrapping_sub(0x1));
                            break 'b_270470;
                        } else {
                            c.cycles += 3;
                            c.g[RA][0] = sx(0x0027046c);
                            c.g[A1][0] = lw_5(c, at(c, S0, 0x484));
                            if callee::C0026D4D8.call(c, 0x0027046c).is_err() {
                                return;
                            }
                            c.g[S2][0] = sx(r32(c, S2).wrapping_sub(0x1));
                            break 'b_270470;
                        }
                    }
                    c.cycles += 2;
                    let t = (c.g[S2][0] as i64) >= 0;
                    c.g[S1][0] = sx(at(c, S1, 0x4));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x00270458);
                        }
                        continue 'l_270458;
                    } else {
                        c.cycles += 5;
                        c.g[A0][0] = c.g[S0][0];
                        c.g[RA][0] = sx(0x00270484);
                        c.g[A1][0] = lw_5(c, at(c, A0, 0x488));
                        if callee::C0026DB88.call(c, 0x00270484).is_err() {
                            return;
                        }
                        let t = true;
                        frame.restore(c, S0, 0x30);
                        if t {
                            break 'b_270520;
                        } else {
                            break 'b_27048c;
                        }
                    }
                }
            }
        }
        'b_270518: {
            c.cycles += 5;
            c.g[V1][0] = lw_5(c, at(c, S0, 0x484));
            c.g[A0][0] = lw_5(c, at(c, S0, 0x3cc));
            c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[A0][0] as i64)) as u64;
            let t = c.g[V0][0] != 0u64;
            c.g[V0][0] = sx(at(c, V1, 0x1));
            if t {
                break 'b_270518;
            } else {
                'b_270504: {
                    c.cycles += 3;
                    c.g[V0][0] = lw_5(c, at(c, S0, 0x61c));
                    if c.g[V0][0] == 0u64 {
                        sw_5(c, at(c, S0, 0x484), c.g[A0][0]);
                        break 'b_270504;
                    } else {
                        c.cycles += 22;
                        c.g[A0][0] = c.g[S0][0];
                        c.g[RA][0] = sx(0x002704b8);
                        c.g[A1][0] = 0u64;
                        if callee::C002702F8.call(c, 0x002704b8).is_err() {
                            return;
                        }
                        c.g[A0][0] = c.g[S0][0];
                        c.g[RA][0] = sx(0x002704c4);
                        c.g[A1][0] = 0x1;
                        if callee::C002703F0.call(c, 0x002704c4).is_err() {
                            return;
                        }
                        c.g[V0][0] = lw_5(c, r32(c, GP).wrapping_sub(0x848));
                        c.g[V1][0] = lw_5(c, at(c, V0, 0x84));
                        c.g[S1][0] = lw_5(c, at(c, V1, 0x84));
                        c.g[V0][0] = lw_5(c, at(c, S1, 0x4));
                        c.g[S0][0] = lw_5(c, at(c, V0, 0xa8));
                        c.g[RA][0] = sx(0x002704e0);
                        c.g[A0][0] = c.g[S0][0];
                        if call_ptr(c, 0x001620d0, 0x002704e0).is_err() {
                            return;
                        }
                        c.g[V0][0] = lw_5(c, at(c, S0, 0x14));
                        c.g[A0][0] = lh(c, at(c, V0, 0x20));
                        c.g[V1][0] = lw_5(c, at(c, V0, 0x24));
                        let t = c.g[V1][0] as u32;
                        c.g[RA][0] = sx(0x002704f4);
                        c.g[A0][0] = sx(r32(c, S0).wrapping_add(r32(c, A0)));
                        if call_ptr(c, t, 0x002704f4).is_err() {
                            return;
                        }
                        c.g[RA][0] = sx(0x002704fc);
                        c.g[A0][0] = c.g[S1][0];
                        if call_ptr(c, 0x0022e840, 0x002704fc).is_err() {
                            return;
                        }
                        let t = true;
                        frame.restore(c, S0, 0x30);
                        if t {
                            break 'b_270520;
                        } else {
                            break 'b_270504;
                        }
                    }
                }
                c.cycles += 5;
                c.g[A1][0] = 0x3;
                c.g[RA][0] = sx(0x00270510);
                c.g[A0][0] = c.g[S0][0];
                if callee::C0026F4A0.call(c, 0x00270510).is_err() {
                    return;
                }
                let t = true;
                frame.restore(c, S0, 0x30);
                if t {
                    break 'b_270520;
                } else {
                    break 'b_270518;
                }
            }
        }
        c.cycles += 2;
        sw_5(c, at(c, S0, 0x484), c.g[V0][0]);
        frame.restore(c, S0, 0x30);
        break 'b_270520;
    }
    c.cycles += 5;
    frame.restore(c, S1, 0x20);
    frame.restore(c, S2, 0x10);
    c.g[RA][0] = ld(c, r32(c, SP));
    let t = c.g[RA][0] as u32;
    c.g[SP][0] = sx(at(c, SP, 0x40));
    c.pc = t;
    return;
}

// ---------------------------------------------------------------------------
// InSeq_UpdateAll (0x2728f8)

// ---------------------------------------------------------------------------
// Replay_OnRiderLaunch (0x2707e0)

// ---------------------------------------------------------------------------
// Replay_OnRiderLand (0x270870)

// ---------------------------------------------------------------------------
// Replay_PruneSnapshots (0x270538)

// ---------------------------------------------------------------------------
// Replay_EndHighlight (0x270ce8)

/// Speech sentence entries base: `0x450000 + 0x6c`.
pub const SPCH_SENTENCE_BASE: u32 = 0x0045_006c;

// ---------------------------------------------------------------------------
// Replay_OnRiderWipeout (0x2708f0)

/// `Replay` flags that block the wipeout bookkeeping: `+0x61c` (playing
/// back), `+0x620` (instant replay), then the replay state at `+0`.
pub const OC331_REPLAY_WIPEOUT_BUSY: [u32; 3] = [0x61c, 0x620, 0x0];

/// `Replay_FindRiderIndex` (0x270730).
pub const OC331_REPLAY_FIND_RIDER_INDEX: Callee = Callee {
    addr: 0x0027_0730,
    f: ee::s07::Replay_FindRiderIndex,
};

/// `Replay_EndHighlight` (0x270ce8).
pub const OC331_REPLAY_END_HIGHLIGHT: Callee = Callee {
    addr: 0x0027_0ce8,
    f: ee::s07::Replay_EndHighlight,
};

/// `Replay_CheckInstantReplay` (0x2705b0).
pub const OC331_REPLAY_CHECK_INSTANT_REPLAY: Callee = Callee {
    addr: 0x0027_05b0,
    f: ee::s07::Replay_CheckInstantReplay,
};

/// The bound box written by `WorldObj_GetBoundBox` (8 floats: box, then the
/// radius at `+0x20`).
pub const MODOBJ_V48_BOX: u32 = 0x0;

// ---------------------------------------------------------------------------
// Replay_BeginHighlight (0x270b88)

// ---------------------------------------------------------------------------
// InSeq_RampTrackUpdate (0x273698)

// ------------------------------------------------ InSeq_ChannelUpdateTracks

// ------------------------------------------------- InSeq_EventTrackUpdate

// ----------------------------------------------------- InSeq_ChannelAdvance

// ------------------------------------------------- InSeq_InstanceTick

// ---------------------------------------------------------------------------
// InSeq_SpanTrackUpdate (0x00272f28)

// ---------------------------------------------------------------------------
// InSeq_InstanceAdvance (0x002751a0)

// ---------------------------------------------------------------------------
// InSeq_ChannelStop (0x273dc0)

// ---------------------------------------------------------------------------
// InSeq_ChannelStart.

/// `void* InSeq_HeapNewArray(...)` (0x2724c8): tail call of `InSeq_HeapNew`.
pub fn oc436_in_seq_heap_new_array(c: &mut Cpu) {
    tail_wrapper(c, None, Target::Table(0x0027_2488), 0x0027_24d8)
}

// Callees. Installed callees are reached through their override slots by the
// generated alias; the rest run as generated.

/// `Replay_WriteSaveBlock` (0x002710a8): the normal entry, converted from the generated body
/// (a `match pc` / labelled-block body: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn replay_write_save_block(c: &mut Cpu) {
    if c.pc != 0x002710a8 {
        return replay_write_save_block_resume(c);
    }
    guest(c, |c| {
        'b_27120c: {
            'b_2710e0: {
                c.cycles += 11;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x40));
                c.g[V0][0] = 0xb;
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
                c.g[S0][0] = c.g[A0][0];
                c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x10));
                c.g[S1][0] = c.g[A2][0];
                c.sd(c.g[SP][0] as u32, c.g[RA][0]);
                c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x638));
                let t = c.g[V1][0] != c.g[V0][0];
                c.g[S2][0] = c.g[A1][0];
                if t {
                    break 'b_2710e0;
                } else {
                    c.cycles += 3;
                    c.sw(c.g[S1][0] as u32, 0u64);
                    let t = true;
                    c.g[V0][0] = 0u64;
                    if t {
                        break 'b_27120c;
                    } else {
                        break 'b_2710e0;
                    }
                }
            }
            c.cycles += 4;
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x63c));
            c.sw((c.g[S0][0] as u32).wrapping_add(0x64c), 0u64);
            c.sw((c.g[S0][0] as u32).wrapping_add(0x650), c.g[V0][0]);
            'l_2710f0: loop {
                'b_2711fc: {
                    c.cycles += 6;
                    c.g[RA][0] = sx(0x002710f8);
                    c.g[A0][0] = c.g[S0][0];
                    Callee {
                        addr: 0x00270fc0,
                        f: ee::s07::Replay_FlushSaveOutput,
                    }
                    .call(c, 0x002710f8)?;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x64c));
                    c.g[V0][0] = ((c.g[V0][0] as i64) < 16384i64) as u64;
                    if c.g[V0][0] == 0u64 {
                        c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x64c));
                        break 'b_2711fc;
                    } else {
                        'b_2711e0: {
                            'b_2711dc: {
                                c.cycles += 5;
                                c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x638));
                                c.g[A1][0] = c.g[V0][0];
                                c.g[V0][0] = (c.g[V0][0] < 0xcu64) as u64;
                                let t = c.g[V0][0] == 0u64;
                                c.g[V0][0] = 0x480000;
                                if t {
                                    break 'b_2711dc;
                                } else {
                                    'b_2711d4: {
                                        'b_2711c4: {
                                            'b_2711b4: {
                                                'b_2711a4: {
                                                    'b_271194: {
                                                        'b_271184: {
                                                            'b_271174: {
                                                                'b_271164: {
                                                                    'b_271154: {
                                                                        'b_271144: {
                                                                            c.cycles += 6;
                                                                            c.g[V1][0] =
                                                                                sx((c.g[A1][0]
                                                                                    as u32)
                                                                                    << 2);
                                                                            c.g[V0][0] =
                                                                                sx((c.g[V0][0]
                                                                                    as u32)
                                                                                    .wrapping_add(
                                                                                        0x1820,
                                                                                    ));
                                                                            c.g[V1][0] =
                                                                                sx((c.g[V1][0]
                                                                                    as u32)
                                                                                    .wrapping_add(
                                                                                        c.g[V0][0]
                                                                                            as u32,
                                                                                    ));
                                                                            c.g[A0][0] = c
                                                                                .lw(c.g[V1][0]
                                                                                    as u32);
                                                                            let t =
                                                                                c.g[A0][0] as u32;
                                                                            match t {
                                                                                0x00271134 => {
                                                                                    c.cycles += 4;
                                                                                    c.g[RA][0] = sx(
                                                                                        0x0027113c,
                                                                                    );
                                                                                    c.g[A0][0] =
                                                                                        c.g[S0][0];
                                                                                    Callee { addr: 0x00271228, f: ee::s07::Replay_SaveBuildHeader }.call(c, 0x0027113c)?;
                                                                                    let t = true;
                                                                                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x64c));
                                                                                    if t {
                                                                                        break 'b_2711e0;
                                                                                    } else {
                                                                                        break 'b_271144;
                                                                                    }
                                                                                }
                                                                                0x00271144 => {
                                                                                    break 'b_271144;
                                                                                }
                                                                                0x00271154 => {
                                                                                    break 'b_271154;
                                                                                }
                                                                                0x00271164 => {
                                                                                    break 'b_271164;
                                                                                }
                                                                                0x00271174 => {
                                                                                    break 'b_271174;
                                                                                }
                                                                                0x00271184 => {
                                                                                    break 'b_271184;
                                                                                }
                                                                                0x00271194 => {
                                                                                    break 'b_271194;
                                                                                }
                                                                                0x002711a4 => {
                                                                                    break 'b_2711a4;
                                                                                }
                                                                                0x002711b4 => {
                                                                                    break 'b_2711b4;
                                                                                }
                                                                                0x002711c4 => {
                                                                                    break 'b_2711c4;
                                                                                }
                                                                                0x002711d4 => {
                                                                                    break 'b_2711d4;
                                                                                }
                                                                                0x002711dc => {
                                                                                    break 'b_2711dc;
                                                                                }
                                                                                _ => {
                                                                                    c.jump_out(
                                                                                        t,
                                                                                        0x002710a8,
                                                                                        0x00271224,
                                                                                    );
                                                                                    return Ok(());
                                                                                }
                                                                            }
                                                                        }
                                                                        c.cycles += 4;
                                                                        c.g[RA][0] = sx(0x0027114c);
                                                                        c.g[A0][0] = c.g[S0][0];
                                                                        Callee { addr: 0x002712c0, f: ee::s07::Replay_SaveWriteHeader }.call(c, 0x0027114c)?;
                                                                        let t = true;
                                                                        c.g[V0][0] = c.lw((c.g[S0]
                                                                            [0]
                                                                            as u32)
                                                                            .wrapping_add(0x64c));
                                                                        if t {
                                                                            break 'b_2711e0;
                                                                        } else {
                                                                            break 'b_271154;
                                                                        }
                                                                    }
                                                                    c.cycles += 4;
                                                                    c.g[RA][0] = sx(0x0027115c);
                                                                    c.g[A0][0] = c.g[S0][0];
                                                                    Callee { addr: 0x00271348, f: ee::s07::Replay_SaveBeginSnapshots }.call(c, 0x0027115c)?;
                                                                    let t = true;
                                                                    c.g[V0][0] = c
                                                                        .lw((c.g[S0][0] as u32)
                                                                            .wrapping_add(0x64c));
                                                                    if t {
                                                                        break 'b_2711e0;
                                                                    } else {
                                                                        break 'b_271164;
                                                                    }
                                                                }
                                                                c.cycles += 4;
                                                                c.g[RA][0] = sx(0x0027116c);
                                                                c.g[A0][0] = c.g[S0][0];
                                                                Callee { addr: 0x00271380, f: ee::s07::Replay_SaveWriteSnapshot }.call(c, 0x0027116c)?;
                                                                let t = true;
                                                                c.g[V0][0] = c
                                                                    .lw((c.g[S0][0] as u32)
                                                                        .wrapping_add(0x64c));
                                                                if t {
                                                                    break 'b_2711e0;
                                                                } else {
                                                                    break 'b_271174;
                                                                }
                                                            }
                                                            c.cycles += 4;
                                                            c.g[RA][0] = sx(0x0027117c);
                                                            c.g[A0][0] = c.g[S0][0];
                                                            Callee {
                                                                addr: 0x002714e0,
                                                                f: ee::s07::Replay_SaveBeginCaches,
                                                            }
                                                            .call(c, 0x0027117c)?;
                                                            let t = true;
                                                            c.g[V0][0] = c.lw((c.g[S0][0] as u32)
                                                                .wrapping_add(0x64c));
                                                            if t {
                                                                break 'b_2711e0;
                                                            } else {
                                                                break 'b_271184;
                                                            }
                                                        }
                                                        c.cycles += 4;
                                                        c.g[RA][0] = sx(0x0027118c);
                                                        c.g[A0][0] = c.g[S0][0];
                                                        Callee {
                                                            addr: 0x00271510,
                                                            f: ee::s07::Replay_SaveWriteCache,
                                                        }
                                                        .call(c, 0x0027118c)?;
                                                        let t = true;
                                                        c.g[V0][0] = c
                                                            .lw((c.g[S0][0] as u32)
                                                                .wrapping_add(0x64c));
                                                        if t {
                                                            break 'b_2711e0;
                                                        } else {
                                                            break 'b_271194;
                                                        }
                                                    }
                                                    c.cycles += 4;
                                                    c.g[RA][0] = sx(0x0027119c);
                                                    c.g[A0][0] = c.g[S0][0];
                                                    Callee {
                                                        addr: 0x00271620,
                                                        f: ee::s07::Replay_SaveComputePadding,
                                                    }
                                                    .call(c, 0x0027119c)?;
                                                    let t = true;
                                                    c.g[V0][0] =
                                                        c.lw(
                                                            (c.g[S0][0] as u32).wrapping_add(0x64c)
                                                        );
                                                    if t {
                                                        break 'b_2711e0;
                                                    } else {
                                                        break 'b_2711a4;
                                                    }
                                                }
                                                c.cycles += 4;
                                                c.g[RA][0] = sx(0x002711ac);
                                                c.g[A0][0] = c.g[S0][0];
                                                Callee {
                                                    addr: 0x00271688,
                                                    f: ee::s07::Replay_SaveWritePadding,
                                                }
                                                .call(c, 0x002711ac)?;
                                                let t = true;
                                                c.g[V0][0] =
                                                    c.lw((c.g[S0][0] as u32).wrapping_add(0x64c));
                                                if t {
                                                    break 'b_2711e0;
                                                } else {
                                                    break 'b_2711b4;
                                                }
                                            }
                                            c.cycles += 4;
                                            c.g[RA][0] = sx(0x002711bc);
                                            c.g[A0][0] = c.g[S0][0];
                                            Callee {
                                                addr: 0x002716f0,
                                                f: ee::s07::Replay_NextSaveBlock,
                                            }
                                            .call(c, 0x002711bc)?;
                                            let t = true;
                                            c.g[V0][0] =
                                                c.lw((c.g[S0][0] as u32).wrapping_add(0x64c));
                                            if t {
                                                break 'b_2711e0;
                                            } else {
                                                break 'b_2711c4;
                                            }
                                        }
                                        c.cycles += 4;
                                        c.g[RA][0] = sx(0x002711cc);
                                        c.g[A0][0] = c.g[S0][0];
                                        Callee {
                                            addr: 0x00271708,
                                            f: ee::s07::Replay_SaveWriteFooter,
                                        }
                                        .call(c, 0x002711cc)?;
                                        let t = true;
                                        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x64c));
                                        if t {
                                            break 'b_2711e0;
                                        } else {
                                            break 'b_2711d4;
                                        }
                                    }
                                    c.cycles += 2;
                                    c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                                    c.sw((c.g[S0][0] as u32).wrapping_add(0x638), c.g[V0][0]);
                                    break 'b_2711dc;
                                }
                            }
                            c.cycles += 1;
                            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x64c));
                            break 'b_2711e0;
                        }
                        'b_2711f8: {
                            c.cycles += 3;
                            c.g[V0][0] = ((c.g[V0][0] as i64) < 16384i64) as u64;
                            let t = c.g[V0][0] == 0u64;
                            c.g[V0][0] = 0xb;
                            if t {
                                break 'b_2711f8;
                            } else {
                                c.cycles += 3;
                                c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x638));
                                let t = c.g[V1][0] != c.g[V0][0];

                                if t {
                                    if event_due(c) {
                                        deliver_event_here(c, 0x002710f0);
                                    }
                                    continue 'l_2710f0;
                                } else {
                                    break 'b_2711f8;
                                }
                            }
                        }
                        c.cycles += 1;
                        c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x64c));
                        break 'b_2711fc;
                    }
                }
                c.cycles += 4;
                c.g[V0][0] = 0x1;
                c.sw(c.g[S1][0] as u32, c.g[A0][0]);
                c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x63c));
                c.sw(c.g[S2][0] as u32, c.g[V1][0]);
                break 'b_27120c;
            }
        }
        c.cycles += 6;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
        c.pc = t;
        return Ok(());
    });
}

/// Native resume of `replay_write_save_block` (converted from the `entries` body): any entry
/// other than 0x002710a8, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn replay_write_save_block_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x002710a8 => {
                    c.cycles += 11;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x40));
                    c.g[V0][0] = 0xb;
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[S0][0] = c.g[A0][0];
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[S1][0] = c.g[A2][0];
                    c.sd(c.g[SP][0] as u32, c.g[RA][0]);
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x638));
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[S2][0] = c.g[A1][0];
                    if t {
                        pc = 0x002710e0;
                        continue;
                    }
                    pc = 0x002710d4;
                    continue;
                }
                0x002710d4 => {
                    c.cycles += 3;
                    c.sw(c.g[S1][0] as u32, 0u64);
                    let t = true;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x0027120c;
                        continue;
                    }
                    pc = 0x002710e0;
                    continue;
                }
                0x002710e0 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x63c));
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x64c), 0u64);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x650), c.g[V0][0]);
                    pc = 0x002710f0;
                    continue;
                }
                0x002710f0 => {
                    c.cycles += 6;
                    c.g[RA][0] = sx(0x002710f8);
                    c.g[A0][0] = c.g[S0][0];
                    Callee {
                        addr: 0x00270fc0,
                        f: ee::s07::Replay_FlushSaveOutput,
                    }
                    .call(c, 0x002710f8)?;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x64c));
                    c.g[V0][0] = ((c.g[V0][0] as i64) < 16384i64) as u64;

                    if c.g[V0][0] == 0u64 {
                        c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x64c));
                        pc = 0x002711fc;
                        continue;
                    }
                    pc = 0x00271108;
                    continue;
                }
                0x00271108 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x638));
                    c.g[A1][0] = c.g[V0][0];
                    c.g[V0][0] = (c.g[V0][0] < 0xcu64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002711dc;
                        continue;
                    }
                    pc = 0x0027111c;
                    continue;
                }
                0x0027111c => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[A1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1820));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x00271134 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0027113c);
                    c.g[A0][0] = c.g[S0][0];
                    Callee {
                        addr: 0x00271228,
                        f: ee::s07::Replay_SaveBuildHeader,
                    }
                    .call(c, 0x0027113c)?;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x64c));
                    if t {
                        pc = 0x002711e0;
                        continue;
                    }
                    pc = 0x00271144;
                    continue;
                }
                0x00271144 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0027114c);
                    c.g[A0][0] = c.g[S0][0];
                    Callee {
                        addr: 0x002712c0,
                        f: ee::s07::Replay_SaveWriteHeader,
                    }
                    .call(c, 0x0027114c)?;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x64c));
                    if t {
                        pc = 0x002711e0;
                        continue;
                    }
                    pc = 0x00271154;
                    continue;
                }
                0x00271154 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0027115c);
                    c.g[A0][0] = c.g[S0][0];
                    Callee {
                        addr: 0x00271348,
                        f: ee::s07::Replay_SaveBeginSnapshots,
                    }
                    .call(c, 0x0027115c)?;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x64c));
                    if t {
                        pc = 0x002711e0;
                        continue;
                    }
                    pc = 0x00271164;
                    continue;
                }
                0x00271164 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0027116c);
                    c.g[A0][0] = c.g[S0][0];
                    Callee {
                        addr: 0x00271380,
                        f: ee::s07::Replay_SaveWriteSnapshot,
                    }
                    .call(c, 0x0027116c)?;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x64c));
                    if t {
                        pc = 0x002711e0;
                        continue;
                    }
                    pc = 0x00271174;
                    continue;
                }
                0x00271174 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0027117c);
                    c.g[A0][0] = c.g[S0][0];
                    Callee {
                        addr: 0x002714e0,
                        f: ee::s07::Replay_SaveBeginCaches,
                    }
                    .call(c, 0x0027117c)?;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x64c));
                    if t {
                        pc = 0x002711e0;
                        continue;
                    }
                    pc = 0x00271184;
                    continue;
                }
                0x00271184 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0027118c);
                    c.g[A0][0] = c.g[S0][0];
                    Callee {
                        addr: 0x00271510,
                        f: ee::s07::Replay_SaveWriteCache,
                    }
                    .call(c, 0x0027118c)?;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x64c));
                    if t {
                        pc = 0x002711e0;
                        continue;
                    }
                    pc = 0x00271194;
                    continue;
                }
                0x00271194 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0027119c);
                    c.g[A0][0] = c.g[S0][0];
                    Callee {
                        addr: 0x00271620,
                        f: ee::s07::Replay_SaveComputePadding,
                    }
                    .call(c, 0x0027119c)?;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x64c));
                    if t {
                        pc = 0x002711e0;
                        continue;
                    }
                    pc = 0x002711a4;
                    continue;
                }
                0x002711a4 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002711ac);
                    c.g[A0][0] = c.g[S0][0];
                    Callee {
                        addr: 0x00271688,
                        f: ee::s07::Replay_SaveWritePadding,
                    }
                    .call(c, 0x002711ac)?;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x64c));
                    if t {
                        pc = 0x002711e0;
                        continue;
                    }
                    pc = 0x002711b4;
                    continue;
                }
                0x002711b4 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002711bc);
                    c.g[A0][0] = c.g[S0][0];
                    Callee {
                        addr: 0x002716f0,
                        f: ee::s07::Replay_NextSaveBlock,
                    }
                    .call(c, 0x002711bc)?;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x64c));
                    if t {
                        pc = 0x002711e0;
                        continue;
                    }
                    pc = 0x002711c4;
                    continue;
                }
                0x002711c4 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002711cc);
                    c.g[A0][0] = c.g[S0][0];
                    Callee {
                        addr: 0x00271708,
                        f: ee::s07::Replay_SaveWriteFooter,
                    }
                    .call(c, 0x002711cc)?;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x64c));
                    if t {
                        pc = 0x002711e0;
                        continue;
                    }
                    pc = 0x002711d4;
                    continue;
                }
                0x002711d4 => {
                    c.cycles += 2;
                    c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x638), c.g[V0][0]);
                    pc = 0x002711dc;
                    continue;
                }
                0x002711dc => {
                    c.cycles += 1;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x64c));
                    pc = 0x002711e0;
                    continue;
                }
                0x002711e0 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[V0][0] as i64) < 16384i64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0xb;
                    if t {
                        pc = 0x002711f8;
                        continue;
                    }
                    pc = 0x002711ec;
                    continue;
                }
                0x002711ec => {
                    c.cycles += 3;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x638));
                    let t = c.g[V1][0] != c.g[V0][0];

                    if t {
                        if back_edge_unwinds(c, 0x002710f0) {
                            return Ok(());
                        }
                        pc = 0x002710f0;
                        continue;
                    }
                    pc = 0x002711f8;
                    continue;
                }
                0x002711f8 => {
                    c.cycles += 1;
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x64c));
                    pc = 0x002711fc;
                    continue;
                }
                0x002711fc => {
                    c.cycles += 4;
                    c.g[V0][0] = 0x1;
                    c.sw(c.g[S1][0] as u32, c.g[A0][0]);
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x63c));
                    c.sw(c.g[S2][0] as u32, c.g[V1][0]);
                    pc = 0x0027120c;
                    continue;
                }
                0x0027120c => {
                    c.cycles += 6;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x002710a8, 0x00271224);
                    return Ok(());
                }
            }
        }
    });
}

// Callees, by their generated shard functions (each goes through its override
// slot, so a replaced callee is reached too).

/// `Replay_RecycleOldestSnapshot` (0x002701a0): the normal entry, converted from the generated body
/// (a `match pc` / labelled-block body: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn replay_recycle_oldest_snapshot_2(c: &mut Cpu) {
    if c.pc != 0x002701a0 {
        return replay_recycle_oldest_snapshot_2_resume(c);
    }
    guest(c, |c| {
        c.cycles += 4;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x10));
        c.g[A2][0] = c.g[A0][0];
        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
        c.g[A3][0] = 0u64;
        // 0x2701b0: two passes over the list head at +0x3ac.
        loop {
            c.cycles += 2;
            c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x3ac));
            // 0x2701f4: walk while the node's chain is at least three deep.
            loop {
                c.cycles += 2;
                if c.g[V0][0] == 0u64 {
                    c.g[V1][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x3b0));
                    break;
                }
                c.cycles += 3;
                c.g[V0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x14));
                if c.g[V0][0] == 0u64 {
                    c.g[V1][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x3b0));
                    break;
                }
                c.cycles += 3;
                c.g[V0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x14));
                if c.g[V0][0] == 0u64 {
                    c.cycles += 1;
                    c.g[V1][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x3b0));
                    break;
                }
                c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x3ac));
                if back_edge_unwinds(c, 0x002701b8) {
                    return Ok(());
                }
                // 0x2701b8
                c.cycles += 4;
                c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x14));
                c.g[V1][0] = c.lbu((c.g[A1][0] as u32).wrapping_add(0x1f));
                let t = c.g[V1][0] != 0u64;
                c.g[A0][0] = c.g[V0][0];
                if t {
                    c.cycles += 1;
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x14));
                } else {
                    c.cycles += 3;
                    c.g[V0][0] = c.lbu((c.g[A1][0] as u32).wrapping_add(0x1e));
                    if c.g[V0][0] != 0u64 {
                        c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x14));
                    } else {
                        // 0x2701d4: free the snapshot and leave.
                        c.cycles += 6;
                        c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x14));
                        c.g[A0][0] = c.g[A2][0];
                        c.g[RA][0] = sx(0x002701e4);
                        c.sw((c.g[A2][0] as u32).wrapping_add(0x3ac), c.g[V0][0]);
                        Callee {
                            addr: 0x00270238,
                            f: ee::s07::Replay_FreeSnapshot,
                        }
                        .call(c, 0x002701e4)?;
                        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                        c.cycles += 2;
                        let t = c.g[RA][0] as u32;
                        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                        c.pc = t;
                        return Ok(());
                    }
                }
                // 0x2701f0
                c.cycles += 1;
                c.sw((c.g[A2][0] as u32).wrapping_add(0x3ac), c.g[V0][0]);
            }
            // 0x270218
            c.cycles += 4;
            c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x1));
            c.g[V0][0] = ((c.g[A3][0] as i64) < 2i64) as u64;
            let t = c.g[V0][0] != 0u64;
            c.sw((c.g[A2][0] as u32).wrapping_add(0x3ac), c.g[V1][0]);
            if !t {
                break;
            }
            if back_edge_unwinds(c, 0x002701b0) {
                return Ok(());
            }
        }
        c.cycles += 1;
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        c.cycles += 2;
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
        c.pc = t;
        Ok(())
    });
}

/// Native resume of `replay_recycle_oldest_snapshot_2` (converted from the `generated` body): any entry
/// other than 0x002701a0, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn replay_recycle_oldest_snapshot_2_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x002701a0 => {
                    c.cycles += 4;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x10));
                    c.g[A2][0] = c.g[A0][0];
                    c.sd(c.g[SP][0] as u32, c.g[RA][0]);
                    c.g[A3][0] = 0u64;
                    pc = 0x002701b0;
                    continue;
                }
                0x002701b0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x3ac));
                    if t {
                        pc = 0x002701f4;
                        continue;
                    }
                    pc = 0x002701b8;
                    continue;
                }
                0x002701b8 => {
                    c.cycles += 4;
                    c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x14));
                    c.g[V1][0] = c.lbu((c.g[A1][0] as u32).wrapping_add(0x1f));
                    let t = c.g[V1][0] != 0u64;
                    c.g[A0][0] = c.g[V0][0];
                    if t {
                        pc = 0x002701ec;
                        continue;
                    }
                    pc = 0x002701c8;
                    continue;
                }
                0x002701c8 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lbu((c.g[A1][0] as u32).wrapping_add(0x1e));

                    if c.g[V0][0] != 0u64 {
                        c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x14));
                        pc = 0x002701f0;
                        continue;
                    }
                    pc = 0x002701d4;
                    continue;
                }
                0x002701d4 => {
                    c.cycles += 6;
                    c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x14));
                    c.g[A0][0] = c.g[A2][0];
                    c.g[RA][0] = sx(0x002701e4);
                    c.sw((c.g[A2][0] as u32).wrapping_add(0x3ac), c.g[V0][0]);
                    Callee {
                        addr: 0x00270238,
                        f: ee::s07::Replay_FreeSnapshot,
                    }
                    .call(c, 0x002701e4)?;
                    let t = true;
                    c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                    if t {
                        pc = 0x0027022c;
                        continue;
                    }
                    pc = 0x002701ec;
                    continue;
                }
                0x002701ec => {
                    c.cycles += 1;
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x14));
                    pc = 0x002701f0;
                    continue;
                }
                0x002701f0 => {
                    c.cycles += 1;
                    c.sw((c.g[A2][0] as u32).wrapping_add(0x3ac), c.g[V0][0]);
                    pc = 0x002701f4;
                    continue;
                }
                0x002701f4 => {
                    c.cycles += 2;

                    if c.g[V0][0] == 0u64 {
                        c.g[V1][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x3b0));
                        pc = 0x00270218;
                        continue;
                    }
                    pc = 0x002701fc;
                    continue;
                }
                0x002701fc => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x14));

                    if c.g[V0][0] == 0u64 {
                        c.g[V1][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x3b0));
                        pc = 0x00270218;
                        continue;
                    }
                    pc = 0x00270208;
                    continue;
                }
                0x00270208 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x14));

                    if c.g[V0][0] != 0u64 {
                        c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x3ac));
                        if back_edge_unwinds(c, 0x002701b8) {
                            return Ok(());
                        }
                        pc = 0x002701b8;
                        continue;
                    }
                    pc = 0x00270214;
                    continue;
                }
                0x00270214 => {
                    c.cycles += 1;
                    c.g[V1][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x3b0));
                    pc = 0x00270218;
                    continue;
                }
                0x00270218 => {
                    c.cycles += 4;
                    c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = ((c.g[A3][0] as i64) < 2i64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.sw((c.g[A2][0] as u32).wrapping_add(0x3ac), c.g[V1][0]);
                    if t {
                        if back_edge_unwinds(c, 0x002701b0) {
                            return Ok(());
                        }
                        pc = 0x002701b0;
                        continue;
                    }
                    pc = 0x00270228;
                    continue;
                }
                0x00270228 => {
                    c.cycles += 1;
                    c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                    pc = 0x0027022c;
                    continue;
                }
                0x0027022c => {
                    c.cycles += 2;
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x002701a0, 0x00270234);
                    return Ok(());
                }
            }
        }
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::scramble;
    use crate::difftest::Rng;
    use crate::difftest::DATA;

    #[test]
    fn world_state_stream_reset_matches() {
        check(
            ssx3_ee::s07::f_0026d628,
            world_state_stream_reset,
            100,
            &|c, seed| {
                let mut r = Rng(0x0c13_000b ^ seed as u64);
                scramble(c, &mut r);
                c.g[A0][0] = DATA as u64;
                for i in 0..16 {
                    c.bus.write32(DATA + i * 4, r.next_u32());
                }
            },
        );
    }

    use crate::difftest::fakes::ptr;

    pub(crate) use crate::game::bx::bxstringctor::tests::game;

    use ssx3_ee as ee;

    // ------------------------------------------------------------ destructors

    /// `flags = seed % 2` so both paths run; on the deleting path `this` is a
    /// plain data pointer (the allocator tolerates it, as in its own test).
    pub(crate) fn dtor_setup(c: &mut Cpu, seed: u32, salt: u64) {
        let mut r = game(c, seed, salt, 6);
        c.g[A0][0] = if seed % 8 == 0 { 0 } else { ptr(&mut r) as u64 };
        c.g[A1][0] = (seed % 2) as u64;
    }

    // ----------------------------------------------- sequence / audio helpers

    // ------------------------------------------------------- script / sequence

    // ------------------------------------------------------------------
    // InSeq track constructors.

    // ------------------------------------------------------------------
    // In-sequence channels.

    // ------------------------------------------------------------------ InSeq

    // -- Replay_BeginHighlight ----------------------------------------------

    // ------------------------------------------------ InSeq channel updates

    // ------------------------------------------------------ InSeq_InstanceTick

    // ----------------------------------------------------------------------
    // InSeq_ChannelStop

    use crate::difftest::fakes::fake;

    use std::sync::atomic::AtomicUsize;

    pub(crate) use crate::game::ai::ai::tests::OC420_CTRL;
    pub(crate) use crate::game::ai::ai::tests::OC420_MAGIC;
    pub(crate) use crate::game::ai::ai::tests::OC420_RET;

    /// A logging fake while the control word is set (its result is the word
    /// the fixture stored for it, sign-extended), otherwise whatever was
    /// installed before (chained through `prev`).
    pub(crate) fn oc420_fake_gated(
        c: &mut Cpu,
        addr: u32,
        ret_idx: u32,
        prev: &AtomicUsize,
        fallback: fn(&mut Cpu),
    ) {
        if c.bus.read32(OC420_CTRL) == OC420_MAGIC {
            let ra = c.g[RA][0] as u32;
            fake(c, addr, ra);
            if c.pc == ra {
                c.g[V0][0] = sx(c.bus.read32(OC420_RET + 4 * ret_idx));
            }
            return;
        }
        crate::difftest::fakes::fall_back(c, prev, fallback)
    }

    /// Stamps out a gated fake for the override slot of `$addr` and the
    /// function `$install` that hooks it (once per process).
    macro_rules! oc420_fake {
        ($fake:ident, $prev:ident, $install:ident, $addr:expr, $ret:expr, $shard:ident, $slot:ident, $gen:ident) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $fake(c: &mut Cpu) {
                oc420_fake_gated(c, $addr, $ret, &$prev, ee::$shard::$gen);
            }
            pub(crate) fn $install() {
                crate::difftest::fakes::hook(
                    std::ptr::addr_of_mut!(ee::$shard::$slot),
                    $fake,
                    &$prev,
                );
            }
        };
    }

    oc420_fake!(
        oc420_fake_rand_range,
        OC420_PREV_RAND_RANGE,
        oc420_hook_rand_range,
        0x0031_7830,
        6,
        s10,
        OVERRIDE_00317830,
        f_00317830__generated
    );

    oc420_fake!(
        oc420_fake_luno_as_float,
        OC420_PREV_LUNO_AS_FLOAT,
        oc420_hook_luno_as_float,
        0x0022_6618,
        7,
        s05,
        OVERRIDE_00226618,
        f_00226618__generated
    );

    oc420_fake!(
        oc420_fake_audio_instance,
        OC420_PREV_AUDIO_INSTANCE,
        oc420_hook_audio_instance,
        0x0028_b180,
        8,
        s07,
        OVERRIDE_0028B180,
        f_0028b180__generated
    );

    oc420_fake!(
        oc420_fake_audio_stop_loop,
        OC420_PREV_AUDIO_STOP_LOOP,
        oc420_hook_audio_stop_loop,
        0x0029_7eb8,
        9,
        s08,
        OVERRIDE_00297EB8,
        f_00297eb8__generated
    );

    oc420_fake!(
        oc420_fake_add_parent,
        OC420_PREV_ADD_PARENT,
        oc420_hook_add_parent,
        0x0035_5978,
        10,
        s11,
        OVERRIDE_00355978,
        f_00355978__generated
    );

    oc420_fake!(
        oc420_fake_mem_free,
        OC420_PREV_MEM_FREE,
        oc420_hook_mem_free,
        0x0031_7e98,
        32,
        s10,
        OVERRIDE_00317E98,
        f_00317e98__generated
    );

    // ------------------------------------------------------- InSeq_ChannelStart

    // The save-buffer free and the replay reset are gated log-only fakes
    // (the gate word in RAM), as in `Replay_BeginPlayback`.

    /// `Replay_RecycleOldestSnapshot` (existing hand-written body in
    /// `replaycache.rs`): a short free list with used and locked nodes; the
    /// generated dispatcher is entered at its head.

    /// `Replay_StepFrame` (existing hand-written body in `replaycache.rs`)
    /// with `reset == 0` and the tick before the end of the record: the frame
    /// cursor (skipping the save frame) and the tick advance.
    #[test]
    fn oc541_step_frame_matches() {
        check(
            ee::s07::f_002703f0,
            crate::game::replay::replaycache::replay_step_frame,
            200,
            &|c, seed| {
                let mut r = Rng(0x2703_f000 ^ seed as u64);
                scramble(c, &mut r);
                let save = DATA + 0x2000;
                let frame = match seed % 3 {
                    0 => 0,
                    1 => save,
                    _ => DATA + 0x3000,
                };
                c.g[A0][0] = DATA as u64;
                c.g[A1][0] = 0;
                let tick = r.next_u32() % 1000;
                c.bus.write32(DATA + 0x3d0, save);
                c.bus.write32(DATA + 0x488, frame);
                c.bus.write32(save + 0x18, DATA + 0x4000);
                c.bus.write32(DATA + 0x484, tick);
                c.bus.write32(DATA + 0x3cc, tick + 1 + seed % 2);
            },
        );
    }

    /// An edge-case 64-bit register value (0, 1, -1, small, random).
    #[allow(dead_code)]
    pub(crate) fn leaf_val(r: &mut Rng) -> u64 {
        match r.next_u32() % 8 {
            0 => 0,
            1 => 1,
            2 => u64::MAX,
            3 => (r.next_u32() % 64) as u64,
            4 => sx(r.next_u32()),
            5 => r.next_u32() as u64,
            6 => 0x8000_0000,
            _ => (r.next_u32() as u64) << 32 | r.next_u32() as u64,
        }
    }

    /// Fill `size` bytes at `start` with zero / small / random words, or, when
    /// `chase` is set, with pointers (16-byte aligned) into `ptr_lo..ptr_lo + 0x200`.
    #[allow(dead_code)]
    pub(crate) fn leaf_fill(
        c: &mut Cpu,
        r: &mut Rng,
        start: u32,
        size: u32,
        chase: bool,
        ptr_lo: u32,
    ) {
        for i in 0..size / 4 {
            let w = if chase {
                ptr_lo + 16 * (r.next_u32() % 32)
            } else {
                match r.next_u32() % 4 {
                    0 => 0,
                    1 => r.next_u32() % 16,
                    _ => r.next_u32(),
                }
            };
            c.bus.write32(start + 4 * i, w);
        }
    }
}
