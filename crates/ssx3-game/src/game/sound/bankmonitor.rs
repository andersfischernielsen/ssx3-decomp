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

use crate::events::deliver_event_here;
use crate::events::event_due;

pub(crate) use crate::game::fe::festateloadhint::lqsp;
pub(crate) use crate::game::fe::festateloadhint::p_3 as p_2;
pub(crate) use crate::game::fe::festateloadhint::sqsp;

use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;

use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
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

    use crate::difftest::fakes;

    use crate::difftest::fakes::machine;

    use crate::difftest::fill;

    use crate::difftest::DATA;

    use ssx3_ee as ee;

    // PATH_PlatRefreshStatus ---------------------------------------------

    // -----------------------------------------------------------------
    // Music player.

    // ------------------------------------------------------- world triggers

    // ----------------------------------------------------------- bank monitor

    pub(crate) const SEEDS_4: u32 = 200;

    // --------------------------------------------------------- SPCH callback

    // ------------------------------------------------------------------
    // Audio.

    // ------------------------------------------------------- speech instance

    // -------------------------------------------------------- PATH platform

    crate::difftest::events::driven!(gen_oldest_bank, ee::s08::f_002ae3a8__generated);

    // -- 0x002b0290 SpeechInstance_IsStreamReady -------------------------------

    // -- 0x002b2160 SongInstance_SetVolume -------------------------------------

    crate::difftest::events::driven!(gen_path_service_queues, ee::s14::f_003d1e80__generated);

    // -- 0x003d54e8 PATH_UpdateTick42 ------------------------------------------

    // ----------------------------------------------- PATH_TrackGetQueuedCount

    // --------------------------------- SpeechSystem_ApplyEventContext

    // -- BankMonitor_TimerKill -------------------------------------------

    // -- SpeechSystem_OnSpchEvent ----------------------------------------

    // -- 0x2b0e28 SpeechSystem_IsInstanceReady ------------------------------

    use std::sync::atomic::AtomicUsize;

    // -- SpeechSystem_SpchEventCallback -------------------------------------

    use crate::difftest::elf_image;

    // Fixture objects live in DATA+0x200000 and up: clear of the fake log
    // (DATA+0x100000) and of the pointers the fakes return (DATA..DATA+0x40000).

    // -- BankMonitor_KillTimersByCallback -----------------------------------

    // -- PATH_SetPaused ------------------------------------------------------

    use std::ptr::addr_of_mut;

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
