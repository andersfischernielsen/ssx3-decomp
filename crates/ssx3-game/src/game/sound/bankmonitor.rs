//! `src/sound/bankmonitor.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::abi::r32;

use crate::call;
use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;

use crate::call::Callee;
use crate::call::Frame;

use crate::events::back_edge_unwinds;
use crate::events::deliver_event_here;
use crate::events::event_due;

pub(crate) use crate::game::fe::feasyncfile::shl32;

pub(crate) use crate::game::fe::festateloadhint::lqsp;
pub(crate) use crate::game::fe::festateloadhint::p_3 as p_2;
pub(crate) use crate::game::fe::festateloadhint::sqsp;
pub(crate) use crate::game::fe::festatetrophyroom::r;

use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;

use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x002b_43d8,
        music_player_load_loop_bank,
        "MusicPlayer_LoadLoopBank",
    ),
    (
        0x003d_b040,
        spch_notify_part_callback,
        "SPCH_NotifyPartCallback",
    ),
    (
        0x002b_04d8,
        speech_instance_play_event,
        "SpeechInstance_PlayEvent",
    ),
    (
        0x002a_fd40,
        speech_instance_load_events,
        "SpeechInstance_LoadEvents",
    ),
    (
        0x002b_0088,
        speech_instance_load_speech_inf,
        "SpeechInstance_LoadSpeechInf",
    ),
    (0x002b_1c50, song_instance_ctor, "SongInstance_ctor"),
    (0x002b_28c0, music_player_ctor, "MusicPlayer_ctor"),
    (0x003d_4900, path_track_get_beat, "PATH_TrackGetBeat"),
    (
        0x003d_53b8,
        path_find_playing_track_id,
        "PATH_FindPlayingTrackId",
    ),
];

/// Same-shard direct callees used above.
pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    pub(crate) use crate::game::ai::ai::callee::SPCH_FIND_BANK_TYPE;

    pub(crate) use crate::game::fe::feasyncfile::callee::SND_BANK_LOAD as SND_BANK_LOAD_2;

    pub(crate) use crate::game::fe::feasyncfile::callee::SONG_INSTANCE_PICK_RANDOM_LOOP;

    pub(crate) use crate::game::fe::feasyncfile::callee::SPRINTF_6 as SPRINTF_4;

    pub const STR_CASE_CMP: Callee = Callee {
        addr: 0x0041_aa88,
        f: ee::s15::f_0041aa88,
    };

    pub const SLOGIN_MC_GET_PORT_SLOT: Callee = Callee {
        addr: 0x003f_a1d0,
        f: ee::s14::f_003fa1d0,
    };

    pub const MEMCARD_REQUEST_GET_INFO_NOW: Callee = Callee {
        addr: 0x002c_67e8,
        f: ee::s08::f_002c67e8,
    };

    pub const PATH_DATA_READ_INT: Callee = Callee {
        addr: 0x0026_ba68,
        f: ee::s07::f_0026ba68,
    };

    pub const USTR_TO_ASCII: Callee = Callee {
        addr: 0x002c_2580,
        f: ee::s08::f_002c2580,
    };
}

/// Cross-shard calls the generator emitted as `call_indirect(c, addr)`: they
/// resolve through the function table like the original's `jal`.
pub(crate) mod table_callee {}

/// `gp`-relative globals used here.
pub(crate) mod g {}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod table {}

/// Addresses the generator emitted as `call_indirect` (outside the shard's
/// own direct-call set, so no readable alias is needed here).
pub(crate) mod addr {}

// ---------------------------------------------------------------------------
// Bank monitor

// ---------------------------------------------------------------------------
// Path / track table

// ---------------------------------------------------------------------------
// Music player

// ---------------------------------------------------------------------------
// Song / world trigger instances

// ---------------------------------------------------------------------------
// Path platform table.

// ---------------------------------------------------------------------------
// Speech / music / world trigger.

/// The speech system's event contexts: 10 slots of 0x20 bytes from
/// `sys + 0x18`, each remembering who/where a speech event came from for a
/// few seconds so a line that starts later can still be attributed.
pub(crate) mod speech_ctx {}

// ---------------------------------------------------------------------------
// PATH_PlatRefreshStatus.

// ---------------------------------------------------------------------------
// Music player.

// ---------------------------------------------------------------------------
// Bank monitor.

// ---------------------------------------------------------------------------
// Helpers.

/// `a + off` (32-bit address arithmetic).
#[inline(always)]
pub(crate) fn p(a: u32, off: u32) -> u32 {
    a.wrapping_add(off)
}

/// A `gp`-relative global.
#[inline(always)]
pub(crate) fn gp(c: &Cpu, off: i32) -> u32 {
    r32(c, GP).wrapping_add(off as u32)
}

/// `lw reg, gp+off`.
#[inline(always)]
pub(crate) fn load_gp(c: &mut Cpu, reg: usize, off: i32) {
    let a = gp(c, off);
    c.g[reg][0] = Addr(a).lw(c);
}

/// `addu` of two register values (32-bit, sign-extended).
#[inline(always)]
pub(crate) fn add32(a: u64, b: u64) -> u64 {
    sx((a as u32).wrapping_add(b as u32))
}

/// The common epilogue tail: `addiu sp, sp, size; jr ra`.
#[inline(always)]
pub(crate) fn leave(c: &mut Cpu, size: u32) {
    let ra = r32(c, RA);
    c.g[SP][0] = sx(sp(c).wrapping_add(size));
    c.pc = ra;
}

// ---------------------------------------------------------------------------
// Music player.

// ---------------------------------------------------------------------------
// SPCH_NotifyPartCallback: walk a bank's part list, find the instrument that
// matches, and hand it to the bank's callback.

/// `void SPCH_NotifyPartCallback(void* self, SPCH_Bank* bank, int index, void* callbackTable)`
/// (0x3db040): the bank descriptor at `bank` lists `bank[7] & 0xf` parts
/// starting at `bank + ((bank[6] << 1) + 3 & 0x3fc) + 0xc`; for each part whose
/// instrument matches, call the bank callback (`callbackTable[instrument]`)
/// with the part's data. The port accepts all `__entries` resume labels and
/// delivers loop events at the same heads.
pub fn spch_notify_part_callback(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc = c.pc as u32;
        loop {
            match pc {
                0x003d_b040 => {
                    c.cycles += 18;
                    let frame = Frame::open(c, 0xa0);
                    c.g[V0][0] = 0x45_0000;
                    frame.save(c, 22, 0x80);
                    frame.save(c, 21, 0x70);
                    c.g[S6][0] = c.g[V0][0];
                    frame.save(c, 19, 0x50);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x70));
                    frame.save(c, 17, 0x30);
                    c.g[S3][0] = c.g[A0][0];
                    frame.save(c, 16, 0x20);
                    c.g[S1][0] = c.g[A2][0];
                    frame.save(c, 31, 0x90);
                    c.g[S0][0] = c.g[A1][0];
                    frame.save(c, 20, 0x60);
                    frame.save(c, 18, 0x40);
                    c.g[V1][0] = Addr(c.g[V0][0] as u32).off(0x8).lw(c);
                    c.g[S5][0] = c.g[A3][0];
                    pc = if c.g[V1][0] == 0 {
                        0x003d_b1dc
                    } else {
                        0x003d_b088
                    };
                }
                0x003d_b088 => {
                    c.cycles += 17;
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    callee::SPCH_FIND_BANK_TYPE.call(c, 0x003d_b090)?;
                    c.g[V1][0] = Addr(c.g[S0][0] as u32).off(0x6).lbu(c);
                    c.g[V0][0] = sx((c.g[S1][0] as u32) << 1);
                    c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A1][0] = Addr(c.g[S0][0] as u32).off(0x7).lbu(c);
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 1);
                    c.g[A0][0] = Addr(c.g[V0][0] as u32).off(0xc).lhu(c);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x3));
                    c.g[S2][0] = c.g[A1][0] & 0xf;
                    c.g[V1][0] = c.g[V1][0] & 0x3fc;
                    c.g[A0][0] = sx((c.g[A0][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0xc));
                    c.g[S1][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[S4][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    let done = c.g[S2][0] == 0;
                    c.g[A2][0] = 0;
                    pc = if done { 0x003d_b1dc } else { 0x003d_b0cc };
                }
                0x003d_b0cc => {
                    c.cycles += 1;
                    c.g[V0][0] = sx((c.g[A2][0] as u32) << 1);
                    pc = 0x003d_b0d0;
                }
                0x003d_b0d0 => {
                    c.cycles += 11;
                    c.g[S0][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A2][0] as u32));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S4][0] as u32));
                    c.g[A0][0] = Addr(c.g[V0][0] as u32).off(0x2).lbu(c);
                    c.g[A1][0] = Addr(c.g[V0][0] as u32).lbu(c);
                    c.g[T1][0] = Addr(c.g[V0][0] as u32).off(0x1).lbu(c);
                    c.g[V1][0] = (c.g[A0][0] < 0x6u64) as u64;
                    let sp0 = c.g[SP][0] as u32;
                    Addr(sp0).sw(c, c.g[A1][0]);
                    Addr(sp0.wrapping_add(0x4)).sw(c, c.g[T1][0]);
                    let skip = c.g[V1][0] == 0;
                    Addr(sp0.wrapping_add(0x8)).sw(c, c.g[A0][0]);
                    pc = if skip { 0x003d_b1cc } else { 0x003d_b0fc };
                }
                0x003d_b0fc => {
                    c.cycles += 7;
                    c.g[V0][0] = 0x49_0000;
                    c.g[V1][0] = sx((c.g[A0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x5ba0));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    let target = Addr(c.g[V1][0] as u32).lw(c) as u32;
                    c.g[A0][0] = sx(target);
                    pc = match target {
                        0x003d_b118 => 0x003d_b118,
                        0x003d_b1cc => 0x003d_b1cc,
                        _ => {
                            c.jump_out(target, 0x003d_b040, 0x003d_b204);
                            return Ok(());
                        }
                    };
                }
                0x003d_b118 => {
                    c.cycles += 6;
                    c.g[V0][0] = Addr(c.g[S1][0] as u32).off(0x4).lbu(c);
                    c.g[S0][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1));
                    c.g[A0][0] = 0;
                    c.g[T2][0] = sx((c.g[V0][0] as u32) >> 2);
                    let none = c.g[T2][0] == 0;
                    c.g[T0][0] = 0;
                    pc = if none { 0x003d_b1a8 } else { 0x003d_b130 };
                }
                0x003d_b130 => {
                    c.cycles += 6;
                    c.g[V0][0] = Addr(c.g[S1][0] as u32).off(0x8).lbu(c);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[A2][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[V1][0] = Addr(c.g[A2][0] as u32).off(0x2).lbu(c);
                    let found = c.g[V1][0] == c.g[T1][0];
                    pc = if found {
                        c.g[T0][0] = 1;
                        0x003d_b1a8
                    } else {
                        0x003d_b148
                    };
                }
                0x003d_b148 => {
                    c.cycles += 2;
                    c.g[A3][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    pc = 0x003d_b150;
                }
                0x003d_b150 => {
                    c.cycles += 3;
                    c.g[V0][0] = Addr(c.g[A2][0] as u32).off(0x8).lbu(c);
                    let hit = c.g[V0][0] == c.g[T1][0];
                    c.g[A0][0] = 0;
                    pc = if hit { 0x003d_b178 } else { 0x003d_b15c };
                }
                0x003d_b15c => {
                    c.cycles += 1;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    pc = 0x003d_b160;
                }
                0x003d_b160 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[A0][0] as i64) < 4i64) as u64;
                    let out = c.g[V0][0] == 0;
                    c.g[V0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    pc = if out { 0x003d_b17c } else { 0x003d_b16c };
                }
                0x003d_b16c => {
                    c.cycles += 3;
                    c.g[V1][0] = Addr(c.g[V0][0] as u32).off(0x8).lbu(c);
                    let more = c.g[V1][0] != c.g[T1][0];
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    if more {
                        if back_edge_unwinds(c, 0x003d_b160) {
                            return Ok(());
                        }
                        pc = 0x003d_b160;
                    } else {
                        pc = 0x003d_b178;
                    }
                }
                0x003d_b178 => {
                    c.cycles += 1;
                    c.g[T0][0] = 1;
                    pc = 0x003d_b17c;
                }
                0x003d_b17c => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[A3][0] as i64) < (c.g[T2][0] as i64)) as u64;
                    let out = c.g[V0][0] == 0;
                    c.g[A0][0] = c.g[A3][0];
                    pc = if out { 0x003d_b1a8 } else { 0x003d_b188 };
                }
                0x003d_b188 => {
                    c.cycles += 7;
                    c.g[V0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A3][0] as u32));
                    c.g[V1][0] = Addr(c.g[V0][0] as u32).off(0x8).lbu(c);
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[A2][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = Addr(c.g[A2][0] as u32).off(0x2).lbu(c);
                    let more = c.g[V0][0] != c.g[T1][0];
                    c.g[A3][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    if more {
                        if back_edge_unwinds(c, 0x003d_b150) {
                            return Ok(());
                        }
                        pc = 0x003d_b150;
                    } else {
                        pc = 0x003d_b1a4;
                    }
                }
                0x003d_b1a4 => {
                    c.cycles += 1;
                    c.g[T0][0] = 1;
                    pc = 0x003d_b1a8;
                }
                0x003d_b1a8 => {
                    c.cycles += 2;
                    let skip = c.g[T0][0] == 0;
                    c.g[V0][0] = sx((c.g[T1][0] as u32) << 2);
                    pc = if skip { 0x003d_b1cc } else { 0x003d_b1b0 };
                }
                0x003d_b1b0 => {
                    c.cycles += 7;
                    c.g[V1][0] = sx((c.g[S6][0] as u32).wrapping_sub(0x70));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S5][0] as u32));
                    c.g[T0][0] = Addr(c.g[V1][0] as u32).off(0x8).lw(c);
                    c.g[A2][0] = Addr(c.g[V0][0] as u32).lw(c);
                    c.g[A0][0] = c.g[S3][0];
                    let target = c.g[T0][0] as u32;
                    let sp0 = c.g[SP][0] as u32;
                    c.g[A3][0] = Addr(sp0).off(0x10).lw(c);
                    call_ptr(c, target, 0x003d_b1cc)?;
                    pc = 0x003d_b1cc;
                }
                0x003d_b1cc => {
                    c.cycles += 4;
                    c.g[A2][0] = c.g[S0][0];
                    c.g[V0][0] = ((c.g[A2][0] as i64) < (c.g[S2][0] as i64)) as u64;
                    let more = c.g[V0][0] != 0;
                    c.g[V0][0] = sx((c.g[A2][0] as u32) << 1);
                    if more {
                        if back_edge_unwinds(c, 0x003d_b0d0) {
                            return Ok(());
                        }
                        pc = 0x003d_b0d0;
                    } else {
                        pc = 0x003d_b1dc;
                    }
                }
                0x003d_b1dc => {
                    c.cycles += 10;
                    let frame = Frame { size: 0xa0 };
                    frame.restore(c, 31, 0x90);
                    frame.restore(c, 22, 0x80);
                    frame.restore(c, 21, 0x70);
                    frame.restore(c, 20, 0x60);
                    frame.restore(c, 19, 0x50);
                    frame.restore(c, 18, 0x40);
                    frame.restore(c, 17, 0x30);
                    frame.restore(c, 16, 0x20);
                    let ra = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
                    c.pc = ra;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x003d_b040, 0x003d_b204);
                    return Ok(());
                }
            }
        }
    })
}

/// `int PATH_PlatStopTrackSound(int idx)` (0x2af838): stop the platform's
/// track sound through the sound system and mark the platform stopped.
pub fn path_plat_stop_track_sound(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 12;
        let frame = Frame::open(c, 0x20);
        c.g[V0][0] = 0x004d_3e98;
        frame.save_ra(c, 0);
        c.g[A0][0] = sx((c.g[A0][0] as u32) << 2);
        sqsp(c, 16, 0x10);
        c.g[A0][0] = abi::addu(c.g[A0][0], c.g[V0][0]);
        c.g[S0][0] = Addr(c.g[A0][0] as u32).lw(c);
        call::call_ptr(c, 0x003b_58a0, 0x002a_f85c)?;
        c.g[V0][0] = Addr(p_2(r32(c, S0), 0x64)).lb(c);
        let stopped = c.g[V0][0] == 0;
        if !stopped {
            c.cycles += 5;
            c.g[V0][0] = Addr(p_2(r32(c, S0), 0x6c)).lw(c);
            c.g[A0][0] = Addr(p_2(c.g[V0][0] as u32, 4)).lw(c);
            call::call_ptr(c, 0x003b_89e0, 0x002a_f874)?;
        } else {
            c.cycles += 2;
            c.g[A0][0] = Addr(c.g[S0][0] as u32).lw(c);
            call::call_ptr(c, 0x003b_78f8, 0x002a_f884)?;
        }
        c.cycles += 9;
        call::call_ptr(c, 0x003b_58d8, 0x002a_f88c)?;
        c.g[V1][0] = 1;
        c.g[RA][0] = Addr(c.g[SP][0] as u32).ld(c);
        Addr(p_2(r32(c, S0), 0x65)).sb(c, c.g[V1][0]);
        c.g[V0][0] = 0;
        lqsp(c, 16, 0x10);
        let ra = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
        c.pc = ra;
        Ok(())
    });
}

// ---------------------------------------------------------------------------
// Sound banks, AI and camera.

// ---------------------------------------------------------------------------
// Audio.

// ---------------------------------------------------------------------------
// Bank monitor.

/// `MusicPlayer_LoadLoopBank` (0x2b43d8): pick a random loop of the current
/// song, build its bank name and queue the bank load asynchronously.
pub fn music_player_load_loop_bank(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 8;
        let frame = Frame::open(c, 0x130);
        frame.save(c, S0, 0x120);
        frame.save(c, S1, 0x110);
        let this = r(c, A0);
        c.g[S0][0] = sx(this);
        frame.save_ra(c, 0x100);
        let song = Addr(p(this, 0x408)).lw(c);
        c.g[A0][0] = song;
        if song != 0 {
            c.cycles += 4;
            c.g[V1][0] = Addr(r(c, A0)).lw(c);
            c.g[V0][0] = Addr(p(r(c, V1), 0x40)).lw(c);
            let no_loop = c.g[V0][0] == 0;
            c.g[S1][0] = Addr(p(r(c, A0), 0x34)).lw(c);
            if !no_loop {
                c.cycles += 21;
                c.g[RA][0] = sx(0x002b_4410);
                callee::SONG_INSTANCE_PICK_RANDOM_LOOP.call(c, 0x002b_4410)?;
                c.g[A2][0] = Addr(p(r(c, S0), 0x408)).lw(c);
                c.g[V0][0] = shl32(c.g[V0][0], 5);
                c.g[V0][0] = sx(r(c, V0).wrapping_add(0x44));
                c.g[A1][0] = 0x004a_0000;
                c.g[A3][0] = Addr(r(c, A2)).lw(c);
                c.g[A0][0] = c.g[SP][0];
                c.g[A1][0] = sx(0x004a_0000u32.wrapping_add(0x36e0));
                c.g[A2][0] = sx(r(c, A2).wrapping_add(0x60));
                c.g[RA][0] = sx(0x002b_4438);
                c.g[A3][0] = sx(r(c, A3).wrapping_add(r(c, V0)));
                call_ptr(c, callee::SPRINTF_4, 0x002b_4438)?;
                c.g[V1][0] = Addr(r(c, S0)).lw(c);
                c.g[A1][0] = c.g[S1][0];
                c.g[A2][0] = c.g[SP][0];
                c.g[A3][0] = 0x100;
                c.g[RA][0] = sx(0x002b_4450);
                c.g[A0][0] = Addr(r(c, V1)).lw(c);
                call_ptr(c, callee::SND_BANK_LOAD_2, 0x002b_4450)?;
                c.g[V1][0] = Addr(p(r(c, S0), 0x408)).lw(c);
                c.g[V0][0] = 1;
                Addr(p(r(c, V1), 0x38)).sw(c, c.g[V0][0]);
            }
            c.cycles += 1;
            frame.restore(c, S0, 0x120);
        } else {
            frame.restore(c, S0, 0x120);
        }
        c.cycles += 4;
        frame.restore(c, S1, 0x110);
        frame.restore_ra(c, 0x100);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Sound platform.

// ---------------------------------------------------------------------------
// Speech instance creation.

// ---------------------------------------------------------------------------
// PATH platform volume.

// ---------------------------------------------------------------------------
// Music banks and menu items.

// ---------------------------------------------------------------------------
// BankMonitor_StopByBank (0x00002ad650).

pub(crate) mod speech_stream_ready {}

pub(crate) mod song_set_volume {}

pub(crate) mod path {}

// ---------------------------------------------------------------------------
// PATH_ServiceQueues (0x3d1e80)

// -- 0x003d54e8 PATH_UpdateTick42 --------------------------------------------

// ---------------------------------------------------------------------------
// MusicPlayer_PathCmdA (0x2b3c28, bankmonitor.cpp)

// ---------------------------------------------------------------------------
// PATH_PlatGetQueuedEntryValue (0x2aeaa8, bankmonitor.cpp)

// ---------------------------------------------------------------------------
// MusicPlayer_SetVolumePercent (0x2b3d10, bankmonitor.cpp)

// ---------------------------------------------------------------------------
// BankMonitor_AddInstance (0x2acfe0, bankmonitor.cpp)

// ---------------------------------------------------------------------------
// PATH_TrackGetQueuedCount

// ---------------------------------------------------------------------------
// PATH_PlatGetTrackState.

pub(crate) mod path_f {}

pub(crate) mod plat_queue_mon {}

pub(crate) mod plat_queue_callee {}

// ---------------------------------------------------------------------------
// BankMonitor_FindFreeInstance (0x2acf60)

// ---------------------------------------------------------------------------
// PATH_UpdateTick20 (0x3d54c8)

// ---------------------------------------------------------------------------
// PATH_PlatQueue (0x2ae7a8)

// ---------------------------------------------------------------------------
// SpeechInstance_PlayEvent (0x2b04d8)

/// The speech system (`*(gp + 0x6c4)`): the stream array (+0), the
/// instance table (+4), per-language path prefixes (0x14 bytes each from
/// +0x158) and the speech player object (+0x1bc vtable).
pub(crate) const SPEECH_PLAY_SYSTEM_GP: u32 = 0x6c4;

pub(crate) const SPEECH_PLAY_LANG_PREFIXES: u64 = 0x158;

pub(crate) const SPEECH_PLAY_PLAYER_VTABLE: u32 = 0x1bc;

/// The bank monitor: `*(*system) + 0x1d8` (the stream array's first word).
pub(crate) const SPEECH_PLAY_MONITOR: u32 = 0x1d8;

/// A speech instance: its id (+0), stream slot (+4), bank count (+0xf0)
/// and bank pointers (+0xf4), and the play parameters (+0x8c8..+0x8fc).
pub(crate) const SPEECH_PLAY_STREAM: u32 = 0x4;

pub(crate) const SPEECH_PLAY_BANK_COUNT: u32 = 0xf0;

pub(crate) const SPEECH_PLAY_BANKS: u32 = 0xf4;

/// An event: id (+0), argument (+4), context key (u16 +0xc).
pub(crate) const SPEECH_PLAY_EVENT_ARG: u32 = 0x4;

pub(crate) const SPEECH_PLAY_EVENT_KEY: u32 = 0xc;

/// `"%s%s%s.dat"` and `"data/"`; the two timer parameter blocks.
pub(crate) const SPEECH_PLAY_FORMAT: u64 = 0x0048_32f8;

pub(crate) const SPEECH_PLAY_DATA_DIR: u64 = 0x004a_3590;

pub(crate) const SPEECH_PLAY_TIMER_PLAYING: u32 = 0x004a_37d8;

pub(crate) const SPEECH_PLAY_TIMER_IDLE: u32 = 0x004a_37e0;

pub(crate) const SPEECH_PLAY_HAS_ID: Callee = Callee {
    addr: 0x002a_fa58,
    f: ee::s08::SpeechBank_HasId,
};

/// The speech system pointer (`lw gp+0x6c4`).
pub(crate) fn speech_play_system(c: &mut Cpu) -> u64 {
    let gp = r32(c, GP);
    Addr(gp.wrapping_add(SPEECH_PLAY_SYSTEM_GP)).lw(c)
}

/// The player's start call (vtable slot 8) with the instance's play
/// parameters; `t1` is the timer argument (-1, or the instance's +0x8c8).
/// The registers the two call sites leave differ only in `t1`.
pub(crate) fn speech_play_start(
    c: &mut Cpu,
    system: u64,
    t1: Option<u64>,
    ret: u32,
) -> crate::call::Flow {
    let inst = r32(c, S2);
    let event = r32(c, S4);
    let params = sp(c);
    c.g[A2][0] = sx(params.wrapping_add(0x10));
    let gain = Addr(inst.wrapping_add(0x8fc)).lw(c);
    c.g[V0][0] = gain;
    let vt = Addr((system as u32).wrapping_add(SPEECH_PLAY_PLAYER_VTABLE)).lw(c);
    c.g[V1][0] = vt;
    c.g[A3][0] = Addr(event.wrapping_add(SPEECH_PLAY_EVENT_ARG)).lw(c);
    Addr(params).sw(c, gain);
    let slot = crate::call::VSlot::read(c, vt, 8);
    c.g[A0][0] = slot.this(system);
    c.g[A1][0] = Addr(inst.wrapping_add(SPEECH_PLAY_STREAM)).lw(c);
    c.g[V0][0] = slot.func;
    c.g[T0][0] = Addr(inst.wrapping_add(0x8cc)).lw(c);
    c.g[T1][0] = match t1 {
        Some(v) => v,
        None => Addr(inst.wrapping_add(0x8c8)).lw(c),
    };
    c.g[T2][0] = Addr(inst.wrapping_add(0x8d0)).lw(c);
    c.lwc1(12, inst.wrapping_add(0x8f4));
    c.g[T3][0] = Addr(inst.wrapping_add(0x8f8)).lw(c);
    call_ptr(c, slot.func as u32, ret)
}

/// `int SpeechInstance_PlayEvent(SpeechInstance* self, SpeechEvent* ev)`
/// (0x2b04d8): finds the bank holding the event id (the bank at index `id`
/// first, else the last of the instance's banks whose id matches), applies
/// the event context (`SpeechSystem_ApplyEventContext`); with neither,
/// returns -1. Otherwise it builds the bank's stream path (`sprintf(buf,
/// "%s%s%s.dat", "data/", lang prefix, bank name)`, the language from the
/// name's suffix), asks the player for a stream handle, and:
/// - stream slot idle: sets the stream's volume scale pointer (when the
///   player gives one) and returns the player's start call (slot 8) with
///   the instance's timer argument;
/// - stream busy: starts with timer -1 and, on success, queues a bank
///   monitor timer for the queued start (playing: time remaining as the
///   delay, else 200), returning the start result.
///
/// Frame 0x170 (s0..s4; the path buffer at sp+0x10).
pub fn speech_instance_play_event(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 18;
        let frame = Frame::open(c, 0x170);
        frame.save(c, S1, 0x150);
        frame.save(c, S2, 0x140);
        frame.save(c, S3, 0x130);
        c.g[S2][0] = c.g[A0][0];
        frame.save(c, S4, 0x120);
        c.g[S1][0] = sx(r32(c, S2).wrapping_add(SPEECH_PLAY_BANKS));
        frame.save(c, S0, 0x160);
        c.g[S4][0] = c.g[A1][0];
        frame.save_ra(c, 0x110);
        c.g[S3][0] = u64::MAX;
        // The bank at index `id` first.
        let id = Addr(r32(c, S4)).lw(c);
        c.g[A1][0] = id;
        let at = r32(c, S1).wrapping_add((id as u32) << 2);
        c.g[V0][0] = sx(at);
        c.g[A0][0] = Addr(at).lw(c);
        SPEECH_PLAY_HAS_ID.call(c, 0x002b_0518)?;
        if c.g[V0][0] != 0 {
            c.cycles += 2;
            c.g[S3][0] = Addr(r32(c, S4)).lw(c);
        } else {
            // Else scan every bank; the last match wins.
            c.g[V0][0] = Addr(r32(c, S2).wrapping_add(SPEECH_PLAY_BANK_COUNT)).lw(c);
            c.cycles += 2;
            c.g[S0][0] = 0;
            if (c.g[V0][0] as i64) > 0 {
                c.cycles += 2;
                c.g[A0][0] = Addr(r32(c, S1)).lw(c);
                loop {
                    c.cycles += 9;
                    c.g[A1][0] = Addr(r32(c, S4)).lw(c);
                    c.g[S1][0] = sx(r32(c, S1).wrapping_add(4));
                    SPEECH_PLAY_HAS_ID.call(c, 0x002b_0544)?;
                    if c.g[V0][0] != 0 {
                        c.g[S3][0] = c.g[S0][0];
                    }
                    let count = Addr(r32(c, S2).wrapping_add(SPEECH_PLAY_BANK_COUNT)).lw(c);
                    c.g[S0][0] = sx(r32(c, S0).wrapping_add(1));
                    c.g[V0][0] = ((c.g[S0][0] as i64) < (count as i64)) as u64;
                    if c.g[V0][0] == 0 {
                        break;
                    }
                    c.g[A0][0] = Addr(r32(c, S1)).lw(c);
                    if event_due(c) {
                        deliver_event_here(c, 0x002b_0538);
                    }
                }
            }
        }
        c.cycles += 2;
        c.g[A0][0] = speech_play_system(c);
        let mut found = (c.g[S3][0] as i64) >= 0;
        if found {
            c.cycles += 5;
            let inst = r32(c, S2);
            c.g[A1][0] = Addr(inst).lw(c);
            c.g[A2][0] = Addr(r32(c, S4).wrapping_add(SPEECH_PLAY_EVENT_KEY)).lhu(c);
            Callee {
                addr: 0x002b_1520,
                f: ee::s08::SpeechSystem_ApplyEventContext,
            }
            .call(c, 0x002b_0570)?;
            found = c.g[V0][0] != 0;
            c.g[V0][0] = sx(r32(c, S3) << 2);
        }
        if !found {
            c.cycles += 1;
            c.g[V0][0] = u64::MAX;
            c.cycles += 1;
            frame.restore(c, S0, 0x160);
        } else {
            // The stream path: "data/" + language prefix + bank name + ".dat".
            c.cycles += 40;
            let bank_slot = r32(c, S2)
                .wrapping_add(SPEECH_PLAY_BANKS)
                .wrapping_add(r32(c, V0));
            c.g[S0][0] = sx(bank_slot);
            let bank = Addr(bank_slot).lw(c);
            c.g[A0][0] = sx((bank as u32).wrapping_add(4));
            Callee {
                addr: 0x002b_03b8,
                f: ee::s08::Speech_GetLanguageFromSuffix,
            }
            .call(c, 0x002b_058c)?;
            c.g[V1][0] = 0x14;
            let system = speech_play_system(c);
            c.mult(0, V0, V0, V1);
            let bank = Addr(r32(c, S0)).lw(c);
            c.g[A1][0] = SPEECH_PLAY_FORMAT;
            c.g[A2][0] = SPEECH_PLAY_DATA_DIR;
            c.g[A0][0] = sx(sp(c).wrapping_add(0x10));
            c.g[T0][0] = sx((bank as u32).wrapping_add(4));
            let prefix = sx(r32(c, V0).wrapping_add(SPEECH_PLAY_LANG_PREFIXES as u32));
            c.g[V0][0] = prefix;
            c.g[A3][0] = sx((system as u32).wrapping_add(prefix as u32));
            call_ptr(c, 0x0041_7828, 0x002b_05c0)?; // sprintf
                                                    // The player's stream handle for the path.
            let system = speech_play_system(c);
            c.g[A3][0] = system;
            let bank = Addr(r32(c, S0)).lw(c);
            let vt = Addr((system as u32).wrapping_add(SPEECH_PLAY_PLAYER_VTABLE)).lw(c);
            c.g[V1][0] = vt;
            c.g[A2][0] = Addr((bank as u32).wrapping_add(0x40)).lw(c);
            let slot = crate::call::VSlot::read(c, vt, 0x10);
            c.g[V0][0] = slot.func;
            c.g[A1][0] = Addr(r32(c, S2)).lw(c);
            c.g[A0][0] = slot.this(system);
            call_ptr(c, slot.func as u32, 0x002b_05e4)?;
            c.g[S1][0] = c.g[V0][0];
            // Time left on the instance's stream slot, and its state.
            c.g[A1][0] = Addr(r32(c, S2).wrapping_add(SPEECH_PLAY_STREAM)).lw(c);
            let system = speech_play_system(c);
            c.g[V0][0] = system;
            c.g[A0][0] = Addr(system as u32).lw(c);
            Callee {
                addr: 0x002a_ae78,
                f: ee::s08::StreamArray_GetTimeRemaining,
            }
            .call(c, 0x002b_05f8)?;
            c.f[1] = FpuF32(c.f[0]).to_i32() as u32;
            c.g[S3][0] = sx(c.f[1]);
            c.g[A1][0] = Addr(r32(c, S2).wrapping_add(SPEECH_PLAY_STREAM)).lw(c);
            let system = speech_play_system(c);
            c.g[V0][0] = system;
            c.g[A0][0] = Addr(system as u32).lw(c);
            Callee {
                addr: 0x002a_ae08,
                f: ee::s08::StreamArray_GetState,
            }
            .call(c, 0x002b_0610)?;
            let busy = c.g[V0][0] != 0;
            c.g[V0][0] = speech_play_system(c);
            if busy {
                c.cycles += 5;
                c.g[A1][0] = Addr(r32(c, S2).wrapping_add(SPEECH_PLAY_STREAM)).lw(c);
                c.g[A0][0] = Addr(r32(c, V0)).lw(c);
                Callee {
                    addr: 0x002a_b028,
                    f: ee::s08::StreamArray_IsPlaying,
                }
                .call(c, 0x002b_0624)?;
                let playing = c.g[V0][0] != 0;
                let system = speech_play_system(c);
                c.g[T0][0] = system;
                c.cycles += 18;
                let ret = if playing { 0x002b_0668 } else { 0x002b_06d0 };
                speech_play_start(c, system, Some(u64::MAX), ret)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[V0][0] = 0x4a_0000;
                if (c.g[S0][0] as i64) >= 0 {
                    // Queue the bank-monitor timer for the start.
                    let system = speech_play_system(c);
                    c.g[V1][0] = system;
                    if playing {
                        c.cycles += 8;
                        c.g[A2][0] = Addr(SPEECH_PLAY_TIMER_PLAYING).read_u64_unaligned(c);
                        c.g[A1][0] = c.g[S3][0];
                    } else {
                        c.cycles += 7;
                        c.g[A2][0] = Addr(SPEECH_PLAY_TIMER_IDLE).read_u64_unaligned(c);
                        c.g[A1][0] = 0xc8;
                    }
                    c.g[V0][0] = Addr(system as u32).lw(c);
                    c.g[A3][0] = c.g[S2][0];
                    c.g[T1][0] = c.g[S1][0];
                    c.cycles += 6;
                    c.g[T0][0] = c.g[S0][0];
                    let streams = Addr(r32(c, V0)).lw(c);
                    c.g[T2][0] = 0;
                    c.g[T3][0] = 0;
                    c.g[A0][0] = sx((streams as u32).wrapping_add(SPEECH_PLAY_MONITOR));
                    Callee {
                        addr: 0x002a_dca0,
                        f: ee::s08::BankMonitor_AddTimer,
                    }
                    .call(c, 0x002b_0710)?;
                }
                c.cycles += 2;
                c.g[V0][0] = c.g[S0][0];
                c.cycles += 1;
                frame.restore(c, S0, 0x160);
            } else {
                // Idle slot: the volume scale pointer, then start.
                c.cycles += 12;
                let system = speech_play_system(c);
                c.g[T0][0] = system;
                c.g[A2][0] = c.g[S1][0];
                let inst = r32(c, S2);
                c.g[A1][0] = Addr(inst).lw(c);
                let vt = Addr((system as u32).wrapping_add(SPEECH_PLAY_PLAYER_VTABLE)).lw(c);
                c.g[V1][0] = vt;
                c.g[A3][0] = Addr(inst.wrapping_add(0x8d0)).lw(c);
                let slot = crate::call::VSlot::read(c, vt, 0x18);
                c.g[V0][0] = slot.func;
                c.g[A0][0] = slot.this(system);
                call_ptr(c, slot.func as u32, 0x002b_073c)?;
                c.g[A2][0] = c.g[V0][0];
                c.g[V0][0] = speech_play_system(c);
                if c.g[A2][0] != 0 {
                    c.cycles += 3;
                    c.g[A1][0] = Addr(r32(c, S2).wrapping_add(SPEECH_PLAY_STREAM)).lw(c);
                    c.g[A0][0] = Addr(r32(c, V0)).lw(c);
                    Callee {
                        addr: 0x002a_b0d0,
                        f: ee::s08::StreamArray_SetVolumeScalePtr,
                    }
                    .call(c, 0x002b_0754)?;
                }
                c.cycles += 18;
                let system = speech_play_system(c);
                speech_play_start(c, system, None, 0x002b_0794)?;
                frame.restore(c, S0, 0x160);
            }
        }
        c.cycles += 7;
        frame.restore(c, S1, 0x150);
        frame.restore(c, S2, 0x140);
        frame.restore(c, S3, 0x130);
        frame.restore(c, S4, 0x120);
        frame.restore_ra(c, 0x110);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// 0x002ad5f0 BankMonitor_StopHandle

pub(crate) mod path_music {}

pub(crate) mod path_callee {}

pub(crate) mod path_ctl {}

// ---------------------------------------------------------------------------
// PATH_SelectMasterTrack (0x3d4b00)

// ---------------------------------------------------------------------------
// SpeechSystem_ApplyEventContext (0x2b1520)

// ---------------------------------------------------------------------------
// Speech_GetLanguageFromSuffix (0x2b03b8)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// BankMonitor_TimerSet (0x2ad888)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// SpeechSystem_StreamWaitCallback (0x2b1348)

// ---------------------------------------------------------------------------
// Sound.

// ---------------------------------------------------------------------------
// BankMonitor_TimerKill (0x2ad940)

// ---------------------------------------------------------------------------
// SpeechSystem_OnSpchEvent (0x2b0f48)

// ---------------------------------------------------------------------------
// SpeechSystem_IsInstanceReady (0x2b0e28)

// ---------------------------------------------------------------------------
// SpeechSystem_SpchEventCallback (0x2af8a8).

// ---------------------------------------------------------------------------
// SpeechSystem_ClearPrebufferCallback (0x2ab1a0) / SpeechSystem_ClearPrebuffer (0x2b1248)

// ---------------------------------------------------------------------------
// PATH_RemoveEvent (0x3d1ba8)

// Register-based memory helpers (base register + offset, as the compiled
// code addresses memory).
#[inline]
pub(crate) fn o760_ea(c: &Cpu, base: usize, off: u32) -> u32 {
    (c.g[base][0] as u32).wrapping_add(off)
}

#[inline]
pub(crate) fn o760_lw(c: &mut Cpu, base: usize, off: u32) -> u64 {
    let a = o760_ea(c, base, off);
    Addr(a).lw(c)
}

#[inline]
pub(crate) fn o760_lb(c: &mut Cpu, base: usize, off: u32) -> u64 {
    let a = o760_ea(c, base, off);
    Addr(a).lb(c)
}

/// `sw val, off(base)` with the value taken from a register.
#[inline]
pub(crate) fn o760_sw(c: &mut Cpu, base: usize, off: u32, val: usize) {
    let a = o760_ea(c, base, off);
    let v = c.g[val][0];
    Addr(a).sw(c, v);
}

/// `sw $zero, off(base)`.
#[inline]
pub(crate) fn o760_sw0(c: &mut Cpu, base: usize, off: u32) {
    let a = o760_ea(c, base, off);
    Addr(a).sw(c, 0);
}

#[inline]
pub(crate) fn o760_sb(c: &mut Cpu, base: usize, off: u32, val: usize) {
    let a = o760_ea(c, base, off);
    let v = c.g[val][0];
    Addr(a).sb(c, v);
}

#[inline]
pub(crate) fn o760_sb0(c: &mut Cpu, base: usize, off: u32) {
    let a = o760_ea(c, base, off);
    Addr(a).sb(c, 0);
}

/// `addu`: 32-bit sum of two registers, sign-extended.
#[inline]
pub(crate) fn o760_add(c: &Cpu, a: usize, b: usize) -> u64 {
    sx((c.g[a][0] as u32).wrapping_add(c.g[b][0] as u32))
}

/// `addiu`: register plus immediate (given as the wrapped 32-bit value).
#[inline]
pub(crate) fn o760_addi(c: &Cpu, a: usize, imm: u32) -> u64 {
    sx((c.g[a][0] as u32).wrapping_add(imm))
}

/// `sll`: shift left, sign-extended.
#[inline]
pub(crate) fn o760_shl(c: &Cpu, a: usize, n: u32) -> u64 {
    sx((c.g[a][0] as u32) << n)
}

/// `int SpeechInstance_LoadEvents(SpeechInstance* self, int mode, char* name, int tableFlags)`
/// (0x2afd40): registers the speech event table named `name` with the sound
/// system and the speech banks it refers to. The handle is kept at
/// `self+0x8d4 + 4*(mode==0) + 8*self->idx` (idx = `self+0xec`); the sub-name
/// list (`|`-separated, for `mode != 0`) and the bank entries are resolved
/// through the string and event-table callees, and each changed bank is
/// added with `SpeechInstance_AddBank`. Returns 1 on success, 0 when a
/// table could not be loaded.
pub fn speech_instance_load_events(c: &mut Cpu) {
    guest(c, |c| {
        'done: {
            'ok: {
                'no_handle: {
                    c.cycles += 35;
                    let frame = Frame::open(c, 0x170);
                    frame.save(c, 16, 0x160);
                    frame.save(c, 17, 0x150);
                    c.g[S0][0] = c.g[A1][0];
                    frame.save(c, 18, 0x140);
                    c.g[S1][0] = c.g[A2][0];
                    c.g[S2][0] = c.g[A0][0];
                    frame.save(c, 30, 0xe0);
                    frame.save(c, 19, 0x130);
                    c.g[A0][0] = c.g[S1][0];
                    frame.save(c, 20, 0x120);
                    c.g[FP][0] = c.g[A3][0];
                    frame.save(c, 21, 0x110);
                    c.g[A1][0] = 0;
                    frame.save(c, 22, 0x100);
                    c.g[S5][0] = 0x1;
                    frame.save(c, 23, 0xf0);
                    frame.save_ra(c, 0xd0);
                    c.g[S4][0] = o760_addi(c, S2, 0x8d4);
                    call_ptr(c, 0x003e_1908, 0x002a_fd90)?;
                    c.g[V1][0] = o760_lw(c, S2, 0xec);
                    c.g[A0][0] = 0;
                    if c.g[S0][0] == 0 {
                        c.g[A0][0] = c.g[S5][0];
                    }
                    c.g[S3][0] = o760_shl(c, A0, 2);
                    c.g[V1][0] = o760_shl(c, V1, 3);
                    c.g[V1][0] = o760_add(c, S3, V1);
                    c.g[V1][0] = o760_add(c, S4, V1);
                    o760_sw(c, V1, 0, V0);
                    c.g[V0][0] = o760_lw(c, S2, 0xec);
                    c.g[V0][0] = o760_shl(c, V0, 3);
                    c.g[V0][0] = o760_add(c, S3, V0);
                    c.g[V0][0] = o760_add(c, S4, V0);
                    c.g[V1][0] = o760_lw(c, V0, 0);
                    let missing = c.g[V1][0] == 0;
                    c.g[A1][0] = 0x480000;
                    if missing {
                        break 'no_handle;
                    }
                    'handled: {
                        'direct: {
                            c.cycles += 2;
                            let direct = c.g[S0][0] == 0;
                            o760_sb0(c, SP, 0);
                            if direct {
                                break 'direct;
                            }
                            // mode != 0: split the name at '|' and register the parts.
                            c.cycles += 13;
                            c.g[A1][0] = 0x480000;
                            c.g[A0][0] = c.g[S1][0];
                            c.g[A1][0] = o760_addi(c, A1, 0x32c0);
                            c.g[A2][0] = o760_addi(c, S2, 0x6c);
                            call_ptr(c, 0x0041_7828, 0x002a_fde8)?;
                            c.g[S5][0] = c.g[S1][0];
                            c.g[A0][0] = c.g[S1][0];
                            call_ptr(c, 0x0041_6810, 0x002a_fdf4)?;
                            c.g[A1][0] = c.g[V0][0];
                            c.g[S0][0] = 0;
                            c.g[S6][0] = o760_addi(c, S2, 0xcc);
                            c.g[S7][0] = o760_addi(c, S2, 0xd0);
                            'lp: loop {
                                'found: {
                                    c.cycles += 3;
                                    c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[A1][0] as i64)) as u64;
                                    let end = c.g[V0][0] == 0;
                                    c.g[V0][0] = o760_add(c, S1, S0);
                                    if end {
                                        break 'found;
                                    }
                                    c.cycles += 4;
                                    c.g[A0][0] = 0x7c;
                                    c.g[V1][0] = o760_lb(c, V0, 0);
                                    let other = c.g[V1][0] != c.g[A0][0];
                                    c.g[S0][0] = o760_addi(c, S0, 1);
                                    if other {
                                        if event_due(c) {
                                            deliver_event_here(c, 0x002a_fe08);
                                        }
                                        continue 'lp;
                                    }
                                    c.cycles += 7;
                                    c.g[A1][0] = c.g[S1][0];
                                    c.g[A0][0] = c.g[SP][0];
                                    c.g[A2][0] = c.g[S0][0];
                                    call_ptr(c, 0x0041_6ce0, 0x002a_fe34)?;
                                    c.g[S5][0] = o760_add(c, S1, S0);
                                    c.g[V0][0] = o760_add(c, SP, S0);
                                    o760_sb0(c, V0, 0);
                                }
                                'registered: {
                                    c.cycles += 21;
                                    c.g[V0][0] = o760_lw(c, S2, 0xec);
                                    c.g[A1][0] = c.g[S5][0];
                                    c.g[V0][0] = o760_shl(c, V0, 3);
                                    c.g[V0][0] = o760_add(c, S3, V0);
                                    c.g[V0][0] = o760_add(c, S4, V0);
                                    c.g[A0][0] = o760_lw(c, V0, 0);
                                    call_ptr(c, 0x003e_2df0, 0x002a_fe5c)?;
                                    c.g[V1][0] = o760_lw(c, S2, 0xec);
                                    c.g[V1][0] = o760_shl(c, V1, 3);
                                    c.g[V1][0] = o760_add(c, S6, V1);
                                    o760_sw(c, V1, 0, V0);
                                    c.g[V0][0] = o760_lw(c, S2, 0xec);
                                    c.g[V0][0] = o760_shl(c, V0, 3);
                                    c.g[V0][0] = o760_add(c, S7, V0);
                                    o760_sw0(c, V0, 0);
                                    c.g[V1][0] = o760_lw(c, S2, 0xec);
                                    c.g[V1][0] = o760_shl(c, V1, 3);
                                    c.g[V0][0] = o760_add(c, S6, V1);
                                    c.g[A0][0] = o760_lw(c, V0, 0);
                                    let ok = c.g[A0][0] != 0;
                                    c.g[V0][0] = o760_add(c, S3, V1);
                                    if ok {
                                        break 'registered;
                                    }
                                    // The table could not be registered: free the handle, fail.
                                    c.cycles += 10;
                                    c.g[V0][0] = o760_add(c, S4, V0);
                                    c.g[A0][0] = o760_lw(c, V0, 0);
                                    call_ptr(c, 0x0025_23a8, 0x002a_fea0)?;
                                    c.g[V1][0] = o760_lw(c, S2, 0xec);
                                    c.g[V0][0] = 0;
                                    c.g[V1][0] = o760_shl(c, V1, 3);
                                    c.g[V1][0] = o760_add(c, S3, V1);
                                    c.g[V1][0] = o760_add(c, S4, V1);
                                    o760_sw0(c, V1, 0);
                                    break 'done;
                                }
                                c.cycles += 4;
                                c.g[A1][0] = c.g[FP][0];
                                call_ptr(c, 0x003d_66c0, 0x002a_fec4)?;
                                c.g[V0][0] = o760_lw(c, S2, 0xec);
                                break 'handled;
                            }
                        }
                        // mode == 0: the name is the single string "|".
                        c.cycles += 4;
                        c.g[V0][0] = 0x7c;
                        o760_sb0(c, SP, 1);
                        o760_sb(c, SP, 0, V0);
                        c.g[V0][0] = o760_lw(c, S2, 0xec);
                    }
                    c.cycles += 9;
                    c.g[S0][0] = 0;
                    c.g[V0][0] = o760_shl(c, V0, 3);
                    c.g[V0][0] = o760_add(c, S3, V0);
                    c.g[V0][0] = o760_add(c, S4, V0);
                    c.g[A0][0] = o760_lw(c, V0, 0);
                    call_ptr(c, 0x003e_2ee0, 0x002a_fef4)?;
                    c.g[S6][0] = c.g[V0][0];
                    let none = (c.g[S6][0] as i64) <= 0;
                    c.g[S5][0] = c.g[S3][0];
                    if none {
                        break 'ok;
                    }
                    c.cycles += 4;
                    c.g[S1][0] = o760_addi(c, SP, 0x60);
                    c.g[S7][0] = o760_addi(c, S2, 0xcc);
                    c.g[FP][0] = 0x4a0000;
                    c.g[V0][0] = o760_lw(c, S2, 0xec);
                    loop {
                        'bank_done: {
                            c.cycles += 22;
                            c.g[A2][0] = c.g[S0][0];
                            c.g[A1][0] = 0;
                            c.g[A3][0] = o760_addi(c, SP, 0xc0);
                            c.g[V0][0] = o760_shl(c, V0, 3);
                            c.g[T0][0] = 0;
                            c.g[V0][0] = o760_add(c, S5, V0);
                            c.g[S3][0] = o760_addi(c, S0, 1);
                            c.g[V0][0] = o760_add(c, S4, V0);
                            c.g[A0][0] = o760_lw(c, V0, 0);
                            call_ptr(c, 0x003e_2768, 0x002a_ff38)?;
                            c.g[V1][0] = o760_lw(c, S2, 0xec);
                            c.g[A3][0] = c.g[V0][0];
                            c.g[A2][0] = o760_lw(c, SP, 0xc0);
                            c.g[V1][0] = o760_shl(c, V1, 3);
                            c.g[A0][0] = o760_add(c, S5, V1);
                            c.g[A0][0] = o760_add(c, S4, A0);
                            c.g[V1][0] = o760_add(c, S7, V1);
                            c.g[V0][0] = o760_lw(c, A0, 0);
                            c.g[A1][0] = o760_lw(c, V1, 0);
                            c.g[S0][0] = o760_add(c, V0, A2);
                            let unchanged = c.g[S0][0] == c.g[A1][0];
                            c.g[A1][0] = o760_addi(c, FP, 0x36e0);
                            if unchanged {
                                break 'bank_done;
                            }
                            // Rebuild the bank path (name up to the last '\\') and add it.
                            'path_end: {
                                'no_slash: {
                                    c.cycles += 11;
                                    c.g[A0][0] = c.g[S1][0];
                                    c.g[A2][0] = c.g[SP][0];
                                    call_ptr(c, 0x0041_7828, 0x002a_ff74)?;
                                    c.g[A0][0] = c.g[S1][0];
                                    call_ptr(c, 0x0041_6810, 0x002a_ff7c)?;
                                    c.g[V0][0] = o760_addi(c, V0, 0u32.wrapping_sub(4));
                                    c.g[A1][0] = c.g[S1][0];
                                    c.g[V1][0] = o760_add(c, S1, V0);
                                    c.g[A0][0] = c.g[V0][0];
                                    let neg = (c.g[A0][0] as i64) < 0;
                                    o760_sb0(c, V1, 0);
                                    if neg {
                                        break 'no_slash;
                                    }
                                    c.cycles += 3;
                                    c.g[A3][0] = c.g[A1][0];
                                    c.g[A2][0] = 0x5c;
                                    c.g[A0][0] = o760_addi(c, A0, 0u32.wrapping_sub(1));
                                    loop {
                                        c.cycles += 4;
                                        c.g[V0][0] = o760_add(c, A3, A0);
                                        c.g[V1][0] = o760_lb(c, V0, 0);
                                        if c.g[V1][0] == c.g[A2][0] {
                                            c.g[A2][0] = o760_add(c, A1, A0);
                                            break 'path_end;
                                        }
                                        c.cycles += 2;
                                        if (c.g[A0][0] as i64) >= 0 {
                                            c.g[A0][0] = o760_addi(c, A0, 0u32.wrapping_sub(1));
                                            if event_due(c) {
                                                deliver_event_here(c, 0x002a_ffa0);
                                            }
                                            continue;
                                        }
                                        break 'no_slash;
                                    }
                                }
                                c.cycles += 1;
                                c.g[A2][0] = o760_add(c, A1, A0);
                            }
                            c.cycles += 4;
                            c.g[A3][0] = c.g[S0][0];
                            c.g[A2][0] = o760_addi(c, A2, 1);
                            c.g[A0][0] = c.g[S2][0];
                            Callee {
                                addr: 0x002b_0348,
                                f: ee::s08::SpeechInstance_AddBank,
                            }
                            .call(c, 0x002a_ffcc)?;
                        }
                        c.cycles += 4;
                        c.g[S0][0] = c.g[S3][0];
                        c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[S6][0] as i64)) as u64;
                        if c.g[V0][0] != 0 {
                            c.g[V0][0] = o760_lw(c, S2, 0xec);
                            if event_due(c) {
                                deliver_event_here(c, 0x002a_ff10);
                            }
                            continue;
                        }
                        c.cycles += 2;
                        c.g[V0][0] = 0x1;
                        break 'done;
                    }
                }
                // No handle yet: register the default table and keep it.
                c.cycles += 18;
                c.g[A2][0] = o760_addi(c, S2, 0x6c);
                c.g[A0][0] = c.g[S1][0];
                c.g[A1][0] = o760_addi(c, A1, 0x32c0);
                call_ptr(c, 0x0041_7828, 0x002a_fff4)?;
                c.g[A0][0] = c.g[S1][0];
                c.g[A1][0] = 0;
                call_ptr(c, 0x003e_1908, 0x002b_0000)?;
                c.g[V1][0] = o760_lw(c, S2, 0xec);
                c.g[A2][0] = o760_addi(c, S2, 0xcc);
                c.g[V1][0] = o760_shl(c, V1, 3);
                c.g[V1][0] = o760_add(c, A2, V1);
                o760_sw(c, V1, 0, V0);
                c.g[V0][0] = o760_lw(c, S2, 0xec);
                c.g[A0][0] = o760_shl(c, V0, 3);
                c.g[V1][0] = o760_add(c, A2, A0);
                c.g[V0][0] = o760_lw(c, V1, 0);
                let loaded = c.g[V0][0] != 0;
                c.g[V1][0] = o760_add(c, S2, A0);
                if !loaded {
                    c.cycles += 2;
                    c.g[V0][0] = 0;
                    break 'done;
                }
                c.cycles += 7;
                c.g[A1][0] = c.g[FP][0];
                o760_sw(c, V1, 0xd0, S5);
                c.g[V0][0] = o760_lw(c, S2, 0xec);
                c.g[V0][0] = o760_shl(c, V0, 3);
                c.g[V0][0] = o760_add(c, A2, V0);
                c.g[A0][0] = o760_lw(c, V0, 0);
                call_ptr(c, 0x003d_66c0, 0x002b_0050)?;
            }
            c.cycles += 1;
            c.g[V0][0] = 0x1;
        }
        // Epilogue.
        let frame = Frame { size: 0x170 };
        c.cycles += 12;
        frame.restore(c, 16, 0x160);
        frame.restore(c, 17, 0x150);
        frame.restore(c, 18, 0x140);
        frame.restore(c, 19, 0x130);
        frame.restore(c, 20, 0x120);
        frame.restore(c, 21, 0x110);
        frame.restore(c, 22, 0x100);
        frame.restore(c, 23, 0xf0);
        frame.restore(c, 30, 0xe0);
        frame.restore_ra(c, 0xd0);
        frame.close(c);
        Ok(())
    })
}

/// `MusicPlayer_LoadSongData` (0x2b4a20).
pub(crate) const OC762_LOAD_SONG_DATA: Callee = Callee {
    addr: 0x002b_4a20,
    f: ee::s08::f_002b4a20,
};

/// `SongInstance_Update` (0x2b21e0).
pub(crate) const OC762_SONG_UPDATE: Callee = Callee {
    addr: 0x002b_21e0,
    f: ee::s08::f_002b21e0,
};

/// `SongInstance* SongInstance_ctor(SongInstance* self, name, ?, owner, track, ...)`
/// (0x2b1c50): fills the music song instance (fields `+0x1c..+0x5c`), allocates
/// its 0x37000-byte stream buffer and track memory, scales the track's volume
/// (`track.vol[idx] = clamp(vol[idx] * owner.gain * gp float, 0..127)`, then
/// stores it as a byte in the track table), builds the "audio/music.big" /
/// "audio/music2.big" path and the song file name, asks `MusicPlayer` to load
/// the song data and, when the caller's stack argument is set, runs
/// `SongInstance_Update(self, 1)`. Returns `self` in `v0`. Block structure
/// as in the generated body (the float clamp is a chain of branches).
pub fn song_instance_ctor(c: &mut Cpu) {
    guest(c, |c| {
        'b_2b1df8: {
            'b_2b1df4: {
                'b_2b1da4: {
                    c.cycles += 74;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x170));
                    c.g[V0][0] = 0xffffffffffffffff;
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x150));
                    c.g[V1][0] = 0x1;
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x140));
                    c.g[S1][0] = c.g[A0][0];
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x130));
                    c.g[S2][0] = c.g[T0][0];
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x120));
                    c.g[T0][0] = 0x18;
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x110));
                    c.g[S4][0] = c.g[A1][0];
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x160));
                    c.g[S3][0] = c.g[A3][0];
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x100), c.g[RA][0]);
                    c.g[A1][0] = 0x480000;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x34), c.g[T3][0]);
                    c.g[A0][0] = 0x30000;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x3c), c.g[T2][0]);
                    c.g[A2][0] = 0u64;
                    c.sb((c.g[S1][0] as u32).wrapping_add(0x40), c.g[T1][0]);
                    c.g[A3][0] = 0u64;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x54), c.g[V1][0]);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x33f0));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x58), c.g[V0][0]);
                    c.g[A0][0] = c.g[A0][0] | 0x7000;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x1c), c.g[V0][0]);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x24), 0u64);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x28), 0u64);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x2c), 0u64);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x30), c.g[V0][0]);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x38), 0u64);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x48), 0u64);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x4c), 0u64);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x50), 0u64);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x5c), 0u64);
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1c));
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x20));
                    c.mult(0, 2, 2, 8);
                    c.g[S5][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x170));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[T0][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x14));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x44), c.g[T0][0]);
                    call_ptr(c, 0x00317e30, 0x002b1d00)?;
                    c.g[A1][0] = 0u64;
                    c.g[A0][0] = 0x1;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x24), c.g[V0][0]);
                    call_ptr(c, 0x003d3058, 0x002b1d10)?;
                    c.g[A1][0] = 0x480000;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3408));
                    c.g[A2][0] = 0u64;
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00317e30, 0x002b1d28)?;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x28), c.g[V0][0]);
                    c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x4554));
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1c));
                    c.lwc1(0, (c.g[S3][0] as u32).wrapping_add(0x88));
                    c.cvt_s_w(0, 0);
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1c));
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x38));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.mul_s(2, 0, 1);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[AT][0] = 0x42fe0000;
                    c.mtc1(1, 3);
                    c.lwc1(0, c.g[V0][0] as u32);
                    c.cvt_s_w(0, 0);
                    c.mul_s(0, 0, 2);
                    c.c_lt_s(0, 3);
                    let t = !c.fcc();
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    if t {
                        break 'b_2b1da4;
                    } else {
                        c.cycles += 11;
                        c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1c));
                        c.mtc1(0, 1);
                        c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                        c.lwc1(0, c.g[V0][0] as u32);
                        c.cvt_s_w(0, 0);
                        c.mul_s(0, 0, 2);
                        c.c_le_s(1, 0);
                        let t = !c.fcc();
                        c.g[V0][0] = 0u64;
                        if t {
                            break 'b_2b1df4;
                        } else {
                            break 'b_2b1da4;
                        }
                    }
                }
                c.cycles += 10;
                c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1c));
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                c.lwc1(0, c.g[V0][0] as u32);
                c.cvt_s_w(0, 0);
                c.mul_s(0, 0, 2);
                c.c_lt_s(0, 3);
                let t = !c.fcc();
                c.g[V0][0] = 0x7f;
                if t {
                    break 'b_2b1df4;
                } else {
                    c.cycles += 10;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1c));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.lwc1(0, c.g[V0][0] as u32);
                    c.cvt_s_w(0, 0);
                    c.mul_s(0, 0, 2);
                    c.cvt_w_s(1, 0);
                    c.mfc1(2, 1);
                    let t = true;
                    c.sw(c.g[V1][0] as u32, c.g[V0][0]);
                    if t {
                        break 'b_2b1df8;
                    } else {
                        break 'b_2b1df4;
                    }
                }
            }
            c.cycles += 1;
            c.sw(c.g[V1][0] as u32, c.g[V0][0]);
            break 'b_2b1df8;
        }
        'b_2b1e6c: {
            'b_2b1e40: {
                c.cycles += 12;
                c.g[V0][0] = 0x18;
                c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1c));
                c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1c));
                c.g[A2][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x38));
                c.mult(0, 4, 4, 2);
                c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x20));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A2][0] as u32));
                c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                c.g[V0][0] = ((c.g[V0][0] as i64) < 127i64) as u64;
                let t = c.g[V0][0] == 0u64;
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[A1][0] as u32));
                if t {
                    break 'b_2b1e40;
                } else {
                    c.cycles += 6;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1c));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A2][0] as u32));
                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                    let t = (c.g[V1][0] as i64) < 0;
                    c.g[V0][0] = 0u64;
                    if t {
                        break 'b_2b1e6c;
                    } else {
                        break 'b_2b1e40;
                    }
                }
            }
            c.cycles += 7;
            c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1c));
            c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A2][0] as u32));
            c.g[V1][0] = c.lw(c.g[V0][0] as u32);
            c.g[V1][0] = ((c.g[V1][0] as i64) < 127i64) as u64;
            if c.g[V1][0] == 0u64 {
                c.g[V0][0] = 0x7f;
                break 'b_2b1e6c;
            } else {
                c.cycles += 4;
                c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1c));
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A2][0] as u32));
                c.g[V0][0] = c.lbu(c.g[V0][0] as u32);
                break 'b_2b1e6c;
            }
        }
        'b_2b1ec4: {
            'b_2b1ea4: {
                c.cycles += 5;
                c.sb(c.g[A0][0] as u32, c.g[V0][0]);
                c.g[V1][0] = 0x1;
                c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0xa4));
                let t = c.g[V0][0] != c.g[V1][0];
                c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x60));
                if t {
                    break 'b_2b1ea4;
                } else {
                    c.cycles += 9;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A2][0] = 0x4a0000;
                    c.g[A3][0] = 0x480000;
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x3590));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3588));
                    c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x3420));
                    c.g[T0][0] = c.g[S4][0];
                    let t = true;
                    c.g[A0][0] = c.g[S0][0];
                    if t {
                        break 'b_2b1ec4;
                    } else {
                        break 'b_2b1ea4;
                    }
                }
            }
            c.cycles += 8;
            c.g[A1][0] = 0x4a0000;
            c.g[A2][0] = 0x4a0000;
            c.g[A3][0] = 0x480000;
            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x3590));
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3588));
            c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x3430));
            c.g[T0][0] = c.g[S4][0];
            c.g[A0][0] = c.g[S0][0];
            break 'b_2b1ec4;
        }
        'b_2b1f4c: {
            c.cycles += 32;
            call_ptr(c, 0x00417828, 0x002b1ecc)?;
            c.g[A2][0] = c.g[S0][0];
            c.sw(c.g[S1][0] as u32, c.g[S3][0]);
            c.g[A0][0] = 0x18;
            c.g[A1][0] = 0x4a0000;
            c.g[A3][0] = c.g[S3][0];
            c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1c));
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x36e0));
            c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x20));
            c.mult(0, 3, 3, 4);
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
            c.ldl(3, (c.g[V0][0] as u32).wrapping_add(0x7));
            c.ldr(3, c.g[V0][0] as u32);
            c.ldl(8, (c.g[V0][0] as u32).wrapping_add(0xf));
            c.ldr(8, (c.g[V0][0] as u32).wrapping_add(0x8));
            c.ldl(9, (c.g[V0][0] as u32).wrapping_add(0x17));
            c.ldr(9, (c.g[V0][0] as u32).wrapping_add(0x10));
            c.sdl(3, (c.g[S1][0] as u32).wrapping_add(0xb));
            c.sdr(3, (c.g[S1][0] as u32).wrapping_add(0x4));
            c.sdl(8, (c.g[S1][0] as u32).wrapping_add(0x13));
            c.sdr(8, (c.g[S1][0] as u32).wrapping_add(0xc));
            c.sdl(9, (c.g[S1][0] as u32).wrapping_add(0x1b));
            c.sdr(9, (c.g[S1][0] as u32).wrapping_add(0x14));
            c.g[A0][0] = c.g[SP][0];
            call_ptr(c, 0x00417828, 0x002b1f2c)?;
            c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x6fc));
            c.g[A1][0] = c.g[SP][0];
            c.g[A2][0] = c.g[S5][0];
            OC762_LOAD_SONG_DATA.call(c, 0x002b1f3c)?;
            let t = c.g[S5][0] == 0u64;
            c.g[A0][0] = c.g[S1][0];
            if t {
                break 'b_2b1f4c;
            } else {
                c.cycles += 2;
                c.g[A1][0] = 0x1;
                OC762_SONG_UPDATE.call(c, 0x002b1f4c)?;
                break 'b_2b1f4c;
            }
        }
        c.cycles += 10;
        c.g[V0][0] = c.g[S1][0];
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x160));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x150));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x140));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x130));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x120));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x110));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x100));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x170));
        c.pc = t;
        return Ok(());
    });
}

/// `void SpeechInstance_LoadSpeechInf(SpeechInstance* self, int instance,
/// const char* section, int loadLangHead)` (0x2b0088, frame 0xae0): opens the
/// speech ini (`IniParser_ctor`), finds the section prefix and walks its keys:
/// `BIGFILE` sets the stream file of the stream system, `BASEPATH` stores the
/// base path (+0x6c), formats `%sheaders.big` and loads the events
/// (`SpeechInstance_LoadEvents`, stopping at the first failure), the
/// language head (`%slanghead.big`) when requested, and counts the event file
/// (+0xec), `BANK` formats `%s%s.bnk` and calls `SpeechInstance_AddBank`.
/// The key loop is a native loop with the event check at the back edge; a
/// resume at a block head (`c.pc != entry`) falls back to the generated
/// dispatcher.
pub fn speech_instance_load_speech_inf(c: &mut Cpu) {
    if c.pc != 0x002b_0088 {
        return speech_instance_load_speech_inf_resume(c);
    }
    guest(c, |c| {
        'b_2b0258: {
            c.cycles += 24;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xae0));
            c.sq(30, (c.g[SP][0] as u32).wrapping_add(0xa50));
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0xab0));
            c.g[FP][0] = c.g[A1][0];
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0xa80));
            c.g[S2][0] = c.g[A0][0];
            c.g[S5][0] = c.g[A2][0];
            c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x6c0));
            c.g[A0][0] = c.g[SP][0];
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xad0));
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xac0));
            c.g[A2][0] = 0x100;
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0xaa0));
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0xa90));
            c.sq(22, (c.g[SP][0] as u32).wrapping_add(0xa70));
            c.sq(23, (c.g[SP][0] as u32).wrapping_add(0xa60));
            c.sd((c.g[SP][0] as u32).wrapping_add(0xa40), c.g[RA][0]);
            c.g[RA][0] = sx(0x002b00d4);
            c.sw((c.g[SP][0] as u32).wrapping_add(0xa30), c.g[A3][0]);
            call_ptr(c, 0x002a77f8, 0x002b00d4)?;
            c.g[A0][0] = c.g[SP][0];
            c.g[RA][0] = sx(0x002b00e0);
            c.g[A1][0] = c.g[S5][0];
            call_ptr(c, 0x002a7c68, 0x002b00e0)?;
            let t = c.g[V0][0] == 0u64;
            c.g[A0][0] = c.g[SP][0];
            if t {
                break 'b_2b0258;
            }
            c.cycles += 6;
            c.g[RA][0] = sx(0x002b00f0);
            c.g[A0][0] = c.g[SP][0];
            call_ptr(c, 0x002a7a20, 0x002b00f0)?;
            c.g[S7][0] = sx((c.g[SP][0] as u32).wrapping_add(0x910));
            c.g[S6][0] = sx((c.g[SP][0] as u32).wrapping_add(0x950));
            c.g[S4][0] = sx((c.g[SP][0] as u32).wrapping_add(0x9d0));
            'l_2b0244: loop {
                c.cycles += 4;
                c.g[RA][0] = sx(0x002b024c);
                c.g[A0][0] = c.g[SP][0];
                call_ptr(c, 0x002a7f90, 0x002b024c)?;
                let t = c.g[V0][0] == 0u64;
                if !t {
                    break 'l_2b0244;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x002b0100);
                }
                c.cycles += 10;
                c.g[RA][0] = sx(0x002b0108);
                c.g[A0][0] = c.g[SP][0];
                call_ptr(c, 0x002a7da0, 0x002b0108)?;
                c.g[S3][0] = c.g[V0][0];
                c.g[V0][0] = 0x4a0000;
                c.g[A1][0] = c.g[S3][0];
                c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x37c8));
                c.g[RA][0] = sx(0x002b0120);
                c.g[A0][0] = c.g[S0][0];
                call_ptr(c, 0x0041aa88, 0x002b0120)?;
                let t = c.g[V0][0] != 0u64;
                c.g[V0][0] = 0x480000;
                if !t {
                    c.cycles += 10;
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x002b0138);
                    c.g[A2][0] = c.g[S7][0];
                    call_ptr(c, 0x002a7ff8, 0x002b0138)?;
                    c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x6c4));
                    c.g[A2][0] = c.g[S7][0];
                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4));
                    c.g[RA][0] = sx(0x002b014c);
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    call_ptr(c, 0x002aab98, 0x002b014c)?;
                    c.g[V0][0] = 0x480000;
                }
                c.cycles += 6;
                c.g[A1][0] = c.g[S3][0];
                c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x28c0));
                c.g[RA][0] = sx(0x002b0160);
                c.g[A0][0] = c.g[S0][0];
                call_ptr(c, 0x0041aa88, 0x002b0160)?;
                let t = c.g[V0][0] != 0u64;
                c.g[V0][0] = 0x4a0000;
                'b_2b01f4: {
                    if t {
                        break 'b_2b01f4;
                    }
                    c.cycles += 19;
                    c.g[S1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x6c));
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x002b017c);
                    c.g[A2][0] = c.g[S1][0];
                    call_ptr(c, 0x002a7ff8, 0x002b017c)?;
                    c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x810));
                    c.g[V0][0] = 0x480000;
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x32d8));
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x002b0194);
                    c.g[A2][0] = c.g[S1][0];
                    call_ptr(c, 0x00417828, 0x002b0194)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = 0x1;
                    c.g[A2][0] = c.g[S0][0];
                    c.g[A3][0] = c.g[FP][0];
                    c.g[RA][0] = sx(0x002b01ac);
                    c.g[T0][0] = c.g[S5][0];
                    call_ptr(c, 0x002afd40, 0x002b01ac)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xa30));
                    if t {
                        break 'l_2b0244;
                    }
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x480000;
                    if !t {
                        c.cycles += 10;
                        c.g[A2][0] = c.g[S1][0];
                        c.g[A0][0] = c.g[S0][0];
                        c.g[RA][0] = sx(0x002b01cc);
                        c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x32e8));
                        call_ptr(c, 0x00417828, 0x002b01cc)?;
                        c.g[A2][0] = c.g[S0][0];
                        c.g[A0][0] = c.g[S2][0];
                        c.g[A1][0] = 0u64;
                        c.g[A3][0] = c.g[FP][0];
                        c.g[RA][0] = sx(0x002b01e4);
                        c.g[T0][0] = c.g[S5][0];
                        call_ptr(c, 0x002afd40, 0x002b01e4)?;
                    }
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0xec));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.sw((c.g[S2][0] as u32).wrapping_add(0xec), c.g[V0][0]);
                    c.g[V0][0] = 0x4a0000;
                }
                c.cycles += 6;
                c.g[A1][0] = c.g[S3][0];
                c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x37d0));
                c.g[RA][0] = sx(0x002b0204);
                c.g[A0][0] = c.g[S0][0];
                call_ptr(c, 0x0041aa88, 0x002b0204)?;
                let t = c.g[V0][0] != 0u64;
                c.g[A0][0] = c.g[SP][0];
                if !t {
                    c.cycles += 14;
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x810));
                    c.g[RA][0] = sx(0x002b0218);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x002a7ff8, 0x002b0218)?;
                    c.g[V0][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S6][0];
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x36e0));
                    c.g[A2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x6c));
                    c.g[RA][0] = sx(0x002b0230);
                    c.g[A3][0] = c.g[S4][0];
                    call_ptr(c, 0x00417828, 0x002b0230)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = c.g[S6][0];
                    c.g[A2][0] = c.g[S4][0];
                    c.g[RA][0] = sx(0x002b0244);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x002b0348, 0x002b0244)?;
                }
            }
            c.cycles += 1;
            c.g[A0][0] = c.g[SP][0];
        }
        c.cycles += 14;
        c.g[RA][0] = sx(0x002b0260);
        c.g[A1][0] = 0x2;
        call_ptr(c, 0x002a7890, 0x002b0260)?;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xad0));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xac0));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0xab0));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0xaa0));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0xa90));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0xa80));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0xa70));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0xa60));
        c.lq(30, (c.g[SP][0] as u32).wrapping_add(0xa50));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0xa40));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xae0));
        c.pc = t;
        return Ok(());
    });
}

/// Native resume of `speech_instance_load_speech_inf` (converted from the `generated` body): any entry
/// other than 0x002b0088, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn speech_instance_load_speech_inf_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x002b0088 => {
                    c.cycles += 24;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xae0));
                    c.sq(30, (c.g[SP][0] as u32).wrapping_add(0xa50));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0xab0));
                    c.g[FP][0] = c.g[A1][0];
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0xa80));
                    c.g[S2][0] = c.g[A0][0];
                    c.g[S5][0] = c.g[A2][0];
                    c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x6c0));
                    c.g[A0][0] = c.g[SP][0];
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xad0));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xac0));
                    c.g[A2][0] = 0x100;
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0xaa0));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0xa90));
                    c.sq(22, (c.g[SP][0] as u32).wrapping_add(0xa70));
                    c.sq(23, (c.g[SP][0] as u32).wrapping_add(0xa60));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0xa40), c.g[RA][0]);
                    c.g[RA][0] = sx(0x002b00d4);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0xa30), c.g[A3][0]);
                    Callee {
                        addr: 0x002a77f8,
                        f: ee::s08::IniParser_ctor,
                    }
                    .call(c, 0x002b00d4)?;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x002b00e0);
                    c.g[A1][0] = c.g[S5][0];
                    Callee {
                        addr: 0x002a7c68,
                        f: ee::s08::IniParser_FindSectionPrefix,
                    }
                    .call(c, 0x002b00e0)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = c.g[SP][0];
                    if t {
                        pc = 0x002b0258;
                        continue;
                    }
                    pc = 0x002b00e8;
                    continue;
                }
                0x002b00e8 => {
                    c.cycles += 6;
                    c.g[RA][0] = sx(0x002b00f0);
                    c.g[A0][0] = c.g[SP][0];
                    Callee {
                        addr: 0x002a7a20,
                        f: ee::s08::IniParser_SkipSectionHeaders,
                    }
                    .call(c, 0x002b00f0)?;
                    c.g[S7][0] = sx((c.g[SP][0] as u32).wrapping_add(0x910));
                    c.g[S6][0] = sx((c.g[SP][0] as u32).wrapping_add(0x950));
                    let t = true;
                    c.g[S4][0] = sx((c.g[SP][0] as u32).wrapping_add(0x9d0));
                    if t {
                        pc = 0x002b0244;
                        continue;
                    }
                    pc = 0x002b0100;
                    continue;
                }
                0x002b0100 => {
                    c.cycles += 10;
                    c.g[RA][0] = sx(0x002b0108);
                    c.g[A0][0] = c.g[SP][0];
                    Callee {
                        addr: 0x002a7da0,
                        f: ee::s08::IniParser_ReadToken,
                    }
                    .call(c, 0x002b0108)?;
                    c.g[S3][0] = c.g[V0][0];
                    c.g[V0][0] = 0x4a0000;
                    c.g[A1][0] = c.g[S3][0];
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x37c8));
                    c.g[RA][0] = sx(0x002b0120);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x002b0120)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002b0150;
                        continue;
                    }
                    pc = 0x002b0128;
                    continue;
                }
                0x002b0128 => {
                    c.cycles += 10;
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x002b0138);
                    c.g[A2][0] = c.g[S7][0];
                    Callee {
                        addr: 0x002a7ff8,
                        f: ee::s08::IniParser_GetString,
                    }
                    .call(c, 0x002b0138)?;
                    c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x6c4));
                    c.g[A2][0] = c.g[S7][0];
                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4));
                    c.g[RA][0] = sx(0x002b014c);
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    Callee {
                        addr: 0x002aab98,
                        f: ee::s08::StreamArray_SetStreamFile,
                    }
                    .call(c, 0x002b014c)?;
                    c.g[V0][0] = 0x480000;
                    pc = 0x002b0150;
                    continue;
                }
                0x002b0150 => {
                    c.cycles += 6;
                    c.g[A1][0] = c.g[S3][0];
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x28c0));
                    c.g[RA][0] = sx(0x002b0160);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x002b0160)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x002b01f4;
                        continue;
                    }
                    pc = 0x002b0168;
                    continue;
                }
                0x002b0168 => {
                    c.cycles += 19;
                    c.g[S1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x6c));
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x002b017c);
                    c.g[A2][0] = c.g[S1][0];
                    Callee {
                        addr: 0x002a7ff8,
                        f: ee::s08::IniParser_GetString,
                    }
                    .call(c, 0x002b017c)?;
                    c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x810));
                    c.g[V0][0] = 0x480000;
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x32d8));
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x002b0194);
                    c.g[A2][0] = c.g[S1][0];
                    call_ptr(c, 0x00417828, 0x002b0194)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = 0x1;
                    c.g[A2][0] = c.g[S0][0];
                    c.g[A3][0] = c.g[FP][0];
                    c.g[RA][0] = sx(0x002b01ac);
                    c.g[T0][0] = c.g[S5][0];
                    Callee {
                        addr: 0x002afd40,
                        f: ee::s08::SpeechInstance_LoadEvents,
                    }
                    .call(c, 0x002b01ac)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xa30));
                    if t {
                        pc = 0x002b0254;
                        continue;
                    }
                    pc = 0x002b01b4;
                    continue;
                }
                0x002b01b4 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002b01e4;
                        continue;
                    }
                    pc = 0x002b01bc;
                    continue;
                }
                0x002b01bc => {
                    c.cycles += 10;
                    c.g[A2][0] = c.g[S1][0];
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x002b01cc);
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x32e8));
                    call_ptr(c, 0x00417828, 0x002b01cc)?;
                    c.g[A2][0] = c.g[S0][0];
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = 0u64;
                    c.g[A3][0] = c.g[FP][0];
                    c.g[RA][0] = sx(0x002b01e4);
                    c.g[T0][0] = c.g[S5][0];
                    Callee {
                        addr: 0x002afd40,
                        f: ee::s08::SpeechInstance_LoadEvents,
                    }
                    .call(c, 0x002b01e4)?;
                    pc = 0x002b01e4;
                    continue;
                }
                0x002b01e4 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0xec));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.sw((c.g[S2][0] as u32).wrapping_add(0xec), c.g[V0][0]);
                    c.g[V0][0] = 0x4a0000;
                    pc = 0x002b01f4;
                    continue;
                }
                0x002b01f4 => {
                    c.cycles += 6;
                    c.g[A1][0] = c.g[S3][0];
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x37d0));
                    c.g[RA][0] = sx(0x002b0204);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x002b0204)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A0][0] = c.g[SP][0];
                    if t {
                        pc = 0x002b0244;
                        continue;
                    }
                    pc = 0x002b020c;
                    continue;
                }
                0x002b020c => {
                    c.cycles += 14;
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x810));
                    c.g[RA][0] = sx(0x002b0218);
                    c.g[A1][0] = c.g[S0][0];
                    Callee {
                        addr: 0x002a7ff8,
                        f: ee::s08::IniParser_GetString,
                    }
                    .call(c, 0x002b0218)?;
                    c.g[V0][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S6][0];
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x36e0));
                    c.g[A2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x6c));
                    c.g[RA][0] = sx(0x002b0230);
                    c.g[A3][0] = c.g[S4][0];
                    call_ptr(c, 0x00417828, 0x002b0230)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = c.g[S6][0];
                    c.g[A2][0] = c.g[S4][0];
                    c.g[RA][0] = sx(0x002b0244);
                    c.g[A3][0] = 0u64;
                    Callee {
                        addr: 0x002b0348,
                        f: ee::s08::SpeechInstance_AddBank,
                    }
                    .call(c, 0x002b0244)?;
                    pc = 0x002b0244;
                    continue;
                }
                0x002b0244 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002b024c);
                    c.g[A0][0] = c.g[SP][0];
                    Callee {
                        addr: 0x002a7f90,
                        f: ee::s08::IniParser_AtSectionEnd,
                    }
                    .call(c, 0x002b024c)?;
                    let t = c.g[V0][0] == 0u64;

                    if t {
                        if back_edge_unwinds(c, 0x002b0100) {
                            return Ok(());
                        }
                        pc = 0x002b0100;
                        continue;
                    }
                    pc = 0x002b0254;
                    continue;
                }
                0x002b0254 => {
                    c.cycles += 1;
                    c.g[A0][0] = c.g[SP][0];
                    pc = 0x002b0258;
                    continue;
                }
                0x002b0258 => {
                    c.cycles += 14;
                    c.g[RA][0] = sx(0x002b0260);
                    c.g[A1][0] = 0x2;
                    Callee {
                        addr: 0x002a7890,
                        f: ee::s08::IniParser_dtor,
                    }
                    .call(c, 0x002b0260)?;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xad0));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xac0));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0xab0));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0xaa0));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0xa90));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0xa80));
                    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0xa70));
                    c.lq(23, (c.g[SP][0] as u32).wrapping_add(0xa60));
                    c.lq(30, (c.g[SP][0] as u32).wrapping_add(0xa50));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0xa40));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xae0));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x002b0088, 0x002b0290);
                    return Ok(());
                }
            }
        }
    });
}

/// `MusicPlayer* MusicPlayer_ctor(this, inchrg, heap, count, heap2)` (0x002b28c0, frame 0x940): builds the sound-manager reference, bank manager and stream array when not in charge, clears the song tables, then parses the music INI sections (song name, path, stream/bank settings) into up to 64 `cSongConfiguration`s. Returns `this`.
///
/// The normal entry, converted from the generated body
/// (a `match pc` / labelled-block body: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn music_player_ctor(c: &mut Cpu) {
    if c.pc != 0x002b28c0 {
        return music_player_ctor_resume(c);
    }
    guest(c, |c| {
        let mut pc: u32 = 0x002b28c0;
        loop {
            match pc {
                0x002b28c0 => {
                    c.cycles += 17;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x940));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x930));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x920));
                    c.g[S0][0] = c.g[T0][0];
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x910));
                    c.g[S1][0] = c.g[A2][0];
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x900));
                    c.g[S2][0] = c.g[A0][0];
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x8f0));
                    c.g[S3][0] = c.g[A3][0];
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x8e0));
                    c.g[S4][0] = c.g[A1][0];
                    c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x8d0));
                    c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x8c0));
                    c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x8b0));
                    let t = c.g[S4][0] == 0u64;
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x8a0), c.g[RA][0]);
                    if t {
                        pc = 0x002b2954;
                        continue;
                    }
                    pc = 0x002b2904;
                    continue;
                }
                0x002b2904 => {
                    c.cycles += 20;
                    c.g[V0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x5448));
                    c.g[A2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x5f20));
                    c.g[V1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x5450));
                    c.g[A0][0] = c.g[V0][0];
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x5f20), c.g[V1][0]);
                    c.g[A1][0] = c.g[S0][0];
                    c.sw(c.g[S2][0] as u32, c.g[A2][0]);
                    c.g[RA][0] = sx(0x002b2928);
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x5628), c.g[V0][0]);
                    Callee {
                        addr: 0x002ade88,
                        f: ee::s08::SoundManagerRef_ctor,
                    }
                    .call(c, 0x002b2928)?;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x5f20));
                    c.g[A1][0] = 0u64;
                    c.g[A2][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002b293c);
                    c.g[A3][0] = c.g[S0][0];
                    call_ptr(c, 0x0028b9b8, 0x002b293c)?;
                    c.g[A0][0] = c.lw(c.g[S2][0] as u32);
                    c.g[A2][0] = c.g[S1][0];
                    c.g[A3][0] = c.g[S3][0];
                    c.g[T0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x002b2954);
                    c.g[A1][0] = 0u64;
                    Callee {
                        addr: 0x002aa490,
                        f: ee::s08::StreamArray_ctor,
                    }
                    .call(c, 0x002b2954)?;
                    pc = 0x002b2954;
                    continue;
                }
                0x002b2954 => {
                    c.cycles += 17;
                    c.g[V1][0] = c.lw(c.g[S2][0] as u32);
                    c.g[A1][0] = 0x480000;
                    c.g[A2][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3928));
                    c.g[A0][0] = 0x480000;
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x3b48));
                    c.g[A3][0] = 0x480000;
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x1d8));
                    c.g[T5][0] = sx((c.g[A3][0] as u32).wrapping_add(0x3948));
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x4), c.g[A2][0]);
                    c.g[V0][0] = c.lw(c.g[S2][0] as u32);
                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                    c.sw((c.g[V1][0] as u32).wrapping_add(0xab0), c.g[A0][0]);
                    c.g[V0][0] = c.lw(c.g[S2][0] as u32);
                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                    let t = c.g[S4][0] != 0u64;
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x1d4), c.g[T5][0]);
                    if t {
                        pc = 0x002b2a48;
                        continue;
                    }
                    pc = 0x002b2998;
                    continue;
                }
                0x002b2998 => {
                    c.cycles += 44;
                    c.g[V1][0] = c.ld((c.g[A2][0] as u32).wrapping_add(0x10));
                    c.g[T4][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[A0][0] = c.ld((c.g[A2][0] as u32).wrapping_add(0x18));
                    c.g[A1][0] = c.ld((c.g[A1][0] as u32).wrapping_add(0x3928));
                    c.g[V0][0] = c.ld((c.g[A2][0] as u32).wrapping_add(0x8));
                    c.sd(c.g[SP][0] as u32, c.g[A1][0]);
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x18), c.g[A0][0]);
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[V1][0]);
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    c.g[V0][0] = c.lw(c.g[S2][0] as u32);
                    c.g[T1][0] = c.ld((c.g[A3][0] as u32).wrapping_add(0x3948));
                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                    c.g[A0][0] = c.lhu((c.g[A2][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1d8));
                    c.g[T2][0] = c.ld((c.g[T5][0] as u32).wrapping_add(0x8));
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x4), c.g[SP][0]);
                    c.g[T3][0] = c.ld((c.g[T5][0] as u32).wrapping_add(0x10));
                    c.g[A3][0] = c.lw(c.g[S2][0] as u32);
                    c.g[T0][0] = c.ld((c.g[T5][0] as u32).wrapping_add(0x18));
                    c.g[V1][0] = c.lw(c.g[A3][0] as u32);
                    c.g[A2][0] = c.ld((c.g[T5][0] as u32).wrapping_add(0x20));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1d8));
                    c.g[V1][0] = c.ld((c.g[T5][0] as u32).wrapping_add(0x30));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x5448));
                    c.g[A1][0] = c.ld((c.g[T5][0] as u32).wrapping_add(0x28));
                    c.g[V0][0] = sx((c.g[S2][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x50), c.g[V1][0]);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[T1][0]);
                    c.sh((c.g[SP][0] as u32).wrapping_add(0x8), c.g[A0][0]);
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x28), c.g[T2][0]);
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[T3][0]);
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x38), c.g[T0][0]);
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x40), c.g[A2][0]);
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x48), c.g[A1][0]);
                    c.g[A0][0] = c.lhu((c.g[T5][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.lw(c.g[A3][0] as u32);
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x1d4), c.g[T4][0]);
                    c.g[V1][0] = c.lw(c.g[S2][0] as u32);
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x5450));
                    c.g[V0][0] = sx((c.g[S2][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.sh((c.g[SP][0] as u32).wrapping_add(0x28), c.g[A0][0]);
                    pc = 0x002b2a48;
                    continue;
                }
                0x002b2a48 => {
                    c.cycles += 28;
                    c.g[V0][0] = 0x480000;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x3e4), 0u64);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x38f8));
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x3e8), 0u64);
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x5440), c.g[V0][0]);
                    c.g[A1][0] = 0x480000;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x3ec), 0u64);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3448));
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x3f0), 0u64);
                    c.g[A2][0] = 0u64;
                    c.sd((c.g[S2][0] as u32).wrapping_add(0x3f8), 0u64);
                    c.g[A3][0] = 0u64;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x408), 0u64);
                    c.g[A0][0] = 0x6400;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x418), 0u64);
                    c.g[S7][0] = sx((c.g[S2][0] as u32).wrapping_add(0x420));
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x5438), 0u64);
                    c.g[FP][0] = 0x4a0000;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x543c), 0u64);
                    c.g[RA][0] = sx(0x002b2a9c);
                    c.sw((c.g[GP][0] as u32).wrapping_add(0x6fc), c.g[S2][0]);
                    call_ptr(c, 0x00317e30, 0x002b2a9c)?;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x5434), c.g[V0][0]);
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x920));
                    c.g[S3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
                    c.g[A3][0] = c.g[S7][0];
                    c.g[A2][0] = 0x14;
                    c.g[V1][0] = 0u64;
                    c.mult(0, 4, 3, 6);
                    pc = 0x002b2ab8;
                    continue;
                }
                0x002b2ab8 => {
                    c.cycles += 4;
                    c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[A3][0] as u32));
                    c.g[A0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x10));
                    c.g[V1][0] = 0x4;
                    pc = 0x002b2ac8;
                    continue;
                }
                0x002b2ac8 => {
                    c.cycles += 7;
                    c.sw(c.g[V0][0] as u32, 0u64);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x1));
                    let t = (c.g[V1][0] as i64) >= 0;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x4));
                    if t {
                        if back_edge_unwinds(c, 0x002b2ac8) {
                            return Ok(());
                        }
                        pc = 0x002b2ac8;
                        continue;
                    }
                    pc = 0x002b2ae4;
                    continue;
                }
                0x002b2ae4 => {
                    c.cycles += 4;
                    c.g[V1][0] = c.g[A0][0];
                    c.g[V0][0] = ((c.g[V1][0] as i64) < 64i64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.mult(0, 4, 3, 6);
                    if t {
                        if back_edge_unwinds(c, 0x002b2ab8) {
                            return Ok(());
                        }
                        pc = 0x002b2ab8;
                        continue;
                    }
                    pc = 0x002b2af4;
                    continue;
                }
                0x002b2af4 => {
                    c.cycles += 3;
                    c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x10));
                    c.g[V1][0] = 0x4;
                    pc = 0x002b2b00;
                    continue;
                }
                0x002b2b00 => {
                    c.cycles += 7;
                    c.sw(c.g[V0][0] as u32, 0u64);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x1));
                    let t = (c.g[V1][0] as i64) >= 0;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x4));
                    if t {
                        if back_edge_unwinds(c, 0x002b2b00) {
                            return Ok(());
                        }
                        pc = 0x002b2b00;
                        continue;
                    }
                    pc = 0x002b2b1c;
                    continue;
                }
                0x002b2b1c => {
                    c.cycles += 5;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1900));
                    c.g[V0][0] = c.lbu((c.g[A1][0] as u32).wrapping_add(0x35a8));
                    pc = 0x002b2b30;
                    continue;
                }
                0x002b2b30 => {
                    c.cycles += 9;
                    c.sb((c.g[A0][0] as u32).wrapping_add(0x934), c.g[V0][0]);
                    c.g[V1][0] = c.lbu((c.g[A1][0] as u32).wrapping_add(0x35a8));
                    c.sb((c.g[A0][0] as u32).wrapping_add(0x2234), c.g[V1][0]);
                    c.g[V0][0] = c.lbu((c.g[A1][0] as u32).wrapping_add(0x35a8));
                    c.sb((c.g[A0][0] as u32).wrapping_add(0x3b34), c.g[V0][0]);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x64));
                    c.g[V0][0] = ((c.g[A0][0] as i64) < (c.g[A2][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = c.lbu((c.g[A1][0] as u32).wrapping_add(0x35a8));
                    if t {
                        if back_edge_unwinds(c, 0x002b2b30) {
                            return Ok(());
                        }
                        pc = 0x002b2b30;
                        continue;
                    }
                    pc = 0x002b2b54;
                    continue;
                }
                0x002b2b54 => {
                    c.cycles += 11;
                    c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x6f8));
                    c.g[A0][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x002b2b64);
                    c.g[A2][0] = 0x100;
                    Callee {
                        addr: 0x002a77f8,
                        f: ee::s08::IniParser_ctor,
                    }
                    .call(c, 0x002b2b64)?;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x64));
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = sx((c.g[FP][0] as u32).wrapping_add(0x3570));
                    c.g[RA][0] = sx(0x002b2b78);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x68), c.g[V1][0]);
                    Callee {
                        addr: 0x002a7bf8,
                        f: ee::s08::IniParser_FindSection,
                    }
                    .call(c, 0x002b2b78)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[S0][0] = 0x480000;
                    if t {
                        pc = 0x002b2bb0;
                        continue;
                    }
                    pc = 0x002b2b80;
                    continue;
                }
                0x002b2b80 => {
                    c.cycles += 2;
                    let t = true;

                    if t {
                        pc = 0x002b2ba0;
                        continue;
                    }
                    pc = 0x002b2b88;
                    continue;
                }
                0x002b2b88 => {
                    c.cycles += 6;
                    c.g[RA][0] = sx(0x002b2b90);
                    c.g[A0][0] = c.g[S3][0];
                    Callee {
                        addr: 0x002a7da0,
                        f: ee::s08::IniParser_ReadToken,
                    }
                    .call(c, 0x002b2b90)?;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x28c0));
                    c.g[RA][0] = sx(0x002b2ba0);
                    c.g[A2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x104));
                    Callee {
                        addr: 0x002a7ff8,
                        f: ee::s08::IniParser_GetString,
                    }
                    .call(c, 0x002b2ba0)?;
                    pc = 0x002b2ba0;
                    continue;
                }
                0x002b2ba0 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002b2ba8);
                    c.g[A0][0] = c.g[S3][0];
                    Callee {
                        addr: 0x002a7f90,
                        f: ee::s08::IniParser_AtSectionEnd,
                    }
                    .call(c, 0x002b2ba8)?;
                    let t = c.g[V0][0] == 0u64;

                    if t {
                        if back_edge_unwinds(c, 0x002b2b88) {
                            return Ok(());
                        }
                        pc = 0x002b2b88;
                        continue;
                    }
                    pc = 0x002b2bb0;
                    continue;
                }
                0x002b2bb0 => {
                    c.cycles += 7;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x64));
                    c.g[S5][0] = sx((c.g[SP][0] as u32).wrapping_add(0x870));
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x3e4), 0u64);
                    c.g[S6][0] = 0x64;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x68), c.g[V0][0]);
                    let t = true;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x3ec), 0u64);
                    if t {
                        pc = 0x002b3330;
                        continue;
                    }
                    pc = 0x002b2bcc;
                    continue;
                }
                0x002b2bcc => {
                    c.cycles += 1;
                    pc = 0x002b2bd0;
                    continue;
                }
                0x002b2bd0 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002b2bd8);
                    c.g[A1][0] = sx((c.g[FP][0] as u32).wrapping_add(0x3570));
                    call_ptr(c, 0x0041aa88, 0x002b2bd8)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = 0xb;
                    if t {
                        pc = 0x002b3330;
                        continue;
                    }
                    pc = 0x002b2be0;
                    continue;
                }
                0x002b2be0 => {
                    c.cycles += 26;
                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[V1][0] = c.ld((c.g[S2][0] as u32).wrapping_add(0x3f8));
                    c.g[V0][0] = 0x1;
                    c.mult(0, 4, 5, 4);
                    c.g[V0][0] = c.g[V0][0] << (c.g[A1][0] & 63);
                    c.g[V1][0] = c.g[V1][0] | c.g[V0][0];
                    c.g[A1][0] = c.g[S0][0];
                    c.sd((c.g[S2][0] as u32).wrapping_add(0x3f8), c.g[V1][0]);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x124));
                    c.g[RA][0] = sx(0x002b2c0c);
                    c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, 0x004166f4, 0x002b2c0c)?;
                    c.g[A1][0] = 0x480000;
                    c.g[A2][0] = 0u64;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3458));
                    c.g[A3][0] = 0u64;
                    c.g[RA][0] = sx(0x002b2c24);
                    c.g[A0][0] = 0xac;
                    call_ptr(c, 0x00317d70, 0x002b2c24)?;
                    c.g[RA][0] = sx(0x002b2c2c);
                    c.g[A0][0] = c.g[V0][0];
                    Callee {
                        addr: 0x002b1a98,
                        f: ee::s08::cSongConfiguration_ctor,
                    }
                    .call(c, 0x002b2c2c)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x4));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.sw(c.g[V1][0] as u32, c.g[V0][0]);
                    let t = true;
                    c.g[S4][0] = c.g[A0][0];
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b2c48;
                    continue;
                }
                0x002b2c48 => {
                    c.cycles += 10;
                    c.g[RA][0] = sx(0x002b2c50);
                    c.g[A0][0] = c.g[S3][0];
                    Callee {
                        addr: 0x002a7da0,
                        f: ee::s08::IniParser_ReadToken,
                    }
                    .call(c, 0x002b2c50)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[V0][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x37f0));
                    c.g[RA][0] = sx(0x002b2c68);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b2c68)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x002b2c88;
                        continue;
                    }
                    pc = 0x002b2c70;
                    continue;
                }
                0x002b2c70 => {
                    c.cycles += 6;
                    c.g[A2][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A1][0] = c.g[S1][0];
                    c.g[A0][0] = c.g[S3][0];
                    c.mult(0, 6, 6, 22);
                    let t = true;
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x934));
                    if t {
                        pc = 0x002b2ce4;
                        continue;
                    }
                    pc = 0x002b2c88;
                    continue;
                }
                0x002b2c88 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x37f8));
                    c.g[RA][0] = sx(0x002b2c98);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b2c98)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x002b2cb8;
                        continue;
                    }
                    pc = 0x002b2ca0;
                    continue;
                }
                0x002b2ca0 => {
                    c.cycles += 6;
                    c.g[A2][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A1][0] = c.g[S1][0];
                    c.g[A0][0] = c.g[S3][0];
                    c.mult(0, 6, 6, 22);
                    let t = true;
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x2234));
                    if t {
                        pc = 0x002b2ce4;
                        continue;
                    }
                    pc = 0x002b2cb8;
                    continue;
                }
                0x002b2cb8 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3800));
                    c.g[RA][0] = sx(0x002b2cc8);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b2cc8)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x002b2cf4;
                        continue;
                    }
                    pc = 0x002b2cd0;
                    continue;
                }
                0x002b2cd0 => {
                    c.cycles += 5;
                    c.g[A2][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A1][0] = c.g[S1][0];
                    c.g[A0][0] = c.g[S3][0];
                    c.mult(0, 6, 6, 22);
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x3b34));
                    pc = 0x002b2ce4;
                    continue;
                }
                0x002b2ce4 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002b2cec);
                    c.g[A2][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[A2][0] as u32));
                    Callee {
                        addr: 0x002a7ff8,
                        f: ee::s08::IniParser_GetString,
                    }
                    .call(c, 0x002b2cec)?;
                    let t = true;

                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b2cf4;
                    continue;
                }
                0x002b2cf4 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3808));
                    c.g[RA][0] = sx(0x002b2d04);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b2d04)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002b2d3c;
                        continue;
                    }
                    pc = 0x002b2d0c;
                    continue;
                }
                0x002b2d0c => {
                    c.cycles += 8;
                    c.g[A1][0] = c.g[S1][0];
                    c.g[A0][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x002b2d1c);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x890));
                    Callee {
                        addr: 0x002a80d8,
                        f: ee::s08::IniParser_GetInt,
                    }
                    .call(c, 0x002b2d1c)?;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x890));
                    c.g[V0][0] = 0x1;
                    let t = c.g[V1][0] != c.g[V0][0];

                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b2d2c;
                    continue;
                }
                0x002b2d2c => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3ec));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    let t = true;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x3ec), c.g[V0][0]);
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b2d3c;
                    continue;
                }
                0x002b2d3c => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3470));
                    c.g[RA][0] = sx(0x002b2d4c);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b2d4c)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002b2d94;
                        continue;
                    }
                    pc = 0x002b2d54;
                    continue;
                }
                0x002b2d54 => {
                    c.cycles += 8;
                    c.g[A1][0] = c.g[S1][0];
                    c.g[A0][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x002b2d64);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x894));
                    Callee {
                        addr: 0x002a80d8,
                        f: ee::s08::IniParser_GetInt,
                    }
                    .call(c, 0x002b2d64)?;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x894));
                    c.g[V0][0] = ((c.g[A1][0] as i64) < 5i64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = 0x14;
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b2d74;
                    continue;
                }
                0x002b2d74 => {
                    c.cycles += 8;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[V0][0] = sx((c.g[A1][0] as u32) << 2);
                    c.mult(0, 3, 3, 4);
                    c.g[A1][0] = 0x1;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = sx((c.g[S7][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    let t = true;
                    c.sw(c.g[V0][0] as u32, c.g[A1][0]);
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b2d94;
                    continue;
                }
                0x002b2d94 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3480));
                    c.g[RA][0] = sx(0x002b2da4);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b2da4)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x002b2ddc;
                        continue;
                    }
                    pc = 0x002b2dac;
                    continue;
                }
                0x002b2dac => {
                    c.cycles += 12;
                    c.g[A1][0] = c.g[S1][0];
                    c.g[A0][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x002b2dbc);
                    c.g[A2][0] = c.g[S5][0];
                    Callee {
                        addr: 0x002a7ff8,
                        f: ee::s08::IniParser_GetString,
                    }
                    .call(c, 0x002b2dbc)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A1][0] = c.g[S5][0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[RA][0] = sx(0x002b2dd4);
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    call_ptr(c, 0x004166f4, 0x002b2dd4)?;
                    let t = true;

                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b2ddc;
                    continue;
                }
                0x002b2ddc => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3810));
                    c.g[RA][0] = sx(0x002b2dec);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b2dec)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002b2e28;
                        continue;
                    }
                    pc = 0x002b2df4;
                    continue;
                }
                0x002b2df4 => {
                    c.cycles += 13;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002b2e04);
                    c.g[A2][0] = c.g[S5][0];
                    Callee {
                        addr: 0x002a7ff8,
                        f: ee::s08::IniParser_GetString,
                    }
                    .call(c, 0x002b2e04)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A1][0] = c.g[S5][0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    c.g[RA][0] = sx(0x002b2e20);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x20));
                    call_ptr(c, 0x004166f4, 0x002b2e20)?;
                    let t = true;

                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b2e28;
                    continue;
                }
                0x002b2e28 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3490));
                    c.g[RA][0] = sx(0x002b2e38);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b2e38)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002b2e98;
                        continue;
                    }
                    pc = 0x002b2e40;
                    continue;
                }
                0x002b2e40 => {
                    c.cycles += 22;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002b2e50);
                    c.g[A2][0] = c.g[S5][0];
                    Callee {
                        addr: 0x002a7ff8,
                        f: ee::s08::IniParser_GetString,
                    }
                    .call(c, 0x002b2e50)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A1][0] = c.g[S5][0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x40));
                    c.g[A0][0] = sx((c.g[A0][0] as u32) << 5);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x44));
                    c.g[RA][0] = sx(0x002b2e78);
                    c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, 0x004166f4, 0x002b2e78)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x40));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    let t = true;
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x40), c.g[V0][0]);
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b2e98;
                    continue;
                }
                0x002b2e98 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x34a0));
                    c.g[RA][0] = sx(0x002b2ea8);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b2ea8)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002b2edc;
                        continue;
                    }
                    pc = 0x002b2eb0;
                    continue;
                }
                0x002b2eb0 => {
                    c.cycles += 11;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002b2ec0);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x898));
                    Callee {
                        addr: 0x002a80d8,
                        f: ee::s08::IniParser_GetInt,
                    }
                    .call(c, 0x002b2ec0)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x898));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = true;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x64), c.g[A0][0]);
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b2edc;
                    continue;
                }
                0x002b2edc => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x34b0));
                    c.g[RA][0] = sx(0x002b2eec);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b2eec)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002b2f20;
                        continue;
                    }
                    pc = 0x002b2ef4;
                    continue;
                }
                0x002b2ef4 => {
                    c.cycles += 11;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002b2f04);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x898));
                    Callee {
                        addr: 0x002a80d8,
                        f: ee::s08::IniParser_GetInt,
                    }
                    .call(c, 0x002b2f04)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x898));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = true;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x68), c.g[A0][0]);
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b2f20;
                    continue;
                }
                0x002b2f20 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x34c0));
                    c.g[RA][0] = sx(0x002b2f30);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b2f30)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002b2f64;
                        continue;
                    }
                    pc = 0x002b2f38;
                    continue;
                }
                0x002b2f38 => {
                    c.cycles += 11;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002b2f48);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x898));
                    Callee {
                        addr: 0x002a80d8,
                        f: ee::s08::IniParser_GetInt,
                    }
                    .call(c, 0x002b2f48)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x898));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = true;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x6c), c.g[A0][0]);
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b2f64;
                    continue;
                }
                0x002b2f64 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x34d0));
                    c.g[RA][0] = sx(0x002b2f74);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b2f74)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002b2fa8;
                        continue;
                    }
                    pc = 0x002b2f7c;
                    continue;
                }
                0x002b2f7c => {
                    c.cycles += 11;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002b2f8c);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x898));
                    Callee {
                        addr: 0x002a80d8,
                        f: ee::s08::IniParser_GetInt,
                    }
                    .call(c, 0x002b2f8c)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x898));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = true;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x70), c.g[A0][0]);
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b2fa8;
                    continue;
                }
                0x002b2fa8 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x34e0));
                    c.g[RA][0] = sx(0x002b2fb8);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b2fb8)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002b2fec;
                        continue;
                    }
                    pc = 0x002b2fc0;
                    continue;
                }
                0x002b2fc0 => {
                    c.cycles += 11;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002b2fd0);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x898));
                    Callee {
                        addr: 0x002a80d8,
                        f: ee::s08::IniParser_GetInt,
                    }
                    .call(c, 0x002b2fd0)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x898));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = true;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x74), c.g[A0][0]);
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b2fec;
                    continue;
                }
                0x002b2fec => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x34f0));
                    c.g[RA][0] = sx(0x002b2ffc);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b2ffc)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002b3030;
                        continue;
                    }
                    pc = 0x002b3004;
                    continue;
                }
                0x002b3004 => {
                    c.cycles += 11;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002b3014);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x898));
                    Callee {
                        addr: 0x002a80d8,
                        f: ee::s08::IniParser_GetInt,
                    }
                    .call(c, 0x002b3014)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x898));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = true;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x78), c.g[A0][0]);
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b3030;
                    continue;
                }
                0x002b3030 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3500));
                    c.g[RA][0] = sx(0x002b3040);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b3040)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002b3074;
                        continue;
                    }
                    pc = 0x002b3048;
                    continue;
                }
                0x002b3048 => {
                    c.cycles += 11;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002b3058);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x898));
                    Callee {
                        addr: 0x002a80d8,
                        f: ee::s08::IniParser_GetInt,
                    }
                    .call(c, 0x002b3058)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x898));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = true;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x7c), c.g[A0][0]);
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b3074;
                    continue;
                }
                0x002b3074 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3510));
                    c.g[RA][0] = sx(0x002b3084);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b3084)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002b30b8;
                        continue;
                    }
                    pc = 0x002b308c;
                    continue;
                }
                0x002b308c => {
                    c.cycles += 11;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002b309c);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x898));
                    Callee {
                        addr: 0x002a80d8,
                        f: ee::s08::IniParser_GetInt,
                    }
                    .call(c, 0x002b309c)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x898));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = true;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x80), c.g[A0][0]);
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b30b8;
                    continue;
                }
                0x002b30b8 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3520));
                    c.g[RA][0] = sx(0x002b30c8);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b30c8)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002b30fc;
                        continue;
                    }
                    pc = 0x002b30d0;
                    continue;
                }
                0x002b30d0 => {
                    c.cycles += 11;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002b30e0);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x898));
                    Callee {
                        addr: 0x002a80d8,
                        f: ee::s08::IniParser_GetInt,
                    }
                    .call(c, 0x002b30e0)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x898));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = true;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x84), c.g[A0][0]);
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b30fc;
                    continue;
                }
                0x002b30fc => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3530));
                    c.g[RA][0] = sx(0x002b310c);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b310c)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002b3140;
                        continue;
                    }
                    pc = 0x002b3114;
                    continue;
                }
                0x002b3114 => {
                    c.cycles += 11;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002b3124);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x898));
                    Callee {
                        addr: 0x002a80d8,
                        f: ee::s08::IniParser_GetInt,
                    }
                    .call(c, 0x002b3124)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x898));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = true;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x88), c.g[A0][0]);
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b3140;
                    continue;
                }
                0x002b3140 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3540));
                    c.g[RA][0] = sx(0x002b3150);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b3150)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x002b3184;
                        continue;
                    }
                    pc = 0x002b3158;
                    continue;
                }
                0x002b3158 => {
                    c.cycles += 11;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002b3168);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x898));
                    Callee {
                        addr: 0x002a80d8,
                        f: ee::s08::IniParser_GetInt,
                    }
                    .call(c, 0x002b3168)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x898));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = true;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x8c), c.g[A0][0]);
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b3184;
                    continue;
                }
                0x002b3184 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3818));
                    c.g[RA][0] = sx(0x002b3194);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b3194)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002b31c8;
                        continue;
                    }
                    pc = 0x002b319c;
                    continue;
                }
                0x002b319c => {
                    c.cycles += 11;
                    c.g[A1][0] = c.g[S1][0];
                    c.g[A0][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x002b31ac);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x89c));
                    Callee {
                        addr: 0x002a8070,
                        f: ee::s08::IniParser_GetFloat,
                    }
                    .call(c, 0x002b31ac)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x89c));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = true;
                    c.swc1(0, (c.g[V0][0] as u32).wrapping_add(0x90));
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b31c8;
                    continue;
                }
                0x002b31c8 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3550));
                    c.g[RA][0] = sx(0x002b31d8);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b31d8)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x002b320c;
                        continue;
                    }
                    pc = 0x002b31e0;
                    continue;
                }
                0x002b31e0 => {
                    c.cycles += 11;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002b31f0);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x898));
                    Callee {
                        addr: 0x002a80d8,
                        f: ee::s08::IniParser_GetInt,
                    }
                    .call(c, 0x002b31f0)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x898));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = true;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x98), c.g[A0][0]);
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b320c;
                    continue;
                }
                0x002b320c => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3820));
                    c.g[RA][0] = sx(0x002b321c);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b321c)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002b3250;
                        continue;
                    }
                    pc = 0x002b3224;
                    continue;
                }
                0x002b3224 => {
                    c.cycles += 11;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002b3234);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x898));
                    Callee {
                        addr: 0x002a80d8,
                        f: ee::s08::IniParser_GetInt,
                    }
                    .call(c, 0x002b3234)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x898));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = true;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x9c), c.g[A0][0]);
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b3250;
                    continue;
                }
                0x002b3250 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3560));
                    c.g[RA][0] = sx(0x002b3260);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b3260)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x002b3294;
                        continue;
                    }
                    pc = 0x002b3268;
                    continue;
                }
                0x002b3268 => {
                    c.cycles += 11;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002b3278);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x898));
                    Callee {
                        addr: 0x002a80d8,
                        f: ee::s08::IniParser_GetInt,
                    }
                    .call(c, 0x002b3278)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x898));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = true;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x94), c.g[A0][0]);
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b3294;
                    continue;
                }
                0x002b3294 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3828));
                    c.g[RA][0] = sx(0x002b32a4);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b32a4)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x002b32d8;
                        continue;
                    }
                    pc = 0x002b32ac;
                    continue;
                }
                0x002b32ac => {
                    c.cycles += 11;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002b32bc);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x898));
                    Callee {
                        addr: 0x002a80d8,
                        f: ee::s08::IniParser_GetInt,
                    }
                    .call(c, 0x002b32bc)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x898));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = true;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0xa0), c.g[A0][0]);
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b32d8;
                    continue;
                }
                0x002b32d8 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3830));
                    c.g[RA][0] = sx(0x002b32e8);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x002b32e8)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A0][0] = c.g[S3][0];
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b32f0;
                    continue;
                }
                0x002b32f0 => {
                    c.cycles += 9;
                    c.g[A1][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x002b32fc);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x898));
                    Callee {
                        addr: 0x002a80d8,
                        f: ee::s08::IniParser_GetInt,
                    }
                    .call(c, 0x002b32fc)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x898));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    c.sw((c.g[V0][0] as u32).wrapping_add(0xa4), c.g[A0][0]);
                    pc = 0x002b3314;
                    continue;
                }
                0x002b3314 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002b331c);
                    c.g[A0][0] = c.g[S3][0];
                    Callee {
                        addr: 0x002a7f90,
                        f: ee::s08::IniParser_AtSectionEnd,
                    }
                    .call(c, 0x002b331c)?;
                    let t = c.g[V0][0] == 0u64;

                    if t {
                        if back_edge_unwinds(c, 0x002b2c48) {
                            return Ok(());
                        }
                        pc = 0x002b2c48;
                        continue;
                    }
                    pc = 0x002b3324;
                    continue;
                }
                0x002b3324 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x3e4), c.g[V0][0]);
                    pc = 0x002b3330;
                    continue;
                }
                0x002b3330 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[V0][0] = ((c.g[V0][0] as i64) < 64i64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = c.g[S3][0];
                    if t {
                        pc = 0x002b3358;
                        continue;
                    }
                    pc = 0x002b3340;
                    continue;
                }
                0x002b3340 => {
                    c.cycles += 5;
                    c.g[RA][0] = sx(0x002b3348);
                    c.g[A0][0] = c.g[S3][0];
                    Callee {
                        addr: 0x002a7b08,
                        f: ee::s08::IniParser_NextSection,
                    }
                    .call(c, 0x002b3348)?;
                    c.g[S0][0] = c.g[V0][0];
                    let t = c.g[S0][0] != 0u64;
                    c.g[A0][0] = c.g[S0][0];
                    if t {
                        if back_edge_unwinds(c, 0x002b2bd0) {
                            return Ok(());
                        }
                        pc = 0x002b2bd0;
                        continue;
                    }
                    pc = 0x002b3354;
                    continue;
                }
                0x002b3354 => {
                    c.cycles += 1;
                    c.g[A0][0] = c.g[S3][0];
                    pc = 0x002b3358;
                    continue;
                }
                0x002b3358 => {
                    c.cycles += 15;
                    c.g[RA][0] = sx(0x002b3360);
                    c.g[A1][0] = 0x2;
                    Callee {
                        addr: 0x002a7890,
                        f: ee::s08::IniParser_dtor,
                    }
                    .call(c, 0x002b3360)?;
                    c.g[V0][0] = c.g[S2][0];
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x930));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x920));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x910));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x900));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x8f0));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x8e0));
                    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x8d0));
                    c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x8c0));
                    c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x8b0));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x8a0));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x940));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x002b28c0, 0x002b3394);
                    return Ok(());
                }
            }
        }
    });
}

/// Native resume of `music_player_ctor` (converted from the `generated` body): any entry
/// other than 0x002b28c0, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn music_player_ctor_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x002b28c0 => {
                    c.cycles += 17;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x940));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x930));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x920));
                    c.g[S0][0] = c.g[T0][0];
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x910));
                    c.g[S1][0] = c.g[A2][0];
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x900));
                    c.g[S2][0] = c.g[A0][0];
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x8f0));
                    c.g[S3][0] = c.g[A3][0];
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x8e0));
                    c.g[S4][0] = c.g[A1][0];
                    c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x8d0));
                    c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x8c0));
                    c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x8b0));
                    let t = c.g[S4][0] == 0u64;
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x8a0), c.g[RA][0]);
                    if t {
                        pc = 0x002b2954;
                        continue;
                    }
                    pc = 0x002b2904;
                    continue;
                }
                0x002b2904 => {
                    c.cycles += 20;
                    c.g[V0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x5448));
                    c.g[A2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x5f20));
                    c.g[V1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x5450));
                    c.g[A0][0] = c.g[V0][0];
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x5f20), c.g[V1][0]);
                    c.g[A1][0] = c.g[S0][0];
                    c.sw(c.g[S2][0] as u32, c.g[A2][0]);
                    c.g[RA][0] = sx(0x002b2928);
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x5628), c.g[V0][0]);
                    Callee {
                        addr: 0x002ade88,
                        f: ee::s08::SoundManagerRef_ctor,
                    }
                    .call(c, 0x002b2928)?;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x5f20));
                    c.g[A1][0] = 0u64;
                    c.g[A2][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002b293c);
                    c.g[A3][0] = c.g[S0][0];
                    call_ptr(c, 0x0028b9b8, 0x002b293c)?;
                    c.g[A0][0] = c.lw(c.g[S2][0] as u32);
                    c.g[A2][0] = c.g[S1][0];
                    c.g[A3][0] = c.g[S3][0];
                    c.g[T0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x002b2954);
                    c.g[A1][0] = 0u64;
                    Callee {
                        addr: 0x002aa490,
                        f: ee::s08::StreamArray_ctor,
                    }
                    .call(c, 0x002b2954)?;
                    pc = 0x002b2954;
                    continue;
                }
                0x002b2954 => {
                    c.cycles += 17;
                    c.g[V1][0] = c.lw(c.g[S2][0] as u32);
                    c.g[A1][0] = 0x480000;
                    c.g[A2][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3928));
                    c.g[A0][0] = 0x480000;
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x3b48));
                    c.g[A3][0] = 0x480000;
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x1d8));
                    c.g[T5][0] = sx((c.g[A3][0] as u32).wrapping_add(0x3948));
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x4), c.g[A2][0]);
                    c.g[V0][0] = c.lw(c.g[S2][0] as u32);
                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                    c.sw((c.g[V1][0] as u32).wrapping_add(0xab0), c.g[A0][0]);
                    c.g[V0][0] = c.lw(c.g[S2][0] as u32);
                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                    let t = c.g[S4][0] != 0u64;
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x1d4), c.g[T5][0]);
                    if t {
                        pc = 0x002b2a48;
                        continue;
                    }
                    pc = 0x002b2998;
                    continue;
                }
                0x002b2998 => {
                    c.cycles += 44;
                    c.g[V1][0] = c.ld((c.g[A2][0] as u32).wrapping_add(0x10));
                    c.g[T4][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[A0][0] = c.ld((c.g[A2][0] as u32).wrapping_add(0x18));
                    c.g[A1][0] = c.ld((c.g[A1][0] as u32).wrapping_add(0x3928));
                    c.g[V0][0] = c.ld((c.g[A2][0] as u32).wrapping_add(0x8));
                    c.sd(c.g[SP][0] as u32, c.g[A1][0]);
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x18), c.g[A0][0]);
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[V1][0]);
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    c.g[V0][0] = c.lw(c.g[S2][0] as u32);
                    c.g[T1][0] = c.ld((c.g[A3][0] as u32).wrapping_add(0x3948));
                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                    c.g[A0][0] = c.lhu((c.g[A2][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1d8));
                    c.g[T2][0] = c.ld((c.g[T5][0] as u32).wrapping_add(0x8));
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x4), c.g[SP][0]);
                    c.g[T3][0] = c.ld((c.g[T5][0] as u32).wrapping_add(0x10));
                    c.g[A3][0] = c.lw(c.g[S2][0] as u32);
                    c.g[T0][0] = c.ld((c.g[T5][0] as u32).wrapping_add(0x18));
                    c.g[V1][0] = c.lw(c.g[A3][0] as u32);
                    c.g[A2][0] = c.ld((c.g[T5][0] as u32).wrapping_add(0x20));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1d8));
                    c.g[V1][0] = c.ld((c.g[T5][0] as u32).wrapping_add(0x30));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x5448));
                    c.g[A1][0] = c.ld((c.g[T5][0] as u32).wrapping_add(0x28));
                    c.g[V0][0] = sx((c.g[S2][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x50), c.g[V1][0]);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[T1][0]);
                    c.sh((c.g[SP][0] as u32).wrapping_add(0x8), c.g[A0][0]);
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x28), c.g[T2][0]);
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[T3][0]);
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x38), c.g[T0][0]);
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x40), c.g[A2][0]);
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x48), c.g[A1][0]);
                    c.g[A0][0] = c.lhu((c.g[T5][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.lw(c.g[A3][0] as u32);
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x1d4), c.g[T4][0]);
                    c.g[V1][0] = c.lw(c.g[S2][0] as u32);
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x5450));
                    c.g[V0][0] = sx((c.g[S2][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.sh((c.g[SP][0] as u32).wrapping_add(0x28), c.g[A0][0]);
                    pc = 0x002b2a48;
                    continue;
                }
                0x002b2a48 => {
                    c.cycles += 28;
                    c.g[V0][0] = 0x480000;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x3e4), 0u64);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x38f8));
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x3e8), 0u64);
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x5440), c.g[V0][0]);
                    c.g[A1][0] = 0x480000;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x3ec), 0u64);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3448));
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x3f0), 0u64);
                    c.g[A2][0] = 0u64;
                    c.sd((c.g[S2][0] as u32).wrapping_add(0x3f8), 0u64);
                    c.g[A3][0] = 0u64;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x408), 0u64);
                    c.g[A0][0] = 0x6400;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x418), 0u64);
                    c.g[S7][0] = sx((c.g[S2][0] as u32).wrapping_add(0x420));
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x5438), 0u64);
                    c.g[FP][0] = 0x4a0000;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x543c), 0u64);
                    c.g[RA][0] = sx(0x002b2a9c);
                    c.sw((c.g[GP][0] as u32).wrapping_add(0x6fc), c.g[S2][0]);
                    call_ptr(c, 0x00317e30, 0x002b2a9c)?;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x5434), c.g[V0][0]);
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x920));
                    c.g[S3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
                    c.g[A3][0] = c.g[S7][0];
                    c.g[A2][0] = 0x14;
                    c.g[V1][0] = 0u64;
                    c.mult(0, 4, 3, 6);
                    pc = 0x002b2ab8;
                    continue;
                }
                0x002b2ab8 => {
                    c.cycles += 4;
                    c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[A3][0] as u32));
                    c.g[A0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x10));
                    c.g[V1][0] = 0x4;
                    pc = 0x002b2ac8;
                    continue;
                }
                0x002b2ac8 => {
                    c.cycles += 7;
                    c.sw(c.g[V0][0] as u32, 0u64);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x1));
                    let t = (c.g[V1][0] as i64) >= 0;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x4));
                    if t {
                        if back_edge_unwinds(c, 0x002b2ac8) {
                            return Ok(());
                        }
                        pc = 0x002b2ac8;
                        continue;
                    }
                    pc = 0x002b2ae4;
                    continue;
                }
                0x002b2ae4 => {
                    c.cycles += 4;
                    c.g[V1][0] = c.g[A0][0];
                    c.g[V0][0] = ((c.g[V1][0] as i64) < 64i64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.mult(0, 4, 3, 6);
                    if t {
                        if back_edge_unwinds(c, 0x002b2ab8) {
                            return Ok(());
                        }
                        pc = 0x002b2ab8;
                        continue;
                    }
                    pc = 0x002b2af4;
                    continue;
                }
                0x002b2af4 => {
                    c.cycles += 3;
                    c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x10));
                    c.g[V1][0] = 0x4;
                    pc = 0x002b2b00;
                    continue;
                }
                0x002b2b00 => {
                    c.cycles += 7;
                    c.sw(c.g[V0][0] as u32, 0u64);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x1));
                    let t = (c.g[V1][0] as i64) >= 0;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x4));
                    if t {
                        if back_edge_unwinds(c, 0x002b2b00) {
                            return Ok(());
                        }
                        pc = 0x002b2b00;
                        continue;
                    }
                    pc = 0x002b2b1c;
                    continue;
                }
                0x002b2b1c => {
                    c.cycles += 5;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1900));
                    c.g[V0][0] = c.lbu((c.g[A1][0] as u32).wrapping_add(0x35a8));
                    pc = 0x002b2b30;
                    continue;
                }
                0x002b2b30 => {
                    c.cycles += 9;
                    c.sb((c.g[A0][0] as u32).wrapping_add(0x934), c.g[V0][0]);
                    c.g[V1][0] = c.lbu((c.g[A1][0] as u32).wrapping_add(0x35a8));
                    c.sb((c.g[A0][0] as u32).wrapping_add(0x2234), c.g[V1][0]);
                    c.g[V0][0] = c.lbu((c.g[A1][0] as u32).wrapping_add(0x35a8));
                    c.sb((c.g[A0][0] as u32).wrapping_add(0x3b34), c.g[V0][0]);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x64));
                    c.g[V0][0] = ((c.g[A0][0] as i64) < (c.g[A2][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = c.lbu((c.g[A1][0] as u32).wrapping_add(0x35a8));
                    if t {
                        if back_edge_unwinds(c, 0x002b2b30) {
                            return Ok(());
                        }
                        pc = 0x002b2b30;
                        continue;
                    }
                    pc = 0x002b2b54;
                    continue;
                }
                0x002b2b54 => {
                    c.cycles += 11;
                    c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x6f8));
                    c.g[A0][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x002b2b64);
                    c.g[A2][0] = 0x100;
                    Callee {
                        addr: 0x002a77f8,
                        f: ee::s08::IniParser_ctor,
                    }
                    .call(c, 0x002b2b64)?;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x64));
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = sx((c.g[FP][0] as u32).wrapping_add(0x3570));
                    c.g[RA][0] = sx(0x002b2b78);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x68), c.g[V1][0]);
                    Callee {
                        addr: 0x002a7bf8,
                        f: ee::s08::IniParser_FindSection,
                    }
                    .call(c, 0x002b2b78)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[S0][0] = 0x480000;
                    if t {
                        pc = 0x002b2bb0;
                        continue;
                    }
                    pc = 0x002b2b80;
                    continue;
                }
                0x002b2b80 => {
                    c.cycles += 2;
                    let t = true;

                    if t {
                        pc = 0x002b2ba0;
                        continue;
                    }
                    pc = 0x002b2b88;
                    continue;
                }
                0x002b2b88 => {
                    c.cycles += 6;
                    c.g[RA][0] = sx(0x002b2b90);
                    c.g[A0][0] = c.g[S3][0];
                    Callee {
                        addr: 0x002a7da0,
                        f: ee::s08::IniParser_ReadToken,
                    }
                    .call(c, 0x002b2b90)?;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x28c0));
                    c.g[RA][0] = sx(0x002b2ba0);
                    c.g[A2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x104));
                    Callee {
                        addr: 0x002a7ff8,
                        f: ee::s08::IniParser_GetString,
                    }
                    .call(c, 0x002b2ba0)?;
                    pc = 0x002b2ba0;
                    continue;
                }
                0x002b2ba0 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002b2ba8);
                    c.g[A0][0] = c.g[S3][0];
                    Callee {
                        addr: 0x002a7f90,
                        f: ee::s08::IniParser_AtSectionEnd,
                    }
                    .call(c, 0x002b2ba8)?;
                    let t = c.g[V0][0] == 0u64;

                    if t {
                        if back_edge_unwinds(c, 0x002b2b88) {
                            return Ok(());
                        }
                        pc = 0x002b2b88;
                        continue;
                    }
                    pc = 0x002b2bb0;
                    continue;
                }
                0x002b2bb0 => {
                    c.cycles += 7;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x64));
                    c.g[S5][0] = sx((c.g[SP][0] as u32).wrapping_add(0x870));
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x3e4), 0u64);
                    c.g[S6][0] = 0x64;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x68), c.g[V0][0]);
                    let t = true;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x3ec), 0u64);
                    if t {
                        pc = 0x002b3330;
                        continue;
                    }
                    pc = 0x002b2bcc;
                    continue;
                }
                0x002b2bcc => {
                    c.cycles += 1;
                    pc = 0x002b2bd0;
                    continue;
                }
                0x002b2bd0 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002b2bd8);
                    c.g[A1][0] = sx((c.g[FP][0] as u32).wrapping_add(0x3570));
                    call_ptr(c, 0x0041aa88, 0x002b2bd8)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = 0xb;
                    if t {
                        pc = 0x002b3330;
                        continue;
                    }
                    pc = 0x002b2be0;
                    continue;
                }
                0x002b2be0 => {
                    c.cycles += 26;
                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[V1][0] = c.ld((c.g[S2][0] as u32).wrapping_add(0x3f8));
                    c.g[V0][0] = 0x1;
                    c.mult(0, 4, 5, 4);
                    c.g[V0][0] = c.g[V0][0] << (c.g[A1][0] & 63);
                    c.g[V1][0] = c.g[V1][0] | c.g[V0][0];
                    c.g[A1][0] = c.g[S0][0];
                    c.sd((c.g[S2][0] as u32).wrapping_add(0x3f8), c.g[V1][0]);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x124));
                    c.g[RA][0] = sx(0x002b2c0c);
                    c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, 0x004166f4, 0x002b2c0c)?;
                    c.g[A1][0] = 0x480000;
                    c.g[A2][0] = 0u64;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3458));
                    c.g[A3][0] = 0u64;
                    c.g[RA][0] = sx(0x002b2c24);
                    c.g[A0][0] = 0xac;
                    call_ptr(c, 0x00317d70, 0x002b2c24)?;
                    c.g[RA][0] = sx(0x002b2c2c);
                    c.g[A0][0] = c.g[V0][0];
                    Callee {
                        addr: 0x002b1a98,
                        f: ee::s08::cSongConfiguration_ctor,
                    }
                    .call(c, 0x002b2c2c)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x4));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.sw(c.g[V1][0] as u32, c.g[V0][0]);
                    let t = true;
                    c.g[S4][0] = c.g[A0][0];
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b2c48;
                    continue;
                }
                0x002b2c48 => {
                    c.cycles += 10;
                    c.g[RA][0] = sx(0x002b2c50);
                    c.g[A0][0] = c.g[S3][0];
                    Callee {
                        addr: 0x002a7da0,
                        f: ee::s08::IniParser_ReadToken,
                    }
                    .call(c, 0x002b2c50)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[V0][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x37f0));
                    c.g[RA][0] = sx(0x002b2c68);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b2c68)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x002b2c88;
                        continue;
                    }
                    pc = 0x002b2c70;
                    continue;
                }
                0x002b2c70 => {
                    c.cycles += 6;
                    c.g[A2][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A1][0] = c.g[S1][0];
                    c.g[A0][0] = c.g[S3][0];
                    c.mult(0, 6, 6, 22);
                    let t = true;
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x934));
                    if t {
                        pc = 0x002b2ce4;
                        continue;
                    }
                    pc = 0x002b2c88;
                    continue;
                }
                0x002b2c88 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x37f8));
                    c.g[RA][0] = sx(0x002b2c98);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b2c98)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x002b2cb8;
                        continue;
                    }
                    pc = 0x002b2ca0;
                    continue;
                }
                0x002b2ca0 => {
                    c.cycles += 6;
                    c.g[A2][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A1][0] = c.g[S1][0];
                    c.g[A0][0] = c.g[S3][0];
                    c.mult(0, 6, 6, 22);
                    let t = true;
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x2234));
                    if t {
                        pc = 0x002b2ce4;
                        continue;
                    }
                    pc = 0x002b2cb8;
                    continue;
                }
                0x002b2cb8 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3800));
                    c.g[RA][0] = sx(0x002b2cc8);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b2cc8)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x002b2cf4;
                        continue;
                    }
                    pc = 0x002b2cd0;
                    continue;
                }
                0x002b2cd0 => {
                    c.cycles += 5;
                    c.g[A2][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A1][0] = c.g[S1][0];
                    c.g[A0][0] = c.g[S3][0];
                    c.mult(0, 6, 6, 22);
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x3b34));
                    pc = 0x002b2ce4;
                    continue;
                }
                0x002b2ce4 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002b2cec);
                    c.g[A2][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[A2][0] as u32));
                    Callee {
                        addr: 0x002a7ff8,
                        f: ee::s08::IniParser_GetString,
                    }
                    .call(c, 0x002b2cec)?;
                    let t = true;

                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b2cf4;
                    continue;
                }
                0x002b2cf4 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3808));
                    c.g[RA][0] = sx(0x002b2d04);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b2d04)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002b2d3c;
                        continue;
                    }
                    pc = 0x002b2d0c;
                    continue;
                }
                0x002b2d0c => {
                    c.cycles += 8;
                    c.g[A1][0] = c.g[S1][0];
                    c.g[A0][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x002b2d1c);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x890));
                    Callee {
                        addr: 0x002a80d8,
                        f: ee::s08::IniParser_GetInt,
                    }
                    .call(c, 0x002b2d1c)?;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x890));
                    c.g[V0][0] = 0x1;
                    let t = c.g[V1][0] != c.g[V0][0];

                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b2d2c;
                    continue;
                }
                0x002b2d2c => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3ec));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    let t = true;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x3ec), c.g[V0][0]);
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b2d3c;
                    continue;
                }
                0x002b2d3c => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3470));
                    c.g[RA][0] = sx(0x002b2d4c);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b2d4c)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002b2d94;
                        continue;
                    }
                    pc = 0x002b2d54;
                    continue;
                }
                0x002b2d54 => {
                    c.cycles += 8;
                    c.g[A1][0] = c.g[S1][0];
                    c.g[A0][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x002b2d64);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x894));
                    Callee {
                        addr: 0x002a80d8,
                        f: ee::s08::IniParser_GetInt,
                    }
                    .call(c, 0x002b2d64)?;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x894));
                    c.g[V0][0] = ((c.g[A1][0] as i64) < 5i64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = 0x14;
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b2d74;
                    continue;
                }
                0x002b2d74 => {
                    c.cycles += 8;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[V0][0] = sx((c.g[A1][0] as u32) << 2);
                    c.mult(0, 3, 3, 4);
                    c.g[A1][0] = 0x1;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = sx((c.g[S7][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    let t = true;
                    c.sw(c.g[V0][0] as u32, c.g[A1][0]);
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b2d94;
                    continue;
                }
                0x002b2d94 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3480));
                    c.g[RA][0] = sx(0x002b2da4);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b2da4)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x002b2ddc;
                        continue;
                    }
                    pc = 0x002b2dac;
                    continue;
                }
                0x002b2dac => {
                    c.cycles += 12;
                    c.g[A1][0] = c.g[S1][0];
                    c.g[A0][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x002b2dbc);
                    c.g[A2][0] = c.g[S5][0];
                    Callee {
                        addr: 0x002a7ff8,
                        f: ee::s08::IniParser_GetString,
                    }
                    .call(c, 0x002b2dbc)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A1][0] = c.g[S5][0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[RA][0] = sx(0x002b2dd4);
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    call_ptr(c, 0x004166f4, 0x002b2dd4)?;
                    let t = true;

                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b2ddc;
                    continue;
                }
                0x002b2ddc => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3810));
                    c.g[RA][0] = sx(0x002b2dec);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b2dec)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002b2e28;
                        continue;
                    }
                    pc = 0x002b2df4;
                    continue;
                }
                0x002b2df4 => {
                    c.cycles += 13;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002b2e04);
                    c.g[A2][0] = c.g[S5][0];
                    Callee {
                        addr: 0x002a7ff8,
                        f: ee::s08::IniParser_GetString,
                    }
                    .call(c, 0x002b2e04)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A1][0] = c.g[S5][0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    c.g[RA][0] = sx(0x002b2e20);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x20));
                    call_ptr(c, 0x004166f4, 0x002b2e20)?;
                    let t = true;

                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b2e28;
                    continue;
                }
                0x002b2e28 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3490));
                    c.g[RA][0] = sx(0x002b2e38);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b2e38)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002b2e98;
                        continue;
                    }
                    pc = 0x002b2e40;
                    continue;
                }
                0x002b2e40 => {
                    c.cycles += 22;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002b2e50);
                    c.g[A2][0] = c.g[S5][0];
                    Callee {
                        addr: 0x002a7ff8,
                        f: ee::s08::IniParser_GetString,
                    }
                    .call(c, 0x002b2e50)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A1][0] = c.g[S5][0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x40));
                    c.g[A0][0] = sx((c.g[A0][0] as u32) << 5);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x44));
                    c.g[RA][0] = sx(0x002b2e78);
                    c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, 0x004166f4, 0x002b2e78)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x40));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    let t = true;
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x40), c.g[V0][0]);
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b2e98;
                    continue;
                }
                0x002b2e98 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x34a0));
                    c.g[RA][0] = sx(0x002b2ea8);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b2ea8)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002b2edc;
                        continue;
                    }
                    pc = 0x002b2eb0;
                    continue;
                }
                0x002b2eb0 => {
                    c.cycles += 11;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002b2ec0);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x898));
                    Callee {
                        addr: 0x002a80d8,
                        f: ee::s08::IniParser_GetInt,
                    }
                    .call(c, 0x002b2ec0)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x898));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = true;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x64), c.g[A0][0]);
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b2edc;
                    continue;
                }
                0x002b2edc => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x34b0));
                    c.g[RA][0] = sx(0x002b2eec);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b2eec)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002b2f20;
                        continue;
                    }
                    pc = 0x002b2ef4;
                    continue;
                }
                0x002b2ef4 => {
                    c.cycles += 11;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002b2f04);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x898));
                    Callee {
                        addr: 0x002a80d8,
                        f: ee::s08::IniParser_GetInt,
                    }
                    .call(c, 0x002b2f04)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x898));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = true;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x68), c.g[A0][0]);
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b2f20;
                    continue;
                }
                0x002b2f20 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x34c0));
                    c.g[RA][0] = sx(0x002b2f30);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b2f30)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002b2f64;
                        continue;
                    }
                    pc = 0x002b2f38;
                    continue;
                }
                0x002b2f38 => {
                    c.cycles += 11;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002b2f48);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x898));
                    Callee {
                        addr: 0x002a80d8,
                        f: ee::s08::IniParser_GetInt,
                    }
                    .call(c, 0x002b2f48)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x898));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = true;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x6c), c.g[A0][0]);
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b2f64;
                    continue;
                }
                0x002b2f64 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x34d0));
                    c.g[RA][0] = sx(0x002b2f74);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b2f74)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002b2fa8;
                        continue;
                    }
                    pc = 0x002b2f7c;
                    continue;
                }
                0x002b2f7c => {
                    c.cycles += 11;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002b2f8c);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x898));
                    Callee {
                        addr: 0x002a80d8,
                        f: ee::s08::IniParser_GetInt,
                    }
                    .call(c, 0x002b2f8c)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x898));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = true;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x70), c.g[A0][0]);
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b2fa8;
                    continue;
                }
                0x002b2fa8 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x34e0));
                    c.g[RA][0] = sx(0x002b2fb8);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b2fb8)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002b2fec;
                        continue;
                    }
                    pc = 0x002b2fc0;
                    continue;
                }
                0x002b2fc0 => {
                    c.cycles += 11;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002b2fd0);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x898));
                    Callee {
                        addr: 0x002a80d8,
                        f: ee::s08::IniParser_GetInt,
                    }
                    .call(c, 0x002b2fd0)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x898));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = true;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x74), c.g[A0][0]);
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b2fec;
                    continue;
                }
                0x002b2fec => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x34f0));
                    c.g[RA][0] = sx(0x002b2ffc);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b2ffc)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002b3030;
                        continue;
                    }
                    pc = 0x002b3004;
                    continue;
                }
                0x002b3004 => {
                    c.cycles += 11;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002b3014);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x898));
                    Callee {
                        addr: 0x002a80d8,
                        f: ee::s08::IniParser_GetInt,
                    }
                    .call(c, 0x002b3014)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x898));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = true;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x78), c.g[A0][0]);
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b3030;
                    continue;
                }
                0x002b3030 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3500));
                    c.g[RA][0] = sx(0x002b3040);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b3040)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002b3074;
                        continue;
                    }
                    pc = 0x002b3048;
                    continue;
                }
                0x002b3048 => {
                    c.cycles += 11;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002b3058);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x898));
                    Callee {
                        addr: 0x002a80d8,
                        f: ee::s08::IniParser_GetInt,
                    }
                    .call(c, 0x002b3058)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x898));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = true;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x7c), c.g[A0][0]);
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b3074;
                    continue;
                }
                0x002b3074 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3510));
                    c.g[RA][0] = sx(0x002b3084);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b3084)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002b30b8;
                        continue;
                    }
                    pc = 0x002b308c;
                    continue;
                }
                0x002b308c => {
                    c.cycles += 11;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002b309c);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x898));
                    Callee {
                        addr: 0x002a80d8,
                        f: ee::s08::IniParser_GetInt,
                    }
                    .call(c, 0x002b309c)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x898));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = true;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x80), c.g[A0][0]);
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b30b8;
                    continue;
                }
                0x002b30b8 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3520));
                    c.g[RA][0] = sx(0x002b30c8);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b30c8)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002b30fc;
                        continue;
                    }
                    pc = 0x002b30d0;
                    continue;
                }
                0x002b30d0 => {
                    c.cycles += 11;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002b30e0);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x898));
                    Callee {
                        addr: 0x002a80d8,
                        f: ee::s08::IniParser_GetInt,
                    }
                    .call(c, 0x002b30e0)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x898));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = true;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x84), c.g[A0][0]);
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b30fc;
                    continue;
                }
                0x002b30fc => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3530));
                    c.g[RA][0] = sx(0x002b310c);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b310c)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002b3140;
                        continue;
                    }
                    pc = 0x002b3114;
                    continue;
                }
                0x002b3114 => {
                    c.cycles += 11;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002b3124);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x898));
                    Callee {
                        addr: 0x002a80d8,
                        f: ee::s08::IniParser_GetInt,
                    }
                    .call(c, 0x002b3124)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x898));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = true;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x88), c.g[A0][0]);
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b3140;
                    continue;
                }
                0x002b3140 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3540));
                    c.g[RA][0] = sx(0x002b3150);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b3150)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x002b3184;
                        continue;
                    }
                    pc = 0x002b3158;
                    continue;
                }
                0x002b3158 => {
                    c.cycles += 11;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002b3168);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x898));
                    Callee {
                        addr: 0x002a80d8,
                        f: ee::s08::IniParser_GetInt,
                    }
                    .call(c, 0x002b3168)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x898));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = true;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x8c), c.g[A0][0]);
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b3184;
                    continue;
                }
                0x002b3184 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3818));
                    c.g[RA][0] = sx(0x002b3194);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b3194)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002b31c8;
                        continue;
                    }
                    pc = 0x002b319c;
                    continue;
                }
                0x002b319c => {
                    c.cycles += 11;
                    c.g[A1][0] = c.g[S1][0];
                    c.g[A0][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x002b31ac);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x89c));
                    Callee {
                        addr: 0x002a8070,
                        f: ee::s08::IniParser_GetFloat,
                    }
                    .call(c, 0x002b31ac)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x89c));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = true;
                    c.swc1(0, (c.g[V0][0] as u32).wrapping_add(0x90));
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b31c8;
                    continue;
                }
                0x002b31c8 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3550));
                    c.g[RA][0] = sx(0x002b31d8);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b31d8)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x002b320c;
                        continue;
                    }
                    pc = 0x002b31e0;
                    continue;
                }
                0x002b31e0 => {
                    c.cycles += 11;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002b31f0);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x898));
                    Callee {
                        addr: 0x002a80d8,
                        f: ee::s08::IniParser_GetInt,
                    }
                    .call(c, 0x002b31f0)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x898));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = true;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x98), c.g[A0][0]);
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b320c;
                    continue;
                }
                0x002b320c => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3820));
                    c.g[RA][0] = sx(0x002b321c);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b321c)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002b3250;
                        continue;
                    }
                    pc = 0x002b3224;
                    continue;
                }
                0x002b3224 => {
                    c.cycles += 11;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002b3234);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x898));
                    Callee {
                        addr: 0x002a80d8,
                        f: ee::s08::IniParser_GetInt,
                    }
                    .call(c, 0x002b3234)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x898));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = true;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x9c), c.g[A0][0]);
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b3250;
                    continue;
                }
                0x002b3250 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3560));
                    c.g[RA][0] = sx(0x002b3260);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b3260)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x002b3294;
                        continue;
                    }
                    pc = 0x002b3268;
                    continue;
                }
                0x002b3268 => {
                    c.cycles += 11;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002b3278);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x898));
                    Callee {
                        addr: 0x002a80d8,
                        f: ee::s08::IniParser_GetInt,
                    }
                    .call(c, 0x002b3278)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x898));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = true;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x94), c.g[A0][0]);
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b3294;
                    continue;
                }
                0x002b3294 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3828));
                    c.g[RA][0] = sx(0x002b32a4);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002b32a4)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x002b32d8;
                        continue;
                    }
                    pc = 0x002b32ac;
                    continue;
                }
                0x002b32ac => {
                    c.cycles += 11;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002b32bc);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x898));
                    Callee {
                        addr: 0x002a80d8,
                        f: ee::s08::IniParser_GetInt,
                    }
                    .call(c, 0x002b32bc)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x898));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = true;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0xa0), c.g[A0][0]);
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b32d8;
                    continue;
                }
                0x002b32d8 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3830));
                    c.g[RA][0] = sx(0x002b32e8);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x002b32e8)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A0][0] = c.g[S3][0];
                    if t {
                        pc = 0x002b3314;
                        continue;
                    }
                    pc = 0x002b32f0;
                    continue;
                }
                0x002b32f0 => {
                    c.cycles += 9;
                    c.g[A1][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x002b32fc);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x898));
                    Callee {
                        addr: 0x002a80d8,
                        f: ee::s08::IniParser_GetInt,
                    }
                    .call(c, 0x002b32fc)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x898));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    c.sw((c.g[V0][0] as u32).wrapping_add(0xa4), c.g[A0][0]);
                    pc = 0x002b3314;
                    continue;
                }
                0x002b3314 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002b331c);
                    c.g[A0][0] = c.g[S3][0];
                    Callee {
                        addr: 0x002a7f90,
                        f: ee::s08::IniParser_AtSectionEnd,
                    }
                    .call(c, 0x002b331c)?;
                    let t = c.g[V0][0] == 0u64;

                    if t {
                        if back_edge_unwinds(c, 0x002b2c48) {
                            return Ok(());
                        }
                        pc = 0x002b2c48;
                        continue;
                    }
                    pc = 0x002b3324;
                    continue;
                }
                0x002b3324 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x3e4), c.g[V0][0]);
                    pc = 0x002b3330;
                    continue;
                }
                0x002b3330 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x3e4));
                    c.g[V0][0] = ((c.g[V0][0] as i64) < 64i64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = c.g[S3][0];
                    if t {
                        pc = 0x002b3358;
                        continue;
                    }
                    pc = 0x002b3340;
                    continue;
                }
                0x002b3340 => {
                    c.cycles += 5;
                    c.g[RA][0] = sx(0x002b3348);
                    c.g[A0][0] = c.g[S3][0];
                    Callee {
                        addr: 0x002a7b08,
                        f: ee::s08::IniParser_NextSection,
                    }
                    .call(c, 0x002b3348)?;
                    c.g[S0][0] = c.g[V0][0];
                    let t = c.g[S0][0] != 0u64;
                    c.g[A0][0] = c.g[S0][0];
                    if t {
                        if back_edge_unwinds(c, 0x002b2bd0) {
                            return Ok(());
                        }
                        pc = 0x002b2bd0;
                        continue;
                    }
                    pc = 0x002b3354;
                    continue;
                }
                0x002b3354 => {
                    c.cycles += 1;
                    c.g[A0][0] = c.g[S3][0];
                    pc = 0x002b3358;
                    continue;
                }
                0x002b3358 => {
                    c.cycles += 15;
                    c.g[RA][0] = sx(0x002b3360);
                    c.g[A1][0] = 0x2;
                    Callee {
                        addr: 0x002a7890,
                        f: ee::s08::IniParser_dtor,
                    }
                    .call(c, 0x002b3360)?;
                    c.g[V0][0] = c.g[S2][0];
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x930));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x920));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x910));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x900));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x8f0));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x8e0));
                    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x8d0));
                    c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x8c0));
                    c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x8b0));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x8a0));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x940));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x002b28c0, 0x002b3394);
                    return Ok(());
                }
            }
        }
    });
}

// ---------------------------------------------------------------------------
// `PATH_PlatStopTrackSound` (0x2af838).

/// The path-map table `D_00517610` (four maps, 0x928 bytes each).
#[allow(dead_code)]
pub(crate) const MAPS: u32 = 0x0051_7610;

/// `PATH_TrackGetBeatPos(track, out)` (0x3d32b8): the beat position of a track.
pub(crate) fn track_get_beat_pos() -> Callee {
    Callee {
        addr: 0x003d_32b8,
        f: ssx3_ee::s14::f_003d32b8,
    }
}

/// `PATH_GetTrackStream(id)` (0x3d3030): the stream of a track id (`< 0`: none).
pub(crate) fn get_track_stream() -> Callee {
    Callee {
        addr: 0x003d_3030,
        f: ssx3_ee::s14::f_003d3030,
    }
}

/// `PATH_status(id, out)` (0x3d11b8): writes a status word to `out`.
pub(crate) fn path_status() -> Callee {
    Callee {
        addr: 0x003d_11b8,
        f: ssx3_ee::s14::f_003d11b8,
    }
}

/// `PATH_TrackGetBeat(track, out)` (0x3d4900): the track's beat position. A
/// negative position stores 0 to `*out` (when `out` is not null) and returns -1.
pub fn path_track_get_beat(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 8;
        let frame = Frame::open(c, 0x40);
        frame.save(c, S0, 0x30);
        c.g[S0][0] = c.g[A1][0];
        frame.save_ra(c, 0x20);
        c.g[A1][0] = c.g[SP][0];
        track_get_beat_pos().call(c, 0x003d_4918)?;
        if (c.g[V0][0] as i64) < 0 {
            c.cycles += 4;
            Addr(sp(c).wrapping_add(0x4)).sw(c, 0);
            c.g[V0][0] = u64::MAX;
            let minus_one = c.g[V0][0];
            Addr(sp(c).wrapping_add(0x10)).sw(c, minus_one);
        }
        c.cycles += 2;
        let store = c.g[S0][0] != 0;
        c.g[V0][0] = Addr(sp(c).wrapping_add(0x4)).lw(c);
        if store {
            c.cycles += 1;
            let value = c.g[V0][0];
            Addr(c.g[S0][0] as u32).sw(c, value);
        }
        c.cycles += 5;
        c.g[V0][0] = Addr(sp(c).wrapping_add(0x10)).lw(c);
        frame.restore(c, S0, 0x30);
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
}

/// `PATH_FindPlayingTrackId(track, bit)` (0x3d53b8): looks for a playing track
/// among the stream ids `(0x10000000 << k) | (0x1000000 << track) + bit` for
/// k = 1, 0. Returns the first id whose status word is non-negative, else 0.
pub fn path_find_playing_track_id(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 14;
        let frame = Frame::open(c, 0x90);
        c.g[V0][0] = 0x0100_0000;
        frame.save(c, S1, 0x70);
        frame.save(c, S2, 0x60);
        c.g[S1][0] = 1;
        frame.save(c, S3, 0x50);
        c.g[S2][0] = sx((c.g[S1][0] as u32) << ((c.g[A1][0] as u32) & 31));
        frame.save(c, S4, 0x40);
        c.g[S3][0] = sx((c.g[V0][0] as u32) << ((c.g[A0][0] as u32) & 31));
        frame.save(c, S0, 0x80);
        c.g[S4][0] = 0x1000_0000;
        frame.save_ra(c, 0x30);
        c.g[V0][0] = sx((c.g[S4][0] as u32) << ((c.g[S1][0] as u32) & 31));
        loop {
            c.cycles += 6;
            c.g[V0][0] |= c.g[S3][0];
            c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S2][0] as u32));
            c.g[A0][0] = c.g[S0][0];
            get_track_stream().call(c, 0x003d_5400)?;
            let negative = (c.g[V0][0] as i64) < 0;
            c.g[A0][0] = c.g[S0][0];
            if !negative {
                c.cycles += 5;
                c.g[A1][0] = c.g[SP][0];
                path_status().call(c, 0x003d_5410)?;
                c.g[V1][0] = Addr(sp(c)).lw(c);
                c.g[V0][0] = c.g[S0][0];
                if (c.g[V1][0] as i64) >= 0 {
                    break;
                }
            }
            c.cycles += 3;
            c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(1));
            let more = (c.g[S1][0] as i64) >= 0;
            c.g[V0][0] = sx((c.g[S4][0] as u32) << ((c.g[S1][0] as u32) & 31));
            if more {
                if event_due(c) {
                    deliver_event_here(c, 0x003d_53f0);
                }
                continue;
            }
            c.cycles += 1;
            c.g[V0][0] = 0;
            break;
        }
        c.cycles += 8;
        frame.restore(c, S1, 0x70);
        frame.restore(c, S2, 0x60);
        frame.restore(c, S3, 0x50);
        frame.restore(c, S4, 0x40);
        frame.restore(c, S0, 0x80);
        frame.restore_ra(c, 0x30);
        frame.close(c);
        Ok(())
    })
}

/// `&maps[0].id`; map stride 0x928; `loaded` at +4 of it.
#[allow(dead_code)]
pub(crate) const PATH_STOP_MAP0_ID: u32 = 0x0051_7640;

/// `D_0044F420`: the current path map (`PathMap*`).
#[allow(dead_code)]
pub(crate) const PATHS_CUR_MAP: u32 = 0x0044_f420;

/// The path-map table `D_00517610` (four maps, 0x928 bytes each).
#[allow(dead_code)]
pub(crate) const PATHS_MAPS: u32 = 0x0051_7610;

/// `int PATH_PlatInit(cb, id)` (0x002ae048): clears the 24 path slots (the
/// player, handle and bank index set to -1, the field at +0x18 to 0), starts
/// the 100 Hz client and the sync task, and stores the platform function
/// table (abort message, printf, allocator, resize, the sync task body).
pub fn path_plat_init_2(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x10);
        c.g[V1][0] = 0x004d_0000;
        c.g[V0][0] = 0x004d_0000;
        c.g[A3][0] = c.g[A0][0];
        frame.save_ra(c, 0);
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3ef8));
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x3e98));
        c.g[A2][0] = u64::MAX;
        c.g[A0][0] = 0x17;
        loop {
            c.cycles += 9;
            Addr(c.g[V1][0] as u32).sw(c, 0);
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1));
            let a2 = c.g[A2][0];
            Addr((c.g[V0][0] as u32).wrapping_add(0x8)).sw(c, a2);
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4));
            Addr((c.g[V0][0] as u32).wrapping_add(0x4)).sw(c, a2);
            Addr(c.g[V0][0] as u32).sw(c, a2);
            Addr((c.g[V0][0] as u32).wrapping_add(0x18)).sw(c, 0);
            let more = (c.g[A0][0] as i64) >= 0;
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x28));
            if more {
                if event_due(c) {
                    deliver_event_here(c, 0x002a_e070);
                }
                continue;
            }
            break;
        }
        c.cycles += 27;
        c.g[A0][0] = c.g[A1][0];
        let cb = c.g[A3][0];
        Addr(oc1547_gp_word_addr(c, 0x6a8)).sw(c, cb);
        let id = c.g[A1][0];
        Addr(oc1547_gp_word_addr(c, 0x6ac)).sw(c, id);
        call_ptr(c, 0x003b_5910, 0x002a_e0a4)?;
        c.g[A0][0] = 0x002b_0000;
        c.g[A1][0] = 0x5;
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1fe0));
        c.g[A2][0] = 0x64;
        call_ptr(c, 0x003e_57f8, 0x002a_e0b8)?;
        c.g[A2][0] = 0x003e_0000;
        c.g[A1][0] = 0x0041_0000;
        c.g[A0][0] = 0x0025_0000;
        c.g[V1][0] = 0x0025_0000;
        c.g[V0][0] = 0x002b_0000;
        c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x6070));
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x75c8));
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x2fa0));
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x26b8));
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x2000));
        frame.restore_ra(c, 0);
        let (a2, a1, a0, v1, v0) = (c.g[A2][0], c.g[A1][0], c.g[A0][0], c.g[V1][0], c.g[V0][0]);
        Addr(oc1547_gp_word_addr(c, 0x690)).sw(c, a2);
        Addr(oc1547_gp_word_addr(c, 0x694)).sw(c, a1);
        Addr(oc1547_gp_word_addr(c, 0x69c)).sw(c, a0);
        Addr(oc1547_gp_word_addr(c, 0x6a0)).sw(c, v1);
        Addr(oc1547_gp_word_addr(c, 0x6a4)).sw(c, v0);
        frame.close(c);
        Ok(())
    })
}

/// The address `gp + off` (for stores into the game's global block).
pub(crate) fn oc1547_gp_word_addr(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

/// `SongInstance* SongInstance_Create(...)` (0x002b1b98): allocates the 196-byte
/// instance and runs its constructor with the arguments passed through. The
/// byte in `t0` is sign-extended, and the ninth argument (`t3`) goes on the
/// stack.
pub fn song_instance_create_2(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 46;
        let frame = Frame::open(c, 0xa0);
        frame.save(c, S3, 0x60);
        frame.save(c, S0, 0x90);
        frame.save(c, S2, 0x70);
        frame.save(c, S4, 0x50);
        frame.save(c, S5, 0x40);
        frame.save(c, S6, 0x30);
        frame.save(c, S7, 0x20);
        frame.save(c, S1, 0x80);
        frame.save_ra(c, 0x10);
        c.g[S3][0] = c.g[A1][0];
        c.g[S0][0] = sx((c.g[T0][0] as u32) << 24);
        c.g[S2][0] = c.g[A0][0];
        c.g[S4][0] = c.g[A2][0];
        c.g[S5][0] = c.g[A3][0];
        c.g[S6][0] = c.g[T1][0];
        c.g[S7][0] = c.g[T2][0];
        c.g[S1][0] = c.g[T3][0];
        c.g[S0][0] = sx(((c.g[S0][0] as u32) as i32 >> 24) as u32);
        c.g[A1][0] = sx(0x0048_0000u32.wrapping_add(0x33e0));
        c.g[A0][0] = 0xc4;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        call_ptr(c, 0x0031_7d70, 0x002b_1bfc)?;
        // The ninth argument goes on the stack.
        let syncload = c.g[S1][0];
        Addr(frame.at(c, 0)).sw(c, syncload);
        c.g[A1][0] = c.g[S2][0];
        c.g[A2][0] = c.g[S3][0];
        c.g[A3][0] = c.g[S4][0];
        c.g[T0][0] = c.g[S5][0];
        c.g[T1][0] = c.g[S0][0];
        c.g[T2][0] = c.g[S6][0];
        c.g[T3][0] = c.g[S7][0];
        c.g[A0][0] = c.g[V0][0];
        call_ptr(c, 0x002b_1c50, 0x002b_1c24)?;
        frame.restore(c, S0, 0x90);
        frame.restore(c, S1, 0x80);
        frame.restore(c, S2, 0x70);
        frame.restore(c, S3, 0x60);
        frame.restore(c, S4, 0x50);
        frame.restore(c, S5, 0x40);
        frame.restore(c, S6, 0x30);
        frame.restore(c, S7, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

// mSongInstance

// volume change per tick (float)

// current volume (float, written every tick)

// target volume (int)

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    pub(crate) use crate::game::fe::uitemplatemap::tests::oc777_install_fakes;
    pub(crate) use crate::game::sound::bankmanager::tests::oc762_install_fakes;

    pub(crate) use crate::game::sound::soundsys::tests::oc808_install_fakes;

    use crate::difftest::fakes;
    use crate::difftest::fakes::covered;

    use crate::difftest::fakes::machine;

    use crate::difftest::fill;

    use crate::difftest::put_words;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;
    use crate::difftest::SP as STACK;
    pub(crate) use crate::game::ai::ai::tests::fake_check;

    pub(crate) use crate::game::fe::feasyncfile::tests::alloc_base_setup;

    pub(crate) use crate::game::fe::feasyncfile::tests::put_str_4 as put_str;

    pub(crate) use crate::game::fe::feasyncfile::tests::SEEDS_13;

    pub(crate) use crate::game::fe::festatetrophyroom::tests::w;

    use ssx3_ee as ee;

    // PATH_PlatRefreshStatus ---------------------------------------------

    // -----------------------------------------------------------------
    // Music player.

    // ------------------------------------------------------- world triggers

    // ----------------------------------------------------------- bank monitor

    pub(crate) const SEEDS_4: u32 = 200;

    // --------------------------------------------------------- SPCH callback

    #[test]
    fn spch_notify_part_callback_matches() {
        fake_check(
            ssx3_ee::s14::f_003db040__generated,
            spch_notify_part_callback,
            46,
            &|c, seed, r| {
                // Enter at the real entry: an unset pc takes the jump-out arm.
                c.pc = 0x003d_b040;
                c.g[ssx3_ee_rt::cpu::reg::SP][0] = (STACK - 0x100) as u64;
                c.g[A0][0] = (DATA + 0x200) as u64;
                c.g[A1][0] = DATA as u64;
                c.g[A2][0] = 0;
                c.g[A3][0] = (DATA + 0x2000) as u64;
                // A function pointer at the callback slot (0x44ff98).
                c.bus.write32(0x0044_ff98, 0x4000);
                // The instrument-class table (`.rodata 0x495ba0`).
                put_words(
                    c,
                    0x0049_5ba0,
                    &[
                        0x003d_b118,
                        0x003d_b1cc,
                        0x003d_b1cc,
                        0x003d_b118,
                        0x003d_b1cc,
                        0x003d_b1cc,
                    ],
                );
                // Bank descriptor at DATA.
                c.bus.write8(DATA + 0x6, 0);
                c.bus.write8(DATA + 0x7, 1);
                c.bus.write8(DATA + 0x2, 0);
                c.bus.write8(DATA + 0x4, if seed % 2 == 0 { 0 } else { 4 });
                c.bus.write8(DATA + 0x8, 0);
                c.bus.write16(DATA + 0xc, 0);
                c.bus.write8(DATA + 0xc, 0);
                c.bus.write8(DATA + 0xd, 0);
                c.bus.write8(DATA + 0xe, (r.next_u32() % 6) as u8);
                c.bus.write32(DATA + 0x2000, 0x1234);
            },
        );
    }

    // ------------------------------------------------------------------
    // Audio.

    #[test]
    fn music_player_load_loop_bank_matches() {
        check(
            ee::s08::f_002b43d8__generated,
            music_player_load_loop_bank,
            SEEDS_13,
            &alloc_base_setup(|c, seed, _r| {
                let this = DATA;
                let song = DATA + 0x800;
                let bankman = DATA + 0x1200;
                w(c, this, bankman);
                w(c, bankman + 0xacc, DATA + 0x1300);
                if seed & 1 == 0 {
                    w(c, this + 0x408, 0);
                } else {
                    w(c, this + 0x408, song);
                    w(c, song, DATA + 0x1000);
                    w(c, DATA + 0x1000 + 0x40, if seed & 2 == 0 { 0 } else { 1 });
                    w(c, song + 0x34, DATA + 0x2000);
                    put_str(c, DATA + 0x2000, b"bank01");
                }
                c.g[S3][0] = 0;
                c.g[A0][0] = this as u64;
            }),
        );
    }

    // ------------------------------------------------------- speech instance

    // -------------------------------------------------------- PATH platform

    crate::difftest::events::driven!(gen_oldest_bank, ee::s08::f_002ae3a8__generated);

    // -- 0x002b0290 SpeechInstance_IsStreamReady -------------------------------

    // -- 0x002b2160 SongInstance_SetVolume -------------------------------------

    crate::difftest::events::driven!(gen_path_service_queues, ee::s14::f_003d1e80__generated);

    // -- 0x003d54e8 PATH_UpdateTick42 ------------------------------------------

    // ----------------------------------------------- PATH_TrackGetQueuedCount

    /// `SpeechInstance_PlayEvent`: the event id's own bank matching or a
    /// scan over 0-8 banks (some matching), no event context or a matching
    /// one (the real `SpeechSystem_ApplyEventContext`), the real path
    /// `sprintf` over the game image, the player's vtable slots on fakes
    /// (some failing, some unwinding), and the real stream array calls over
    /// a stream slot that is empty, idle, busy or playing (the SND lock
    /// hooks on fakes, the SNDSTRM stream and its current request in test
    /// RAM).
    #[test]
    fn speech_instance_play_event_matches() {
        use crate::difftest::elf_image;
        use crate::difftest::fakes::FAKE;
        use crate::difftest::GAME_GP;
        const SYSTEM: u32 = DATA + 0x1000;
        const INSTANCES: u32 = DATA + 0x1800;
        const STREAMS: u32 = DATA + 0x3000;
        const SLOTS: u32 = DATA + 0x3100;
        const BUFFER: u32 = DATA + 0x3800;
        const INST: u32 = DATA + 0x4000;
        const BANKS: u32 = DATA + 0x5000;
        const EVENT: u32 = DATA + 0x6000;
        const STREAM: u32 = DATA + 0x7000;
        const REQUEST: u32 = DATA + 0x7400;
        const MONITOR: u32 = DATA + 0xa000;
        covered(
            ee::s08::f_002b04d8__generated,
            speech_instance_play_event,
            240,
            &|c, seed| {
                let mut r = machine(c, seed, 0x2b_04d8, 8);
                elf_image(c);
                c.pc = 0x002b_04d8;
                let w = |c: &mut Cpu, a: u32, v: u32| c.bus.write32(a, v);
                // SND_Lock / SND_Unlock through fakes.
                w(c, 0x0044_c46c, FAKE + 0x100);
                w(c, 0x0044_c470, FAKE + 0x110);
                // The speech system.
                w(c, GAME_GP + SPEECH_PLAY_SYSTEM_GP, SYSTEM);
                for i in 0..0x200 {
                    w(c, SYSTEM + 4 * i, 0);
                }
                w(c, SYSTEM, STREAMS);
                w(c, SYSTEM + 4, INSTANCES);
                for k in 0..5u32 {
                    let at = SYSTEM + SPEECH_PLAY_LANG_PREFIXES as u32 + 0x14 * k;
                    for (i, b) in b"lang0/\0".iter().enumerate() {
                        c.bus
                            .write8(at + i as u32, if i == 4 { b'0' + k as u8 } else { *b });
                    }
                }
                // The player's vtable: slot 8 (start) on a fake or on a real
                // getter returning `*(system + 0x414)` (to reach a failed,
                // negative start), slot 0x10 (stream handle) on a fake, slot
                // 0x18 (volume scale pointer) on a fake or on a real leaf
                // returning 0.
                const VT: u32 = DATA + 0x9000;
                c.bus.write16(VT + 8, 0x400);
                w(c, VT + 0xc, if seed % 2 == 0 { 0x0016_94b0 } else { FAKE });
                c.bus.write16(VT + 0x10, (r.next_u32() & 0xfc) as u16);
                w(c, VT + 0x14, FAKE + 0x10);
                c.bus.write16(VT + 0x18, (r.next_u32() & 0xfc) as u16);
                w(
                    c,
                    VT + 0x1c,
                    if seed % 4 == 1 {
                        0x0014_06c0
                    } else {
                        FAKE + 0x20
                    },
                );
                w(c, SYSTEM + SPEECH_PLAY_PLAYER_VTABLE, VT);
                w(
                    c,
                    SYSTEM + 0x414,
                    if seed % 3 == 1 {
                        0x8000_0000 | r.next_u32()
                    } else {
                        r.next_u32() & 0xffff
                    },
                );
                // The instance and its banks.
                let id = seed % 4;
                for i in 0..4 {
                    w(c, INSTANCES + 4 * i, INST);
                }
                fill(c, &mut r, INST, 0x240);
                w(c, INST, id);
                let slot = r.next_u32() % 4;
                w(c, INST + SPEECH_PLAY_STREAM, slot);
                let count = match seed / 4 % 5 {
                    0 => 0,
                    1 => 0xffff_ffff,
                    _ => 1 + r.next_u32() % 8,
                };
                w(c, INST + SPEECH_PLAY_BANK_COUNT, count);
                let names: [&[u8]; 6] = [
                    b"bank_eng",
                    b"bank_fre",
                    b"bnk_ger",
                    b"x_ita",
                    b"bank",
                    b"s_spa",
                ];
                for k in 0..8u32 {
                    let bank = BANKS + 0x80 * k;
                    w(c, INST + SPEECH_PLAY_BANKS + 4 * k, bank);
                    w(c, bank, r.next_u32() % 10);
                    let name = names[(r.next_u32() % 6) as usize];
                    for (i, b) in name.iter().chain(b"\0").enumerate() {
                        c.bus.write8(bank + 4 + i as u32, *b);
                    }
                    w(c, bank + 0x40, r.next_u32());
                }
                // The event.
                fill(c, &mut r, EVENT, 8);
                let event_id = r.next_u32() % 8;
                w(c, EVENT, event_id);
                if seed % 3 == 0 {
                    w(c, BANKS + 0x80 * event_id, event_id);
                }
                let key = r.next_u32() as u16;
                c.bus.write16(EVENT + SPEECH_PLAY_EVENT_KEY, key);
                // An event context (10 slots of 0x20 from +0x18).
                if seed % 5 != 0 {
                    let ctx = SYSTEM + 0x20 * (r.next_u32() % 10);
                    w(c, ctx + 0x18, 1);
                    w(c, ctx + 0x20, id);
                    w(c, ctx + 0x24, key as u32);
                    w(c, ctx + 0x2c, r.next_u32());
                    w(c, ctx + 0x30, r.f32(2.0));
                    w(c, ctx + 0x34, if seed % 2 == 0 { 0 } else { r.next_u32() });
                }
                // The stream array, its slot's buffer, the SNDSTRM stream.
                for i in 0..0x400 {
                    w(c, MONITOR + 4 * i, 0);
                }
                w(c, STREAMS, MONITOR);
                w(c, STREAMS + 8, SLOTS);
                for i in 0..4 {
                    w(c, SLOTS + 4 * i, if seed / 2 % 7 == 0 { 0 } else { BUFFER });
                }
                let handle = r.next_u32() % 8;
                w(c, BUFFER + 8, handle);
                c.bus.write8(0x0050_a92e, 8);
                for i in 0..8 {
                    w(c, 0x0050_a0a0 + 4 * i, STREAM);
                }
                for i in 0..0x80 {
                    w(c, STREAM + 4 * i, 0);
                }
                w(
                    c,
                    STREAM + 0x124,
                    if seed / 3 % 3 == 0 {
                        0
                    } else {
                        1 + r.next_u32() % 4
                    },
                );
                w(c, STREAM + 0x11c, REQUEST);
                c.bus.write16(STREAM + 0x18, r.next_u32() as u16);
                fill(c, &mut r, REQUEST, 0x10);
                w(c, REQUEST, 0);
                w(c, REQUEST + 0xc, (r.next_u32() & 0x7fff_ff00) | handle);
                c.bus.write8(REQUEST + 0x24, (seed / 7 % 2) as u8);
                c.g[A0][0] = sx(INST);
                c.g[A1][0] = sx(EVENT);
            },
        );
    }

    // --------------------------------- SpeechSystem_ApplyEventContext

    // -- BankMonitor_TimerKill -------------------------------------------

    // -- SpeechSystem_OnSpchEvent ----------------------------------------

    // -- 0x2b0e28 SpeechSystem_IsInstanceReady ------------------------------

    use std::sync::atomic::AtomicUsize;

    // -- SpeechSystem_SpchEventCallback -------------------------------------

    use crate::difftest::elf_image;

    use crate::difftest::SP;
    use crate::difftest::SP as TEST_SP;

    pub(crate) use crate::game::fe::feridermanager::tests::oc777_pat;
    pub(crate) use crate::game::fe::festatecharselect::tests::FX_SELF_2 as FX_SELF;

    pub(crate) use crate::game::fe::uitemplatemap::tests::oc777_gate;

    pub(crate) use crate::game::fe::uitemplatemap::tests::OC777_OBJ;

    pub(crate) use crate::game::fe::uitemplatemap::tests::OC777_UNWIND_ADDR;

    pub(crate) use crate::game::render::font::tests::FX_NAME;

    pub(crate) use crate::game::worldpainter::worldpainterman::tests::oc762_machine;

    // Fixture objects live in DATA+0x200000 and up: clear of the fake log
    // (DATA+0x100000) and of the pointers the fakes return (DATA..DATA+0x40000).
    pub(crate) const OC760_CTRL: u32 = DATA + 0x30_0000;

    pub(crate) const OC760_MAGIC: u32 = 0x4f43_3736;

    /// Forced `v0` per fake call index: `m - 3` (0 = no override; 3 = zero, 2 = -1).
    pub(crate) const OC760_RES: u32 = DATA + 0x30_0100;

    /// Forced `v0` per callee address (`OC760_MAIL + (addr & 0xffc)`), same encoding.
    pub(crate) const OC760_MAIL: u32 = DATA + 0x30_1000;

    pub(crate) const OC760_OBJ: u32 = DATA + 0x20_0000;

    pub(crate) const OC760_STR: u32 = DATA + 0x25_0000;

    pub(crate) fn oc760_mail(c: &mut Cpu, addr: u32, m: u32) {
        c.bus.write32(OC760_MAIL + (addr & 0xffc), m);
    }

    /// The fake callee: logs the call like `fakes::fake_call`, then applies the
    /// forced result (by call index, else by callee address) unless it unwound.
    pub(crate) fn oc760_fake_call(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let mail = c.bus.read32(OC760_MAIL + (addr & 0xffc));
        fakes::fake_call(c, addr);
        if c.pc == ra {
            let n = c.bus.read32(fakes::LOG_COUNT).wrapping_sub(1);
            let by_index = if n < 64 {
                c.bus.read32(OC760_RES + 4 * n)
            } else {
                0
            };
            let m = if by_index != 0 { by_index } else { mail };
            if m != 0 {
                c.g[V0][0] = sx(m.wrapping_sub(3));
            }
        }
    }

    macro_rules! oc760_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC760_CTRL) != OC760_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc760_fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc760_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc760_fakes!(
        (
            oc760_fake_14dc80,
            OC760_PREV_14DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            oc760_fake_14dd58,
            OC760_PREV_14DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            oc760_fake_14ad28,
            OC760_PREV_14AD28,
            ee::s01::OVERRIDE_0014AD28,
            ee::s01::f_0014ad28__generated,
            0x0014_ad28
        ),
        (
            oc760_fake_19cce8,
            OC760_PREV_19CCE8,
            ee::s03::OVERRIDE_0019CCE8,
            ee::s03::f_0019cce8__generated,
            0x0019_cce8
        ),
        (
            oc760_fake_19dc20,
            OC760_PREV_19DC20,
            ee::s03::OVERRIDE_0019DC20,
            ee::s03::f_0019dc20__generated,
            0x0019_dc20
        ),
        (
            oc760_fake_19cd38,
            OC760_PREV_19CD38,
            ee::s03::OVERRIDE_0019CD38,
            ee::s03::f_0019cd38__generated,
            0x0019_cd38
        ),
        (
            oc760_fake_19cbe0,
            OC760_PREV_19CBE0,
            ee::s03::OVERRIDE_0019CBE0,
            ee::s03::f_0019cbe0__generated,
            0x0019_cbe0
        ),
        (
            oc760_fake_19cc30,
            OC760_PREV_19CC30,
            ee::s03::OVERRIDE_0019CC30,
            ee::s03::f_0019cc30__generated,
            0x0019_cc30
        ),
        (
            oc760_fake_317e30,
            OC760_PREV_317E30,
            ee::s10::OVERRIDE_00317E30,
            ee::s10::f_00317e30__generated,
            0x0031_7e30
        ),
        (
            oc760_fake_317e98,
            OC760_PREV_317E98,
            ee::s10::OVERRIDE_00317E98,
            ee::s10::f_00317e98__generated,
            0x0031_7e98
        ),
        (
            oc760_fake_3e6448,
            OC760_PREV_3E6448,
            ee::s14::OVERRIDE_003E6448,
            ee::s14::f_003e6448__generated,
            0x003e_6448
        ),
        (
            oc760_fake_3e6574,
            OC760_PREV_3E6574,
            ee::s14::OVERRIDE_003E6574,
            ee::s14::f_003e6574__generated,
            0x003e_6574
        ),
        (
            oc760_fake_3e1908,
            OC760_PREV_3E1908,
            ee::s14::OVERRIDE_003E1908,
            ee::s14::f_003e1908__generated,
            0x003e_1908
        ),
        (
            oc760_fake_3e2df0,
            OC760_PREV_3E2DF0,
            ee::s14::OVERRIDE_003E2DF0,
            ee::s14::f_003e2df0__generated,
            0x003e_2df0
        ),
        (
            oc760_fake_3e2ee0,
            OC760_PREV_3E2EE0,
            ee::s14::OVERRIDE_003E2EE0,
            ee::s14::f_003e2ee0__generated,
            0x003e_2ee0
        ),
        (
            oc760_fake_3e2768,
            OC760_PREV_3E2768,
            ee::s14::OVERRIDE_003E2768,
            ee::s14::f_003e2768__generated,
            0x003e_2768
        ),
        (
            oc760_fake_417828,
            OC760_PREV_417828,
            ee::s15::OVERRIDE_00417828,
            ee::s15::f_00417828__generated,
            0x0041_7828
        ),
        (
            oc760_fake_416810,
            OC760_PREV_416810,
            ee::s15::OVERRIDE_00416810,
            ee::s15::f_00416810__generated,
            0x0041_6810
        ),
        (
            oc760_fake_416ce0,
            OC760_PREV_416CE0,
            ee::s15::OVERRIDE_00416CE0,
            ee::s15::f_00416ce0__generated,
            0x0041_6ce0
        ),
        (
            oc760_fake_2523a8,
            OC760_PREV_2523A8,
            ee::s06::OVERRIDE_002523A8,
            ee::s06::f_002523a8__generated,
            0x0025_23a8
        ),
        (
            oc760_fake_2b0348,
            OC760_PREV_2B0348,
            ee::s08::OVERRIDE_002B0348,
            ee::s08::f_002b0348__generated,
            0x002b_0348
        ),
    );

    /// Register a speech event table: with and without an existing handle,
    /// `mode` 0 and non-zero (name split at '|'), failing and succeeding table
    /// lookups, unchanged and changed banks.
    #[test]
    fn speech_instance_load_events_matches() {
        check(
            ee::s08::f_002afd40__generated,
            speech_instance_load_events,
            300,
            &|c, seed| {
                oc760_install_fakes();
                let mut r = machine(c, seed, 0x2a_fd40, 14);
                c.bus.write32(OC760_CTRL, OC760_MAGIC);
                let this = OC760_OBJ;
                let idx = seed % 3;
                c.bus.write32(this + 0xec, idx);
                let mode_zero = (seed / 3) % 2 == 0;
                c.g[A0][0] = sx(this);
                c.g[A1][0] = if mode_zero {
                    0
                } else {
                    1 + (r.next_u32() & 0xff) as u64
                };
                c.g[A2][0] = sx(OC760_STR);
                c.g[A3][0] = sx(8 + (r.next_u32() & 0xff)); // fp >= 8: SPCH_RegisterEventTable stays out
                                                            // The name: 4..12 characters, a '|' somewhere (or not).
                let len = 4 + r.next_u32() % 9;
                for i in 0..len {
                    let ch = match r.next_u32() % 5 {
                        0 => b'|',
                        1 => b'\\',
                        _ => b'a' + (r.next_u32() % 26) as u8,
                    };
                    c.bus.write8(OC760_STR + i, ch);
                }
                c.bus.write8(OC760_STR + len, 0);
                oc760_mail(c, 0x0041_6810, len + 3); // strlen
                                                     // Handles and results.
                let handle = 0x1000 + (r.next_u32() & 0xfff) * 16;
                oc760_mail(c, 0x003e_1908, handle + 3);
                let fail_path = (seed / 6) % 4 == 1;
                if fail_path {
                    c.bus.write32(OC760_RES, 3); // first table lookup: null
                    if seed % 2 == 0 {
                        c.bus.write32(OC760_RES + 8, 3); // second one too
                    }
                }
                let stack_word = r.next_u32() & 0xffff;
                let equal = seed % 2 == 0;
                let registered = if equal {
                    handle.wrapping_add(stack_word)
                } else {
                    r.next_u32()
                };
                let reg_ret = if (seed / 5) % 5 == 2 {
                    3
                } else {
                    registered.wrapping_add(3)
                };
                oc760_mail(c, 0x003e_2df0, reg_ret);
                oc760_mail(c, 0x003e_2ee0, [3, 2, 4, 5, 6][(r.next_u32() % 5) as usize]);
                oc760_mail(c, 0x003e_2768, r.next_u32() | 1);
                let slot = this + 0xcc + 8 * idx;
                c.bus.write32(slot, registered);
                // Stack words the function reads back (the callee would have written them).
                let frame = SP - 0x170;
                c.bus.write32(frame + 0xc0, stack_word);
                for i in 0..0x20 {
                    let b = if r.next_u32() % 4 == 0 {
                        b'\\'
                    } else {
                        b'a' + (r.next_u32() % 26) as u8
                    };
                    c.bus.write8(frame + 0x60 + i, b);
                }
            },
        );
    }

    pub(crate) const FX_TRACK: u32 = DATA + 0x21_1000;

    pub(crate) const FX_TABLE: u32 = DATA + 0x21_2000;

    pub(crate) const FX_VOL: u32 = DATA + 0x21_3000;

    pub(crate) const FX_CFG: u32 = DATA + 0x21_4000;

    /// `SongInstance_ctor`: the owner's gain, the gp float and the stored
    /// volume sweep every branch of the clamp chain (below 0, in range, 127
    /// and above, and the 0x7f path of the byte store); owner flag +0xa4 is 1
    /// or not (picks the music file name); the stack argument (the first
    /// load request) is 0 or 1 (skips or runs `SongInstance_Update`).
    #[test]
    fn song_instance_ctor_matches() {
        oc762_install_fakes();
        covered(
            ssx3_ee::s08::f_002b1c50__generated,
            song_instance_ctor,
            400,
            &|c, seed| {
                let mut r = oc762_machine(c, seed, 0x002b_1c50, 7);
                fill(c, &mut r, FX_SELF, 0x40);
                let idx = seed % 3;
                c.bus.write32(FX_TRACK + 0x1c, idx);
                c.bus.write32(FX_TRACK + 0x20, FX_TABLE);
                c.bus.write32(FX_TRACK + 0x38, FX_VOL);
                fill(c, &mut r, FX_TABLE, 0x20);
                let vols = [0i32, -50, 50, 100, 126, 127, 200, 1];
                let vol = vols[((seed / 3) % 8) as usize];
                c.bus.write32(FX_VOL + 4 * idx, vol as u32);
                let cfgs = [1i32, 0, -3, 2, 5, 0x1000];
                c.bus
                    .write32(FX_CFG + 0x88, cfgs[((seed / 24) % 6) as usize] as u32);
                c.bus
                    .write32(FX_CFG + 0xa4, if seed % 4 == 0 { 1 } else { 2 });
                let gains = [
                    0x3f80_0000u32,
                    0x3f00_0000,
                    0,
                    0x4020_0000,
                    0xbf80_0000,
                    0x3c23_d70a,
                ];
                c.bus
                    .write32(GAME_GP - 0x4554, gains[((seed / 7) % 6) as usize]);
                c.bus.write32(TEST_SP, if seed % 5 == 0 { 0 } else { 1 });
                c.g[A0][0] = sx(FX_SELF);
                c.g[A1][0] = sx(FX_NAME);
                c.g[A3][0] = sx(FX_CFG);
                c.g[T0][0] = sx(FX_TRACK);
            },
        );
    }

    // -- BankMonitor_KillTimersByCallback -----------------------------------

    // -- PATH_SetPaused ------------------------------------------------------

    /// `SpeechInstance_LoadSpeechInf`: ini parser fakes with scripted
    /// results (section prefix found or not, 0..4 keys, `strcasecmp` hits for
    /// BIGFILE/BASEPATH/BANK). `SpeechInstance_LoadEvents` is real: its first
    /// call (`0x3e1908`) returns 0 (so it returns 0 and the key loop ends) or
    /// unwinds. The path through a successful `LoadEvents` is not reached.
    #[test]
    fn speech_instance_load_speech_inf_matches() {
        oc777_install_fakes();
        check(
            ee::s08::f_002b0088__generated,
            speech_instance_load_speech_inf,
            96,
            &|c, seed| {
                let mut r = machine(c, seed, 0x777e, 40);
                c.pc = 0x002b_0088;
                oc777_gate(c);
                let this = OC777_OBJ;
                let stream = OC777_OBJ + 0x1400;
                c.bus.write32(this + 4, r.next_u32());
                c.bus.write32(this + 0xec, r.next_u32() % 4);
                c.bus.write32(GAME_GP + 0x6c0, r.next_u32());
                c.bus.write32(GAME_GP + 0x6c4, stream);
                c.bus.write32(stream, OC777_OBJ + 0x1500);
                oc777_pat(c, 0x002a_7c68, r.next_u32() & 1, 0);
                oc777_pat(c, 0x002a_7f90, r.next_u32() & 0x7, 0);
                oc777_pat(c, 0x0041_aa88, r.next_u32() & 0xfff, 0);
                oc777_pat(c, 0x003e_1908, 0xffff_ffff, 0);
                if seed % 5 == 0 {
                    c.bus.write32(OC777_UNWIND_ADDR, 0x003e_1908);
                }
                c.g[A0][0] = sx(this);
                c.g[A1][0] = sx(r.next_u32() % 4);
                c.g[A2][0] = sx(OC777_OBJ + 0x1600);
                c.g[A3][0] = (seed / 2 % 2) as u64;
            },
        );
    }

    pub(crate) use crate::game::sound::soundsys::tests::OC808_CTRL;
    pub(crate) use crate::game::sound::soundsys::tests::OC808_MAGIC;
    pub(crate) use crate::game::sound::soundsys::tests::OC808_OBJ;
    pub(crate) use crate::game::sound::soundsys::tests::OC808_QUEUE;
    use std::ptr::addr_of_mut;

    /// Pointer zone for the music player's embedded sub-objects.
    pub(crate) const OC808_ZONE: u32 = DATA + 0x90_0000;

    /// Script the results of fake `idx` (`value + 1` encoded, see `OC808_QUEUE`).
    pub(crate) fn oc808_script(c: &mut Cpu, idx: u32, values: &[u32]) {
        for (i, v) in values.iter().enumerate().take(63) {
            c.bus
                .write32(OC808_QUEUE + idx * 0x100 + 4 + 4 * i as u32, v + 1);
        }
    }

    /// `MusicPlayer_ctor`: with `inchrg` 0 the sound manager reference, bank
    /// manager and stream array are built (gated fakes, pointer chain from
    /// the object laid out in `OC808_ZONE`), then the INI loop runs over
    /// scripted `strcasecmp` / `AtSectionEnd` / `NextSection` results so the
    /// section, property and song-count branches vary across seeds. Every INI
    /// and allocator callee is a gated fake, unwinding on some seeds.
    #[test]
    fn music_player_ctor_matches() {
        oc808_install_fakes();
        check(
            ee::s08::f_002b28c0__generated,
            music_player_ctor,
            80,
            &|c, seed| {
                machine(c, seed, 0x808d, 60);
                c.pc = 0x002b_28c0;
                c.bus.write32(OC808_CTRL, OC808_MAGIC);
                let mut r = Rng(0x0808_d001 ^ (seed as u64) << 4);
                let inchrg = (seed % 3 != 0) as u64;
                // stream system chain: obj+0 -> a -> b, b+0x1d8 -> c
                c.bus.write32(OC808_OBJ, OC808_ZONE);
                c.bus.write32(OC808_ZONE, OC808_ZONE + 0x1000);
                c.bus
                    .write32(OC808_ZONE + 0x1000 + 0x1d8, OC808_ZONE + 0x2000);
                // GetInt results the body reads from its frame (sp - 0xb0)
                let sp = c.g[ssx3_ee_rt::cpu::reg::SP][0] as u32;
                c.bus.write32(sp - 0xb0, seed % 2);
                c.bus.write32(sp - 0xac, seed % 3);
                // scripted results
                let mut cmp = [0u32; 63];
                for (i, v) in cmp.iter_mut().enumerate() {
                    // 1 = match (strcasecmp 0), 2 = no match
                    *v = if i == 0 || r.next_u32() % 4 == 0 {
                        1
                    } else {
                        2
                    };
                }
                oc808_script(c, 19, &cmp);
                let mut end = [0u32; 63];
                for v in end.iter_mut() {
                    *v = 1 + (r.next_u32() % 3 == 0) as u32; // 1 = more, 2 = end
                }
                oc808_script(c, 10, &end);
                let mut next = [0u32; 63];
                for (i, v) in next.iter_mut().enumerate() {
                    *v = if i == 62 || r.next_u32() % 3 == 0 {
                        1
                    } else {
                        2
                    };
                }
                oc808_script(c, 14, &next);
                let mut ints = [0u32; 63];
                for v in ints.iter_mut() {
                    *v = r.next_u32() % 3;
                }
                oc808_script(c, 11, &ints);
                c.g[A0][0] = sx(OC808_OBJ);
                c.g[A1][0] = inchrg;
                c.g[A2][0] = 0x1000;
                c.g[A3][0] = 8;
                c.g[T0][0] = 0x2000;
            },
        );
    }

    /// Gate word of this module's callee fakes (their own, unique to oc1043):
    /// a fake answers only when its machine holds `OC1043_MAGIC` here.
    pub(crate) const OC1043_CTRL: u32 = DATA + 0x27_1040;

    pub(crate) const OC1043_MAGIC: u32 = 0x1043_7e57;

    /// Mailbox words the setups fill and the fakes read.
    pub(crate) const OC1043_BOX: u32 = DATA + 0x27_1100;

    pub(crate) fn oc1043_box_w(c: &mut Cpu, k: u32, v: u32) {
        c.bus.write32(OC1043_BOX + 4 * k, v);
    }

    pub(crate) fn oc1043_box_r(c: &mut Cpu, k: u32) -> u32 {
        c.bus.read32(OC1043_BOX + 4 * k)
    }

    /// A gated callee fake: with the gate off it runs whatever the slot held
    /// before; with the gate on it logs the call like `fakes::fake` (every
    /// register the caller set up), then `$post` sets results from the
    /// arguments it saw (`[a0, a1, a2, a3, t0, t1]`).
    macro_rules! oc1043_fake {
        ($name:ident, $prev:ident, $gen:path, $post:expr) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $name(c: &mut Cpu) {
                if c.bus.read32(OC1043_CTRL) != OC1043_MAGIC {
                    return fakes::fall_back(c, &$prev, $gen);
                }
                let target = c.pc;
                let ret = c.g[RA][0] as u32;
                let args = [
                    c.g[A0][0] as u32,
                    c.g[A1][0] as u32,
                    c.g[A2][0] as u32,
                    c.g[A3][0] as u32,
                    c.g[T0][0] as u32,
                    c.g[T1][0] as u32,
                ];
                fakes::fake(c, target, ret);
                if c.pc == ret {
                    let post: fn(&mut Cpu, [u32; 6]) = $post;
                    post(c, args);
                }
            }
        };
    }
    pub(crate) use oc1043_fake;

    // ----------------------------------------------------------------------
    // PATH_PlatGetTrackStatus.

    // ----------------------------------------------------------------------
    // MusicPlayer_CreateStream.

    // ----------------------------------------------------------------------
    // MusicPlayer_dtor.

    /// Gate word of this module's fakes in the machine's RAM.
    pub(crate) const OC1047_CTRL: u32 = DATA + 0x21_0200;

    pub(crate) const OC1047_MAGIC: u32 = 0x1047_c0de;

    // Each fake logs the call (`fakes::fake_call`) when the gate word is set,
    // and otherwise runs the body it replaced.
    macro_rules! oc1047_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC1047_CTRL) != OC1047_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    fakes::fake_call(c, $addr);
                }
            )*
            fn oc1047_install_fakes() {
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc1047_fakes!(
        (
            oc1047_fk_enter_critical,
            OC1047_PREV_ENTER_CRITICAL,
            ee::s13::OVERRIDE_003B58A0,
            ee::s13::f_003b58a0,
            0x003b_58a0
        ),
        (
            oc1047_fk_leave_critical,
            OC1047_PREV_LEAVE_CRITICAL,
            ee::s13::OVERRIDE_003B58D8,
            ee::s13::f_003b58d8,
            0x003b_58d8
        ),
        (
            oc1047_fk_snd_stop,
            OC1047_PREV_SND_STOP,
            ee::s13::OVERRIDE_003B89E0,
            ee::s13::f_003b89e0,
            0x003b_89e0
        ),
        (
            oc1047_fk_snd_purge,
            OC1047_PREV_SND_PURGE,
            ee::s13::OVERRIDE_003B78F8,
            ee::s13::f_003b78f8,
            0x003b_78f8
        ),
        (
            oc1047_fk_stream_playing,
            OC1047_PREV_STREAM_PLAYING,
            ee::s08::OVERRIDE_002AB028,
            ee::s08::f_002ab028,
            0x002a_b028
        ),
        (
            oc1047_fk_bank_dtor,
            OC1047_PREV_BANK_DTOR,
            ee::s08::OVERRIDE_002AF900,
            ee::s08::f_002af900,
            0x002a_f900
        ),
        (
            oc1047_fk_mem_free,
            OC1047_PREV_MEM_FREE,
            ee::s06::OVERRIDE_002523A8,
            ee::s06::f_002523a8,
            0x0025_23a8
        ),
        (
            oc1047_fk_stream_destroy,
            OC1047_PREV_STREAM_DESTROY,
            ee::s08::OVERRIDE_002AABD0,
            ee::s08::f_002aabd0,
            0x002a_abd0
        ),
        (
            oc1047_fk_builtin_delete,
            OC1047_PREV_BUILTIN_DELETE,
            ee::s10::OVERRIDE_00317E50,
            ee::s10::f_00317e50,
            0x0031_7e50
        ),
        (
            oc1047_fk_vec_delete,
            OC1047_PREV_VEC_DELETE,
            ee::s10::OVERRIDE_00317E98,
            ee::s10::f_00317e98,
            0x0031_7e98
        ),
        (
            oc1047_fk_stream_arr_dtor,
            OC1047_PREV_STREAM_ARR_DTOR,
            ee::s08::OVERRIDE_002AA648,
            ee::s08::f_002aa648,
            0x002a_a648
        ),
        (
            oc1047_fk_bank_mgr_dtor,
            OC1047_PREV_BANK_MGR_DTOR,
            ee::s07::OVERRIDE_0028BB10,
            ee::s07::f_0028bb10,
            0x0028_bb10
        ),
        (
            oc1047_fk_soundref_dtor,
            OC1047_PREV_SOUNDREF_DTOR,
            ee::s08::OVERRIDE_002ADEE8,
            ee::s08::f_002adee8,
            0x002a_dee8
        ),
        (
            oc1047_fk_load_inf,
            OC1047_PREV_LOAD_INF,
            ee::s08::OVERRIDE_002B0088,
            ee::s08::f_002b0088,
            0x002b_0088
        ),
    );

    /// Install the fakes and open the gate in this fixture's machine.
    pub(crate) fn oc1047_arm(c: &mut Cpu) {
        oc1047_install_fakes();
        c.bus.write32(OC1047_CTRL, OC1047_MAGIC);
    }

    /// `PATH_PlatStopTrackSound` (0x2af838): the hand-written port in
    /// `game::sound::bankmonitor`, checked against the generated body (the
    /// port is not in `OVERRIDES` here). Flag clear or set, all four track
    /// slots, the stop and purge paths.
    #[test]
    fn oc1047_path_plat_stop_track_sound_matches() {
        check(
            ee::s08::f_002af838__generated,
            crate::game::sound::bankmonitor::path_plat_stop_track_sound,
            300,
            &|c, seed| {
                machine(c, seed, 0x1047_01, 3);
                oc1047_arm(c);
                let i = seed % 4;
                let obj = DATA + 0x1_0000 + i * 0x100;
                c.bus.write32(0x004d_3e98 + 4 * i, obj);
                let flag = if seed % 3 == 0 {
                    0
                } else {
                    1 + (seed % 100) as u8
                };
                c.bus.write8(obj + 0x64, flag);
                c.bus.write32(obj + 0x6c, DATA + 0x2_0000);
                c.bus.write32(DATA + 0x2_0004, DATA + 0x2_1000);
                c.g[A0][0] = sx(i);
            },
        );
    }

    use crate::difftest::fakes::machine_rt;

    #[test]
    fn path_track_get_beat_matches() {
        check(
            ssx3_ee::s14::f_003d4900__generated,
            path_track_get_beat,
            300,
            &|c, seed| {
                let mut r = machine_rt(c, seed, 0x4900, 2);
                fill(c, &mut r, DATA + 0x7000, 16);
                c.g[A0][0] = sx(DATA + 0x7000);
                c.g[A1][0] = if seed % 3 == 0 { 0 } else { sx(DATA + 0x2000) };
            },
        );
    }

    #[test]
    fn path_find_playing_track_id_matches() {
        check(
            ssx3_ee::s14::f_003d53b8__generated,
            path_find_playing_track_id,
            300,
            &|c, seed| {
                machine_rt(c, seed, 0x53b8, 4);
                c.g[A0][0] = (seed % 32) as u64;
                c.g[A1][0] = ((seed / 3) % 32) as u64;
            },
        );
    }

    // `PATH_SelectMap`: zero a quarter of the time.

    // `PATH_PlatGetTrackVolume`: equal to the caller's target (`s0`) a third
    // of the time, else something else.

    // `libmpeg_ShowBits`: the start-code prefix (1) a third of the time, and
    // always from the 20th call on, so the byte loop ends.

    #[test]
    fn fe_locale_load_table_matches() {
        check(
            ee::s02::f_001959a8__generated,
            crate::game::util::locale::fe_locale_load_table,
            80,
            &|c, seed| {
                let _ = machine_rt(c, seed, 0x0019_59a8, 0);
                let this = DATA + 0x100;
                // 0x80 is a negative language index (the early return).
                let lang: u32 = [0u32, 1, 2, 3, 0x80][seed as usize % 5];
                let slot = this + 8 + 4 * lang;
                c.bus
                    .write32(slot, if seed % 3 == 0 { 0 } else { DATA + 0x2000 });
                c.g[A0][0] = sx(this);
                c.g[A1][0] = lang as u64;
            },
        );
    }

    #[test]
    fn path_plat_init_matches() {
        check(
            ee::s08::f_002ae048__generated,
            path_plat_init_2,
            100,
            &|c, seed| {
                let _ = machine_rt(c, seed, 0x002a_e048, 0);
                c.g[A0][0] = sx(DATA + 0x3000 + seed * 0x10);
                c.g[A1][0] = sx(DATA + 0x3100 + (seed % 4) * 0x100);
            },
        );
    }

    #[test]
    fn song_instance_create_matches() {
        check(
            ee::s08::f_002b1b98__generated,
            song_instance_create_2,
            100,
            &|c, seed| {
                let _ = machine_rt(c, seed, 0x002b_1b98, 0);
                elf_image(c);
                c.g[A0][0] = sx(DATA + 0x4000);
                c.g[A1][0] = sx(DATA + 0x4100);
                c.g[A2][0] = sx(DATA + 0x4200);
                c.g[A3][0] = seed as u64;
                c.g[T0][0] = (seed as u64).wrapping_mul(37);
                c.g[T1][0] = sx(DATA + 0x4300);
                c.g[T2][0] = (seed % 4) as u64;
                c.g[T3][0] = (seed % 2) as u64;
            },
        );
    }

    // Gated stand-ins for the callees of PATH_TrackPrepare: each returns its
    // mailbox word in v0 and goes back to ra. Off the gate they run the body
    // they replaced.
}
