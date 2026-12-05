//! `src/replay/playbackman.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;
use crate::call::call_ptr;
use crate::call::guest;
use crate::call::Callee;
use crate::call::Frame;
use crate::events::back_edge_unwinds;
pub(crate) use crate::game::misc::add32;
use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Intra-shard callees the generator called directly (its `jal` aliases).

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Replay.

// ---------------------------------------------------------------------------
// Replay cache and stream.

// ---------------------------------------------------------------------------
// Replay cache.

// ---------------------------------------------------------------------------
// Playback manager.

pub(crate) mod playback {

    pub const STREAM: u32 = 0x4;

    pub const LIVE_PAD: u32 = 0x64;

    pub const OUT_PAD: u32 = 0x68;

    pub const MODE: u32 = 0x70;

    pub const MODE_PLAY: u64 = 1;

    pub const MODE_RECORD: u64 = 3;

    pub const STREAM_CAP: u32 = 0x4;

    pub const STREAM_POS: u32 = 0x8;

    pub const STREAM_LEN: u32 = 0xc;

    pub const STREAM_BYTES: u64 = 0x10;

    /// `1/255` (byte to button value, `gp-0x4920` and `gp-0x491c`).
    pub const PLAY_SCALE: u32 = 0x4920;

    pub const RECORD_SCALE: u32 = 0x491c;

    pub const BUTTON_SIZE: u64 = 0x1c;

    /// Resume entries (the original's loop heads that can unwind).
    pub const ENTRY: u32 = 0x0026_ce50;

    pub const PLAY_LOOP: u32 = 0x0026_cea0;

    pub const RECORD_LOOP: u32 = 0x0026_cf48;

    pub const FEED: u32 = 0x0026_cee0;
}

pub(crate) const INPUT_PAD_UPDATE: u32 = 0x0032_1298;

/// Stages of [`playback_man_read_input_frame`] (the original's blocks).
#[derive(Clone, Copy)]
pub(crate) enum ReadFrame {
    PlayLoop,
    PlayDone,
    Feed,
    RecordLoop,
    RecordDone,
    Failed,
    Exit,
}

/// `bool PlaybackMan_ReadInputFrame(PlaybackMan* self)` (0x26ce50): one
/// replay frame of input. Playing back: read `n` and `n` button bytes from
/// the stream, scale them to floats and feed them to the pad. Recording:
/// write the live pad's `n` button values as bytes (`value * 255`), feed
/// the quantised values back the same way and grow the stream. Returns 1
/// when the stream is exhausted/full, else 0 (any other mode: 0).
///
/// The three loop back edges can unwind; the function is re-entered at
/// the loop head (or the feed call) with its state in the registers.
pub fn playback_man_read_input_frame(c: &mut Cpu) {
    use crate::events::back_edge_unwinds;
    use crate::ps2f::FpuF32;
    use playback::*;
    guest(c, |c| {
        let mut stage = match c.pc {
            ENTRY => {
                c.cycles += 7;
                let frame = Frame::open(c, 0x70);
                c.g[T1][0] = c.g[A0][0];
                frame.save_ra(c, 0x60);
                let this = r32(c, T1);
                c.g[V0][0] = 1;
                c.g[V1][0] = Addr(this + MODE).lw(c);
                let mode = c.g[V1][0];
                c.g[V0][0] = MODE_RECORD;
                if mode == MODE_PLAY {
                    c.cycles += 6;
                    c.g[V1][0] = Addr(this + STREAM).lw(c);
                    let stream = r32(c, V1);
                    c.g[A0][0] = Addr(stream + STREAM_POS).lw(c);
                    c.g[V0][0] = Addr(stream + STREAM_LEN).lw(c);
                    let more = (c.g[A0][0] as i64) < (c.g[V0][0] as i64);
                    c.g[V0][0] = add32(c.g[A0][0], STREAM_BYTES);
                    if !more {
                        ReadFrame::Failed
                    } else {
                        c.cycles += 4;
                        c.g[V1][0] = add32(c.g[V1][0], c.g[V0][0]);
                        c.g[A3][0] = Addr(r32(c, V1)).lbu(c);
                        c.g[V1][0] = add32(c.g[V1][0], 1);
                        if c.g[A3][0] == 0 {
                            ReadFrame::PlayDone
                        } else {
                            c.cycles += 3;
                            c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(PLAY_SCALE));
                            c.g[A1][0] = c.g[SP][0];
                            c.g[A0][0] = c.g[A3][0];
                            ReadFrame::PlayLoop
                        }
                    }
                } else {
                    c.cycles += 2;
                    c.g[V0][0] = 0;
                    if mode != MODE_RECORD {
                        ReadFrame::Exit
                    } else {
                        c.cycles += 7;
                        c.g[A0][0] = Addr(this + STREAM).lw(c);
                        let stream = r32(c, A0);
                        c.g[V0][0] = Addr(stream + STREAM_CAP).lw(c);
                        c.g[A2][0] = Addr(stream + STREAM_POS).lw(c);
                        c.g[V0][0] = sx(r32(c, V0).wrapping_sub(0x18));
                        let room = (c.g[A2][0] as i64) < (c.g[V0][0] as i64);
                        c.g[V0][0] = add32(c.g[A2][0], STREAM_BYTES);
                        if !room {
                            ReadFrame::Failed
                        } else {
                            c.cycles += 7;
                            c.g[V1][0] = Addr(this + LIVE_PAD).lw(c);
                            c.g[A2][0] = add32(c.g[A0][0], c.g[V0][0]);
                            c.g[A3][0] = 0;
                            c.g[T0][0] = Addr(r32(c, V1)).lw(c);
                            Addr(r32(c, A2)).sb(c, c.g[T0][0]);
                            c.g[A2][0] = add32(c.g[A2][0], 1);
                            if (c.g[T0][0] as i64) <= 0 {
                                ReadFrame::RecordDone
                            } else {
                                c.cycles += 6;
                                c.g[AT][0] = 0x437f_0000;
                                c.f[2] = 0x437f_0000; // 255.0
                                c.g[A1][0] = c.g[SP][0];
                                c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(RECORD_SCALE));
                                c.g[T2][0] = 0;
                                ReadFrame::RecordLoop
                            }
                        }
                    }
                }
            }
            PLAY_LOOP => ReadFrame::PlayLoop,
            RECORD_LOOP => ReadFrame::RecordLoop,
            FEED => ReadFrame::Feed,
            pc => {
                c.jump_out(pc, ENTRY, 0x0026_cfe8);
                return Ok(());
            }
        };
        loop {
            stage = match stage {
                ReadFrame::PlayLoop => loop {
                    // Byte -> float: `value = byte * scale`.
                    c.cycles += 9;
                    c.g[V0][0] = Addr(r32(c, V1)).lbu(c);
                    c.g[A0][0] = sx(r32(c, A0).wrapping_sub(1));
                    c.g[V1][0] = add32(c.g[V1][0], 1);
                    let v = FpuF32::from_i32(c.g[V0][0] as i32) * FpuF32(c.f[1]);
                    c.f[0] = v.0;
                    c.swc1(0, r32(c, A1));
                    let more = c.g[A0][0] != 0;
                    c.g[A1][0] = add32(c.g[A1][0], 4);
                    if !more {
                        break ReadFrame::PlayDone;
                    }
                    if back_edge_unwinds(c, PLAY_LOOP) {
                        return Ok(());
                    }
                },
                ReadFrame::PlayDone => {
                    c.cycles += 7;
                    c.g[V1][0] = Addr(r32(c, T1) + STREAM).lw(c);
                    c.g[A1][0] = c.g[A3][0];
                    c.g[A2][0] = c.g[SP][0];
                    let pos = Addr(r32(c, V1) + STREAM_POS);
                    c.g[V0][0] = pos.lw(c);
                    c.g[V0][0] = add32(add32(c.g[V0][0], 1), c.g[A3][0]);
                    pos.sw(c, c.g[V0][0]);
                    ReadFrame::Feed
                }
                ReadFrame::Feed => {
                    // InputPad_Update(out_pad, n, values)
                    c.cycles += 4;
                    c.g[A0][0] = Addr(r32(c, T1) + OUT_PAD).lw(c);
                    call_ptr(c, INPUT_PAD_UPDATE, 0x0026_cee8)?;
                    c.g[V0][0] = 0;
                    ReadFrame::Exit
                }
                ReadFrame::RecordLoop => loop {
                    // Button value -> byte (`value * 255`, truncated) and back.
                    c.cycles += 5;
                    c.g[V1][0] = Addr(r32(c, T1) + LIVE_PAD).lw(c);
                    c.g[V0][0] = Addr(r32(c, V1)).lw(c);
                    let present = (c.g[A3][0] as i64) < (c.g[V0][0] as i64);
                    c.g[V0][0] = add32(c.g[V1][0], c.g[T2][0]);
                    if present {
                        c.cycles += 2;
                        c.lwc1(0, r32(c, V0) + 4);
                    } else {
                        c.cycles += 1;
                        c.f[0] = 0;
                    }
                    c.cycles += 15;
                    let scaled = FpuF32(c.f[0]) * FpuF32(c.f[2]);
                    c.f[0] = scaled.0;
                    c.g[A3][0] = add32(c.g[A3][0], 1);
                    c.g[T2][0] = add32(c.g[T2][0], BUTTON_SIZE);
                    c.g[A0][0] = ((c.g[A3][0] as i64) < (c.g[T0][0] as i64)) as u64;
                    c.f[3] = scaled.to_i32() as u32;
                    c.g[V0][0] = sx(c.f[3]);
                    Addr(r32(c, A2)).sb(c, c.g[V0][0]);
                    c.g[V1][0] = c.g[V0][0] & 0xff;
                    c.g[A2][0] = add32(c.g[A2][0], 1);
                    let v = FpuF32::from_i32(c.g[V1][0] as i32) * FpuF32(c.f[1]);
                    c.f[0] = v.0;
                    c.swc1(0, r32(c, A1));
                    let more = c.g[A0][0] != 0;
                    c.g[A1][0] = add32(c.g[A1][0], 4);
                    if !more {
                        break ReadFrame::RecordDone;
                    }
                    if back_edge_unwinds(c, RECORD_LOOP) {
                        return Ok(());
                    }
                },
                ReadFrame::RecordDone => {
                    // pos += n + 1; len += n + 1.
                    c.cycles += 13;
                    c.g[A0][0] = Addr(r32(c, T1) + STREAM).lw(c);
                    c.g[A1][0] = c.g[T0][0];
                    c.g[A2][0] = c.g[SP][0];
                    let pos = Addr(r32(c, A0) + STREAM_POS);
                    c.g[V0][0] = add32(add32(pos.lw(c), 1), c.g[T0][0]);
                    pos.sw(c, c.g[V0][0]);
                    c.g[V1][0] = Addr(r32(c, T1) + STREAM).lw(c);
                    let len = Addr(r32(c, V1) + STREAM_LEN);
                    c.g[V0][0] = add32(add32(len.lw(c), 1), c.g[T0][0]);
                    len.sw(c, c.g[V0][0]);
                    if back_edge_unwinds(c, FEED) {
                        return Ok(());
                    }
                    ReadFrame::Feed
                }
                ReadFrame::Failed => {
                    c.cycles += 1;
                    c.g[V0][0] = 1;
                    ReadFrame::Exit
                }
                ReadFrame::Exit => {
                    c.cycles += 3;
                    let frame = Frame { size: 0x70 };
                    frame.restore_ra(c, 0x60);
                    frame.close(c);
                    return Ok(());
                }
            };
        }
    })
}

// ---------------------------------------------------------------------------
// PlaybackMan_PollFileLoad (0x26c5f8)

// ---------------------------------------------------------------------------
// ReplayCache_RecordFrame (0x26d2b0)

// ---------------------------------------------------------------------------
// ReplayCache_Update (0x26d178)

pub(crate) mod record_snapshot {}

// ---------------------------------------------------------------------------
// WorldState_Write (0x26d818, cReplay::saveFrame, all_in_one_replay.cpp)

/// `PlaybackMan_LoadPlayback` (0x0026caf8): the normal entry, converted from the generated body
/// (a `match pc` / labelled-block body: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn playback_man_load_playback(c: &mut Cpu) {
    if c.pc != 0x0026caf8 {
        return playback_man_load_playback_resume(c);
    }
    guest(c, |c| {
        c.cycles += 9;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x40));
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[S0][0] = c.g[A0][0];
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x70));
        let t = c.g[V0][0] != 0u64;
        c.g[S1][0] = c.g[A1][0];
        // Every failure ends at 0x26cb94 (v0 = 0); success leaves v0 = 1.
        'result: {
            'out: {
                if t {
                    break 'out;
                }
                // 0x26cb1c
                c.cycles += 5;
                c.g[RA][0] = sx(0x0026cb24);
                Callee {
                    addr: 0x0026cfe8,
                    f: ee::s07::PlaybackMan_FindFile,
                }
                .call(c, 0x0026cb24)?;
                c.g[S2][0] = c.g[V0][0];
                let t = (c.g[S2][0] as i64) < 0;
                c.g[A0][0] = c.g[S0][0];
                if t {
                    break 'out;
                }
                // 0x26cb30
                c.cycles += 4;
                c.g[RA][0] = sx(0x0026cb38);
                c.g[A1][0] = c.g[S1][0];
                Callee {
                    addr: 0x0026c9f0,
                    f: ee::s07::PlaybackMan_StartFileLoad,
                }
                .call(c, 0x0026cb38)?;
                let t = c.g[V0][0] == 0u64;
                c.g[A0][0] = c.g[S0][0];
                if t {
                    break 'out;
                }
                // 0x26cb40 (always continues at 0x26cb64)
                c.cycles += 2;
                loop {
                    // 0x26cb64
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0026cb6c);
                    c.g[A1][0] = c.g[S1][0];
                    Callee {
                        addr: 0x0026c998,
                        f: ee::s07::PlaybackMan_IsFileLoaded,
                    }
                    .call(c, 0x0026cb6c)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = c.g[S2][0];
                    if !t {
                        break;
                    }
                    if back_edge_unwinds(c, 0x0026cb48) {
                        return Ok(());
                    }
                    // 0x26cb48: not loaded yet: poll and pump.
                    c.cycles += 7;
                    c.g[RA][0] = sx(0x0026cb50);
                    c.g[A0][0] = c.g[S0][0];
                    Callee {
                        addr: 0x0026c5f8,
                        f: ee::s07::PlaybackMan_PollFileLoad,
                    }
                    .call(c, 0x0026cb50)?;
                    c.g[RA][0] = sx(0x0026cb58);
                    c.g[A0][0] = 0u64;
                    call_ptr(c, 0x003e5928, 0x0026cb58)?;
                    c.g[RA][0] = sx(0x0026cb60);
                    c.g[A0][0] = 0x1;
                    call_ptr(c, 0x003e52b0, 0x0026cb60)?;
                    c.g[A0][0] = c.g[S0][0];
                }
                // 0x26cb74
                c.cycles += 4;
                c.g[RA][0] = sx(0x0026cb7c);
                c.g[A0][0] = c.g[S0][0];
                Callee {
                    addr: 0x0026d020,
                    f: ee::s07::PlaybackMan_ApplyFile,
                }
                .call(c, 0x0026cb7c)?;
                let t = c.g[V0][0] == 0u64;
                c.g[V0][0] = 0u64;
                if t {
                    break 'result;
                }
                // 0x26cb84
                c.cycles += 4;
                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0xc));
                let t = (c.g[V1][0] as i64) > 0;
                c.g[V0][0] = 0x1;
                if t {
                    break 'result;
                }
            }
            // 0x26cb94
            c.cycles += 1;
            c.g[V0][0] = 0u64;
        }
        // 0x26cb98
        c.cycles += 6;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
        c.pc = t;
        Ok(())
    });
}

/// Native resume of `playback_man_load_playback` (converted from the `generated` body): any entry
/// other than 0x0026caf8, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn playback_man_load_playback_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x0026caf8 => {
                    c.cycles += 9;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x40));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[S0][0] = c.g[A0][0];
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.sd(c.g[SP][0] as u32, c.g[RA][0]);
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x70));
                    let t = c.g[V0][0] != 0u64;
                    c.g[S1][0] = c.g[A1][0];
                    if t {
                        pc = 0x0026cb94;
                        continue;
                    }
                    pc = 0x0026cb1c;
                    continue;
                }
                0x0026cb1c => {
                    c.cycles += 5;
                    c.g[RA][0] = sx(0x0026cb24);
                    Callee {
                        addr: 0x0026cfe8,
                        f: ee::s07::PlaybackMan_FindFile,
                    }
                    .call(c, 0x0026cb24)?;
                    c.g[S2][0] = c.g[V0][0];
                    let t = (c.g[S2][0] as i64) < 0;
                    c.g[A0][0] = c.g[S0][0];
                    if t {
                        pc = 0x0026cb94;
                        continue;
                    }
                    pc = 0x0026cb30;
                    continue;
                }
                0x0026cb30 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0026cb38);
                    c.g[A1][0] = c.g[S1][0];
                    Callee {
                        addr: 0x0026c9f0,
                        f: ee::s07::PlaybackMan_StartFileLoad,
                    }
                    .call(c, 0x0026cb38)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = c.g[S0][0];
                    if t {
                        pc = 0x0026cb94;
                        continue;
                    }
                    pc = 0x0026cb40;
                    continue;
                }
                0x0026cb40 => {
                    c.cycles += 2;
                    let t = true;

                    if t {
                        pc = 0x0026cb64;
                        continue;
                    }
                    pc = 0x0026cb48;
                    continue;
                }
                0x0026cb48 => {
                    c.cycles += 7;
                    c.g[RA][0] = sx(0x0026cb50);
                    c.g[A0][0] = c.g[S0][0];
                    Callee {
                        addr: 0x0026c5f8,
                        f: ee::s07::PlaybackMan_PollFileLoad,
                    }
                    .call(c, 0x0026cb50)?;
                    c.g[RA][0] = sx(0x0026cb58);
                    c.g[A0][0] = 0u64;
                    call_ptr(c, 0x003e5928, 0x0026cb58)?;
                    c.g[RA][0] = sx(0x0026cb60);
                    c.g[A0][0] = 0x1;
                    call_ptr(c, 0x003e52b0, 0x0026cb60)?;
                    c.g[A0][0] = c.g[S0][0];
                    pc = 0x0026cb64;
                    continue;
                }
                0x0026cb64 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0026cb6c);
                    c.g[A1][0] = c.g[S1][0];
                    Callee {
                        addr: 0x0026c998,
                        f: ee::s07::PlaybackMan_IsFileLoaded,
                    }
                    .call(c, 0x0026cb6c)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = c.g[S2][0];
                    if t {
                        if back_edge_unwinds(c, 0x0026cb48) {
                            return Ok(());
                        }
                        pc = 0x0026cb48;
                        continue;
                    }
                    pc = 0x0026cb74;
                    continue;
                }
                0x0026cb74 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0026cb7c);
                    c.g[A0][0] = c.g[S0][0];
                    Callee {
                        addr: 0x0026d020,
                        f: ee::s07::PlaybackMan_ApplyFile,
                    }
                    .call(c, 0x0026cb7c)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x0026cb98;
                        continue;
                    }
                    pc = 0x0026cb84;
                    continue;
                }
                0x0026cb84 => {
                    c.cycles += 4;
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                    c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0xc));
                    let t = (c.g[V1][0] as i64) > 0;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x0026cb98;
                        continue;
                    }
                    pc = 0x0026cb94;
                    continue;
                }
                0x0026cb94 => {
                    c.cycles += 1;
                    c.g[V0][0] = 0u64;
                    pc = 0x0026cb98;
                    continue;
                }
                0x0026cb98 => {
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
                    c.jump_out(pc, 0x0026caf8, 0x0026cbb0);
                    return Ok(());
                }
            }
        }
    });
}

/// `base + off` as a guest address (`addiu`; `off` may be negative).
pub(crate) fn oc683_off(base: u64, off: i32) -> u32 {
    (base as u32).wrapping_add(off as u32)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::FAKE;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use ssx3_ee as ee;

    // --------------------------------------------------------------- replay

    // ------------------------------------------------------- replay cache

    /// A playback manager in play, record or another mode (`sel % 6`), its
    /// stream (exhausted/full or not, 0..12 buttons) and an output pad.
    pub(crate) fn read_input_frame_setup(c: &mut Cpu, r: &mut Rng, sel: u32) {
        use playback::*;
        let (this, stream, live, out) = (DATA, DATA + 0x100, DATA + 0x800, DATA + 0x1000);
        let mode = [MODE_PLAY, MODE_RECORD, MODE_PLAY, MODE_RECORD, 0, 2][(sel % 6) as usize];
        c.bus.write32(this + MODE, mode as u32);
        c.bus.write32(this + STREAM, stream);
        c.bus.write32(this + LIVE_PAD, live);
        c.bus.write32(this + OUT_PAD, out);
        c.bus.write32(GAME_GP - PLAY_SCALE, 0x3b80_8081); // 1/255
        c.bus.write32(GAME_GP - RECORD_SCALE, 0x3b80_8081);
        let n = r.next_u32() % 13;
        let pos = r.next_u32() % 0x40;
        c.bus.write32(stream + STREAM_POS, pos);
        let full = r.next_u32() % 6 == 0;
        c.bus.write32(
            stream + STREAM_LEN,
            if full {
                pos
            } else {
                pos + 1 + n + r.next_u32() % 8
            },
        );
        c.bus.write32(
            stream + STREAM_CAP,
            if full { pos + 0x18 } else { pos + 0x40 },
        );
        let bytes = stream + 0x10 + pos;
        c.bus.write8(bytes, n as u8);
        for k in 0..n {
            c.bus.write8(bytes + 1 + k, r.next_u32() as u8);
        }
        c.bus.write32(live, n);
        for k in 0..n {
            let v = match r.next_u32() % 4 {
                0 => 0,
                1 => 0x3f80_0000,
                _ => r.f32(1.0) & 0x7fff_ffff,
            };
            c.bus.write32(live + 4 + 0x1c * k, v);
        }
        c.bus.write32(out, r.next_u32() % (n + 1));
        c.g[A0][0] = sx(this);
        c.pc = ENTRY;
    }

    use crate::difftest::fakes;
    use std::ptr::addr_of_mut;

    use crate::difftest::fakes::fake_call;
    use crate::difftest::fakes::fall_back;
    use crate::difftest::fakes::hook;
    use crate::difftest::fakes::prev_cell;

    /// Fixture region (inside RAM, away from the stack, the fake log at
    /// DATA+0x100000 and the pool).
    #[allow(dead_code)]
    pub(crate) const BASE: u32 = DATA + 0x2_0000;

    /// Gate word: the gated fakes answer only when the test wrote MAGIC here.
    #[allow(dead_code)]
    pub(crate) const CTRL: u32 = BASE;

    #[allow(dead_code)]
    pub(crate) const MAGIC: u32 = 0x6536_0653;

    /// The object under construction (ShellRendererMenu_ctor's `self`).
    #[allow(dead_code)]
    pub(crate) const OBJ: u32 = BASE + 0x1000;

    /// World (at gp-0x848), its view object, the view's vtable, and the
    /// sub-object (vtable at +0xcc) the replay reads from.
    #[allow(dead_code)]
    pub(crate) const WORLD: u32 = BASE + 0x2000;

    #[allow(dead_code)]
    pub(crate) const VIEW: u32 = BASE + 0x2100;

    #[allow(dead_code)]
    pub(crate) const VT_VIEW: u32 = BASE + 0x2200;

    #[allow(dead_code)]
    pub(crate) const SUB: u32 = BASE + 0x2300;

    #[allow(dead_code)]
    pub(crate) const VT_SUB: u32 = BASE + 0x2400;

    /// The replay stream (a1 of WorldState_Read) and its vtable.
    #[allow(dead_code)]
    pub(crate) const STREAM: u32 = BASE + 0x2500;

    #[allow(dead_code)]
    pub(crate) const VT_STREAM: u32 = BASE + 0x2600;

    /// Snapshot pointer cell (`char **pp`) and its buffer for Replay_DeserializeSnapshot.
    #[allow(dead_code)]
    pub(crate) const PP: u32 = BASE + 0x4000;

    #[allow(dead_code)]
    pub(crate) const BUF: u32 = BASE + 0x4100;

    /// Fakes for the callees that have an override slot: each runs the fake
    /// (logs its registers, returns or unwinds) while the gate is set, and
    /// the body it replaced otherwise.
    macro_rules! oc653_fake {
        ($name:ident, $addr:expr, $gen:path) => {
            #[allow(dead_code)]
            fn $name(c: &mut Cpu) {
                if c.bus.read32(CTRL) != MAGIC {
                    return fall_back(c, prev_cell($name), $gen);
                }
                fake_call(c, $addr);
            }
        };
    }

    oc653_fake!(oc653_fake_002caa58, 0x002c_aa58, ee::s09::f_002caa58);

    oc653_fake!(oc653_fake_002cd8f8, 0x002c_d8f8, ee::s09::f_002cd8f8);

    oc653_fake!(oc653_fake_002cdce8, 0x002c_dce8, ee::s09::f_002cdce8);

    oc653_fake!(oc653_fake_002cbcc8, 0x002c_bcc8, ee::s09::f_002cbcc8);

    oc653_fake!(oc653_fake_0026d5e8, 0x0026_d5e8, ee::s07::f_0026d5e8);

    oc653_fake!(oc653_fake_0026ed88, 0x0026_ed88, ee::s07::f_0026ed88);

    oc653_fake!(oc653_fake_0026ed90, 0x0026_ed90, ee::s07::f_0026ed90);

    oc653_fake!(oc653_fake_0026e9b0, 0x0026_e9b0, ee::s07::f_0026e9b0);

    oc653_fake!(oc653_fake_0026ddc0, 0x0026_ddc0, ee::s07::f_0026ddc0);

    oc653_fake!(oc653_fake_0026e340, 0x0026_e340, ee::s07::f_0026e340);

    oc653_fake!(oc653_fake_0026de58, 0x0026_de58, ee::s07::f_0026de58);

    oc653_fake!(oc653_fake_003e6574, 0x003e_6574, ee::s14::f_003e6574);

    oc653_fake!(oc653_fake_003a6800, 0x003a_6800, ee::s13::f_003a6800);

    oc653_fake!(oc653_fake_00354c98, 0x0035_4c98, ee::s11::f_00354c98);

    oc653_fake!(oc653_fake_00355118, 0x0035_5118, ee::s11::f_00355118);

    oc653_fake!(oc653_fake_00344240, 0x0034_4240, ee::s11::f_00344240);

    oc653_fake!(oc653_fake_00357d28, 0x0035_7d28, ee::s11::f_00357d28);

    oc653_fake!(oc653_fake_0014dc80, 0x0014_dc80, ee::s01::f_0014dc80);

    oc653_fake!(oc653_fake_0014dfa8, 0x0014_dfa8, ee::s01::f_0014dfa8);

    oc653_fake!(oc653_fake_00103578, 0x0010_3578, ee::s00::f_00103578);

    oc653_fake!(oc653_fake_0012b788, 0x0012_b788, ee::s00::f_0012b788);

    oc653_fake!(oc653_fake_00229e58, 0x0022_9e58, ee::s05::f_00229e58);

    oc653_fake!(oc653_fake_0022e840, 0x0022_e840, ee::s05::f_0022e840);

    oc653_fake!(oc653_fake_00317d70, 0x0031_7d70, ee::s10::f_00317d70);

    oc653_fake!(oc653_fake_00316898, 0x0031_6898, ee::s10::f_00316898);

    oc653_fake!(oc653_fake_00316978, 0x0031_6978, ee::s10::f_00316978);

    oc653_fake!(oc653_fake_00244400, 0x0024_4400, ee::s06::f_00244400);

    oc653_fake!(oc653_fake_00244408, 0x0024_4408, ee::s06::f_00244408);

    oc653_fake!(oc653_fake_00417828, 0x0041_7828, ee::s15::f_00417828);

    /// Put the replaced-body fakes in their override slots (once per process).
    #[allow(dead_code)]
    pub(crate) fn oc653_hook_all() {
        hook(
            addr_of_mut!(ee::s09::OVERRIDE_002CAA58),
            oc653_fake_002caa58,
            prev_cell(oc653_fake_002caa58),
        );
        hook(
            addr_of_mut!(ee::s09::OVERRIDE_002CD8F8),
            oc653_fake_002cd8f8,
            prev_cell(oc653_fake_002cd8f8),
        );
        hook(
            addr_of_mut!(ee::s09::OVERRIDE_002CDCE8),
            oc653_fake_002cdce8,
            prev_cell(oc653_fake_002cdce8),
        );
        hook(
            addr_of_mut!(ee::s09::OVERRIDE_002CBCC8),
            oc653_fake_002cbcc8,
            prev_cell(oc653_fake_002cbcc8),
        );
        hook(
            addr_of_mut!(ee::s07::OVERRIDE_0026D5E8),
            oc653_fake_0026d5e8,
            prev_cell(oc653_fake_0026d5e8),
        );
        hook(
            addr_of_mut!(ee::s07::OVERRIDE_0026ED88),
            oc653_fake_0026ed88,
            prev_cell(oc653_fake_0026ed88),
        );
        hook(
            addr_of_mut!(ee::s07::OVERRIDE_0026ED90),
            oc653_fake_0026ed90,
            prev_cell(oc653_fake_0026ed90),
        );
        hook(
            addr_of_mut!(ee::s07::OVERRIDE_0026E9B0),
            oc653_fake_0026e9b0,
            prev_cell(oc653_fake_0026e9b0),
        );
        hook(
            addr_of_mut!(ee::s07::OVERRIDE_0026DDC0),
            oc653_fake_0026ddc0,
            prev_cell(oc653_fake_0026ddc0),
        );
        hook(
            addr_of_mut!(ee::s07::OVERRIDE_0026E340),
            oc653_fake_0026e340,
            prev_cell(oc653_fake_0026e340),
        );
        hook(
            addr_of_mut!(ee::s07::OVERRIDE_0026DE58),
            oc653_fake_0026de58,
            prev_cell(oc653_fake_0026de58),
        );
        hook(
            addr_of_mut!(ee::s14::OVERRIDE_003E6574),
            oc653_fake_003e6574,
            prev_cell(oc653_fake_003e6574),
        );
        hook(
            addr_of_mut!(ee::s13::OVERRIDE_003A6800),
            oc653_fake_003a6800,
            prev_cell(oc653_fake_003a6800),
        );
        hook(
            addr_of_mut!(ee::s11::OVERRIDE_00354C98),
            oc653_fake_00354c98,
            prev_cell(oc653_fake_00354c98),
        );
        hook(
            addr_of_mut!(ee::s11::OVERRIDE_00355118),
            oc653_fake_00355118,
            prev_cell(oc653_fake_00355118),
        );
        hook(
            addr_of_mut!(ee::s11::OVERRIDE_00344240),
            oc653_fake_00344240,
            prev_cell(oc653_fake_00344240),
        );
        hook(
            addr_of_mut!(ee::s11::OVERRIDE_00357D28),
            oc653_fake_00357d28,
            prev_cell(oc653_fake_00357d28),
        );
        hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014DC80),
            oc653_fake_0014dc80,
            prev_cell(oc653_fake_0014dc80),
        );
        hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014DFA8),
            oc653_fake_0014dfa8,
            prev_cell(oc653_fake_0014dfa8),
        );
        hook(
            addr_of_mut!(ee::s00::OVERRIDE_00103578),
            oc653_fake_00103578,
            prev_cell(oc653_fake_00103578),
        );
        hook(
            addr_of_mut!(ee::s00::OVERRIDE_0012B788),
            oc653_fake_0012b788,
            prev_cell(oc653_fake_0012b788),
        );
        hook(
            addr_of_mut!(ee::s05::OVERRIDE_00229E58),
            oc653_fake_00229e58,
            prev_cell(oc653_fake_00229e58),
        );
        hook(
            addr_of_mut!(ee::s05::OVERRIDE_0022E840),
            oc653_fake_0022e840,
            prev_cell(oc653_fake_0022e840),
        );
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317D70),
            oc653_fake_00317d70,
            prev_cell(oc653_fake_00317d70),
        );
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00316898),
            oc653_fake_00316898,
            prev_cell(oc653_fake_00316898),
        );
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00316978),
            oc653_fake_00316978,
            prev_cell(oc653_fake_00316978),
        );
        hook(
            addr_of_mut!(ee::s06::OVERRIDE_00244400),
            oc653_fake_00244400,
            prev_cell(oc653_fake_00244400),
        );
        hook(
            addr_of_mut!(ee::s06::OVERRIDE_00244408),
            oc653_fake_00244408,
            prev_cell(oc653_fake_00244408),
        );
        hook(
            addr_of_mut!(ee::s15::OVERRIDE_00417828),
            oc653_fake_00417828,
            prev_cell(oc653_fake_00417828),
        );
    }

    /// Write a `{int16 delta; fn}` pair at `vt + off` (the layout `VSlot` reads).
    #[allow(dead_code)]
    pub(crate) fn oc653_slot(c: &mut Cpu, vt: u32, off: u32, delta: u16, func: u32) {
        c.bus.write16(vt + off, delta);
        c.bus.write32(vt + off + 4, func);
    }

    /// The world chain the WorldState_* bodies read through gp-0x848: the
    /// view's vtable (slot 0x48 and 0x40 targets on the sub-object), and the
    /// replay stream's vtable (slot 0x10). Every indirect target is a fake
    /// address (the machine's miss hook).
    #[allow(dead_code)]
    pub(crate) fn oc653_world(c: &mut Cpu) {
        c.bus.write32(GAME_GP.wrapping_sub(0x848), WORLD);
        c.bus.write32(WORLD + 0x84, VIEW);
        c.bus.write32(VIEW, VT_VIEW);
        c.bus.write32(VIEW + 0xc, SUB);
        c.bus.write32(SUB + 0xcc, VT_SUB);
        c.bus.write32(STREAM, VT_STREAM);
        oc653_slot(c, VT_VIEW, 0x48, 0x20, FAKE + 0x50);
        oc653_slot(c, VT_SUB, 0x40, 0x30, FAKE + 0x40);
        oc653_slot(c, VT_STREAM, 0x10, 0x10, FAKE + 0x10);
    }

    use ssx3_ee_rt::funcs::register_functions;

    pub(crate) const OC683_CHILD_ENV: &str = "SSX3_OC683_CHILD";

    /// Logging stubs for the intra-shard callees the generated bodies call
    /// directly (through their override slots), and `oc683_install_stubs`
    /// putting them in the slots. Child process only: the stubs are not gated.
    macro_rules! oc683_stubs {
        ($($name:ident, $slot:ident, $addr:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    let ra = c.g[RA][0] as u32;
                    fakes::fake(c, $addr, ra)
                }
            )*
            fn oc683_install_stubs() {
                $(
                    fakes::hook(
                        addr_of_mut!(ee::s07::$slot),
                        $name,
                        fakes::prev_cell($name),
                    );
                )*
            }
        };
    }

    oc683_stubs! {
        oc683_stub_26d4d8, OVERRIDE_0026D4D8, 0x0026_d4d8;
        oc683_stub_26ddc0, OVERRIDE_0026DDC0, 0x0026_ddc0;
        oc683_stub_26de58, OVERRIDE_0026DE58, 0x0026_de58;
        oc683_stub_26e340, OVERRIDE_0026E340, 0x0026_e340;
        oc683_stub_26e448, OVERRIDE_0026E448, 0x0026_e448;
        oc683_stub_26e9b0, OVERRIDE_0026E9B0, 0x0026_e9b0;
        oc683_stub_26ed88, OVERRIDE_0026ED88, 0x0026_ed88;
        oc683_stub_26ed90, OVERRIDE_0026ED90, 0x0026_ed90;
        oc683_stub_26ee68, OVERRIDE_0026EE68, 0x0026_ee68;
        oc683_stub_26ef30, OVERRIDE_0026EF30, 0x0026_ef30;
        oc683_stub_26f4a0, OVERRIDE_0026F4A0, 0x0026_f4a0;
        oc683_stub_26f7f8, OVERRIDE_0026F7F8, 0x0026_f7f8;
        oc683_stub_270238, OVERRIDE_00270238, 0x0027_0238;
        oc683_stub_2702f8, OVERRIDE_002702F8, 0x0027_02f8;
        oc683_stub_28b180, OVERRIDE_0028B180, 0x0028_b180;
        oc683_stub_28f200, OVERRIDE_0028F200, 0x0028_f200;
    }

    /// Runs `body` in a child process whose function table is empty, so every
    /// cross-shard call lands in the fake hook, with the direct callees'
    /// slots stubbed (callees with no override slot cannot be faked in the
    /// test process). The parent re-runs the named test and checks it passed.
    pub(crate) fn oc683_in_child(test: &str, body: &dyn Fn()) {
        if std::env::var_os(OC683_CHILD_ENV).is_some() {
            oc683_install_stubs();
            return body();
        }
        // The running test's full path: the helper may live in another unit
        // than the test that calls it.
        let _ = test;
        let name = std::thread::current().name().unwrap_or(test).to_string();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([name.as_str(), "--exact", "--test-threads=1", "--nocapture"])
            .env(OC683_CHILD_ENV, "1")
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            out.status.success() && text.contains("1 passed"),
            "child run of {name}:\n{text}"
        );
    }

    /// Per-seed machine of the child tests: scrambled registers, the fake
    /// hooks (unwinding at a random call below `calls`) and an empty function
    /// table (set after `fresh` re-registered the generated one).
    pub(crate) fn oc683_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let r = machine(c, seed, salt, calls);
        register_functions(&[]);
        r
    }

    // The world the WorldState_* bodies read through `gp - 0x848`: the world
    // (view at +0x84), the view (vtable at +0, sub-object at +0xc), the
    // sub-object (vtable at +0xcc) and the replay stream (vtable at +0).
    pub(crate) const OC683_BASE: u32 = DATA + 0x20_0000;

    pub(crate) const OC683_WORLD: u32 = OC683_BASE + 0x100;

    pub(crate) const OC683_VIEW: u32 = OC683_BASE + 0x200;

    pub(crate) const OC683_VT_VIEW: u32 = OC683_BASE + 0x300;

    pub(crate) const OC683_SUB: u32 = OC683_BASE + 0x400;

    pub(crate) const OC683_VT_SUB: u32 = OC683_BASE + 0x500;

    pub(crate) const OC683_STREAM: u32 = OC683_BASE + 0x600;

    pub(crate) const OC683_VT_STREAM: u32 = OC683_BASE + 0x700;

    /// A `{ i16 delta; fn }` vtable entry at `vt + off`.
    pub(crate) fn oc683_slot(c: &mut Cpu, vt: u32, off: u32, delta: u16, func: u32) {
        c.bus.write16(vt + off, delta);
        c.bus.write32(vt + off + 4, func);
    }

    /// The world chain; every virtual target is a fake address (the miss hook).
    pub(crate) fn oc683_world(c: &mut Cpu) {
        c.bus.write32(GAME_GP.wrapping_sub(0x848), OC683_WORLD);
        c.bus.write32(OC683_WORLD + 0x84, OC683_VIEW);
        c.bus.write32(OC683_VIEW, OC683_VT_VIEW);
        c.bus.write32(OC683_VIEW + 0xc, OC683_SUB);
        c.bus.write32(OC683_SUB + 0xcc, OC683_VT_SUB);
        c.bus.write32(OC683_STREAM, OC683_VT_STREAM);
        oc683_slot(c, OC683_VT_VIEW, 0x48, 0x20, fakes::FAKE + 0x50);
        oc683_slot(c, OC683_VT_SUB, 0x40, 0x30, fakes::FAKE + 0x40);
        oc683_slot(c, OC683_VT_STREAM, 0x10, 0x10, fakes::FAKE + 0x10);
    }

    // The playback manager's file table: count at +0x50, 12-byte entries at
    // the pointer at +0x58 (key, pack data, ...), the async handle at +0x78.
    #[allow(dead_code)]
    pub(crate) const OC683_PM: u32 = DATA + 0x20_1000;

    #[allow(dead_code)]
    pub(crate) const OC683_PM_ENTRIES: u32 = DATA + 0x20_2000;

    /// The result the `0x3df690` fake returns (the async handle).
    #[allow(dead_code)]
    pub(crate) const OC683_PM_HANDLE: u32 = DATA + 0x20_3000;

    /// Three entries (keys 1 to 3, pack data set or not), a count of 0 to 3,
    /// a handle word that is negative or not, and a key of 0 to 4 (0 and 4
    /// never match).
    #[allow(dead_code)]
    pub(crate) fn oc683_file_table(c: &mut Cpu, r: &mut Rng, seed: u32) {
        c.bus.write32(OC683_PM + 0x50, seed % 4);
        c.bus.write32(OC683_PM + 0x58, OC683_PM_ENTRIES);
        for i in 0..3u32 {
            c.bus.write32(OC683_PM_ENTRIES + 12 * i, i + 1);
            let pack = if r.next_u32() & 1 == 0 {
                0
            } else {
                r.next_u32() | 1
            };
            c.bus.write32(OC683_PM_ENTRIES + 12 * i + 4, pack);
        }
        let handle = if r.next_u32() & 1 == 0 {
            0xffff_fff0
        } else {
            r.next_u32() & 0x7fff_ffff
        };
        c.bus.write32(OC683_PM + 0x78, handle);
        c.g[A0][0] = sx(OC683_PM);
        c.g[A1][0] = (seed / 4 % 5) as u64;
    }

    /// Miss hook of the StartFileLoad test: a logged fake, except that the
    /// file API call (`0x3df690`) returns the handle word at
    /// `OC683_PM_HANDLE` sign-extended (the fakes cannot force a negative).
    #[allow(dead_code)]
    pub(crate) fn oc683_sfl_miss(c: &mut Cpu, target: u32) {
        let handle = c.bus.read32(OC683_PM_HANDLE);
        fakes::fake_call(c, target);
        if target == 0x003d_f690 {
            c.g[V0][0] = sx(handle);
        }
    }

    /// `PlaybackMan_StartFileLoad(self, key)`: the async file open (`0x417828`
    /// builds the path, `0x3df690` starts the load), with its failure path.

    pub(crate) const OC683_STATE: u32 = DATA + 0x20_7000;

    #[allow(dead_code)]
    pub(crate) const OC683_BP: u32 = DATA + 0x20_a000;

    use ssx3_ee_rt::cpu::sx;
}
