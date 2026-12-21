//! `src/world/wscriptcache.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::abi::r32;

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;
use crate::call::Callee;

use crate::call::Frame;
use crate::call::Unwound;

use crate::events::back_edge_unwinds;

pub(crate) use crate::game::camera::trigger::cameratriggerfactory::lw as lw_4;

use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;

use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (0x003a_ed40, av_audio_init, "AV_Audio_Init"),
    (0x003b_06b0, rcmp_decoder_get_chunk, "RCMP_DECODER_GetChunk"),
    (
        0x003a_cad0,
        twscript_cache_poll_load,
        "tWScriptCache_PollLoad",
    ),
    (0x003a_cbb8, twscript_cache_load, "tWScriptCache_Load"),
    (0x003b_2a68, shp_create, "SHP_Create"),
    (0x003b_3bb0, shp_get_block_size, "SHP_GetBlockSize"),
    (0x003a_e450, av_player_start, "AV_Player_Start"),
    (0x003a_e9a0, av_player_get_time_ms, "AV_Player_GetTimeMs"),
    (0x003a_f7f0, av_parse_subtitles, "AV_ParseSubtitles"),
];

// ---------------------------------------------------------------------------
// Callees (direct calls, same shard or cross-shard through the table).

pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    pub(crate) use crate::game::ai::rider::callee::MPEG2_GET_BITS;

    pub const ACTIVE_CAMERA_TRIGGER_LIST_CLEAR: Callee = Callee {
        addr: 0x0016_c628,
        f: ee::s02::f_0016c628,
    };

    pub const CAMERA_TRIGGER_STACK_CLEAR: Callee = Callee {
        addr: 0x0016_d200,
        f: ee::s02::f_0016d200,
    };

    pub const CAMERA_RESET_CHASE_CONTROLLER_SWITCHES: Callee = Callee {
        addr: 0x0015_dc18,
        f: ee::s01::f_0015dc18,
    };

    pub(crate) use crate::game::fe::festatetrophyroom::callee::SPRINTF;

    pub(crate) use crate::game::lib::libc::callee::STRLEN;

    /// `int SHP_CalcAllocSize(int w, int h, int bpp, int palBpp, int
    /// maxLevel, int extra1, int extra2)`: bytes of a whole image chain.
    pub const SHP_CALC_ALLOC_SIZE: Callee = Callee {
        addr: 0x003b_26b8,
        f: ee::s13::SHP_CalcAllocSize,
    };

    /// `int SHP_CalcPixelDataSize(int format, int w, int h, int maxLevel,
    /// int swizzled)`.
    pub const SHP_CALC_PIXEL_DATA_SIZE: Callee = Callee {
        addr: 0x003b_3a50,
        f: ee::s13::SHP_CalcPixelDataSize,
    };

    /// `int RefPack_GetSizes(const u8* src, int* packedSize)`: the unpacked
    /// size of a RefPack stream (and its packed size).
    pub const REFPACK_GET_SIZES: Callee = Callee {
        addr: 0x003b_4d00,
        f: ee::s13::RefPack_GetSizes,
    };

    /// `SHP_InitHeader`: writes an image chain in place.
    pub const SHP_INIT_HEADER: Callee = Callee {
        addr: 0x003b_27c8,
        f: ee::s13::SHP_InitHeader,
    };

    pub(crate) const AV_FIND_TOKEN: Callee = Callee {
        addr: 0x003a_f670,
        f: ee::s13::AV_FindToken,
    };

    pub(crate) const AV_PARSE_INT_FIELD: Callee = Callee {
        addr: 0x003a_f560,
        f: ee::s13::AV_ParseIntField,
    };

    pub(crate) const AV_PARSE_JUSTIFY: Callee = Callee {
        addr: 0x003a_f428,
        f: ee::s13::AV_ParseJustify,
    };

    pub(crate) const AV_SUBTITLE_SET_JUSTIFY_X: Callee = Callee {
        addr: 0x003b_03d8,
        f: ee::s13::AV_SubtitleSetJustifyX,
    };

    pub(crate) const AV_SUBTITLE_SET_JUSTIFY_Y: Callee = Callee {
        addr: 0x003b_03e0,
        f: ee::s13::AV_SubtitleSetJustifyY,
    };

    pub(crate) const AV_SUBTITLE_SET_SHAPE: Callee = Callee {
        addr: 0x003b_03e8,
        f: ee::s13::AV_SubtitleSetShape,
    };

    pub(crate) const AV_SUBTITLE_SET_COLOR0: Callee = Callee {
        addr: 0x003b_03f0,
        f: ee::s13::AV_SubtitleSetColor0,
    };

    pub(crate) const AV_SUBTITLE_SET_COLOR1: Callee = Callee {
        addr: 0x003b_03f8,
        f: ee::s13::AV_SubtitleSetColor1,
    };

    pub(crate) const AV_SUBTITLE_SET_COLOR2: Callee = Callee {
        addr: 0x003b_0400,
        f: ee::s13::AV_SubtitleSetColor2,
    };

    pub(crate) const AV_SUBTITLE_SET_COLOR3: Callee = Callee {
        addr: 0x003b_0408,
        f: ee::s13::AV_SubtitleSetColor3,
    };
}

/// `gp`-relative globals used here.
pub(crate) mod g {}

/// Addresses the generator emitted as `call_indirect` (outside the shard's
/// own direct-call set, so no readable alias is needed here).
pub(crate) mod addr {}

/// `GetHashValue32` (0x317670) and the UI object lookups, which the generator
/// emitted as cross-shard `call_indirect`s.
pub(crate) mod table_callee {}

// ---------------------------------------------------------------------------
// WScript cache.

// ---------------------------------------------------------------------------
// App / game module globals.

// ---------------------------------------------------------------------------
// WScript cache accessors.

// ---------------------------------------------------------------------------
// AV subtitle / RCMP codec.

// ---------------------------------------------------------------------------
// SONY codec frame queues.

// ---------------------------------------------------------------------------
// MPEG2 bit reader.

// ---------------------------------------------------------------------------
// SHP (image format) helpers.

// ---------------------------------------------------------------------------
// SHP swizzle address helpers.

pub(crate) const AV_PLAYER_SET_RATE: Callee = Callee {
    addr: 0x003a_e888,
    f: ee::s13::f_003ae888,
};

pub(crate) const SND_LOCK: Callee = Callee {
    addr: 0x003b_58a0,
    f: ee::s13::f_003b58a0,
};

pub(crate) const SND_UNLOCK: Callee = Callee {
    addr: 0x003b_58d8,
    f: ee::s13::f_003b58d8,
};

pub(crate) const SNDSTRM_GET_STATUS: Callee = Callee {
    addr: 0x003b_7b48,
    f: ee::s13::f_003b7b48,
};

pub(crate) const SNDSTRM_GET_REQUEST_STATUS: Callee = Callee {
    addr: 0x003b_7c40,
    f: ee::s13::f_003b7c40,
};

// ---------------------------------------------------------------------------
// AV player / audio wrappers.

/// `int AV_Player_GetTimeMs(AV_Player* this)` (0x3ae9a0): the media clock in
/// milliseconds (`accum * 1000 / tick_rate`, minus the drift offset). While
/// enabled, the sound locks are held to sample the stream status, and the
/// drift tracker folds the output-latency-corrected error back into the
/// offset, resetting it once it grows past 264 ms.
pub fn av_player_get_time_ms(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 14;
        let frame = Frame::open(c, 0x60);
        frame.save(c, S1, 0x40);
        frame.save(c, S2, 0x30);
        c.g[S1][0] = c.g[A0][0];
        frame.save_ra(c, 0x20);
        frame.save(c, S0, 0x50);
        c.g[S0][0] = Addr(c.g[S1][0] as u32).off(0x5c).lw(c);
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, 0x0042_e508, 0x003a_e9c4)?;
        call_ptr(c, 0x003e_5008, 0x003a_e9cc)?;
        // The tick rate is re-tested here; both arms fall through.
        c.g[A0][0] = c.ld((c.g[S0][0] as u32).wrapping_add(0x8));
        // Milliseconds from the 1000x-scaled accumulator.
        c.cycles += 12;
        c.g[A2][0] = Addr(c.g[S1][0] as u32).off(0x4c).lw(c);
        c.g[V1][0] = c.g[A0][0] << 5;
        c.g[A1][0] = Addr(c.g[S1][0] as u32).off(0x54).lw(c);
        c.g[V1][0] = c.g[V1][0].wrapping_sub(c.g[A0][0]);
        c.g[V1][0] = c.g[V1][0] << 2;
        c.g[V1][0] = c.g[V1][0].wrapping_add(c.g[A0][0]);
        c.g[V1][0] = c.g[V1][0] << 35;
        c.g[V1][0] = ((c.g[V1][0] as i64) >> 32) as u64;
        c.divu(0, V1, V0);
        c.g[S2][0] = c.lo[0];
        let sound_off = c.g[A1][0] == 0;
        c.g[S0][0] = sx((c.g[S2][0] as u32).wrapping_sub(c.g[A2][0] as u32));
        if !sound_off {
            c.cycles += 19;
            SND_LOCK.call(c, 0x003a_ea10)?;
            c.g[V0][0] = Addr(c.g[S1][0] as u32).lw(c);
            c.g[A1][0] = sx(frame.at(c, 0x10));
            c.g[A0][0] = Addr(c.g[V0][0] as u32).off(0xc).lw(c);
            SNDSTRM_GET_STATUS.call(c, 0x003a_ea20)?;
            c.g[A0][0] = c.lw(frame.at(c, 0x14));
            c.g[A1][0] = c.g[SP][0];
            SNDSTRM_GET_REQUEST_STATUS.call(c, 0x003a_ea2c)?;
            SND_UNLOCK.call(c, 0x003a_ea34)?;
            SND_GET_OUTPUT_LATENCY.call(c, 0x003a_ea3c)?;
            // Behind only when the stream's last position lags the sample.
            c.g[A0][0] = c.lw(frame.at(c, 0x4));
            c.g[V1][0] = Addr(c.g[S1][0] as u32).off(0x50).lw(c);
            c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_sub(c.g[V0][0] as u32));
            let behind = (c.g[V1][0] as i64) < (c.g[V0][0] as i64);
            c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[S0][0] as u32));
            if behind {
                c.cycles += 15;
                c.g[A0][0] = Addr(c.g[S1][0] as u32).off(0x58).lw(c);
                c.g[A2][0] = u64::MAX;
                let fresh = c.g[V0][0];
                Addr(c.g[S1][0] as u32).off(0x50).sw(c, fresh);
                let nonneg = (c.g[A2][0] as i64) < (c.g[A0][0] as i64);
                c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x7));
                if nonneg {
                    c.g[V0][0] = c.g[A0][0];
                }
                c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 3) as u32);
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(c.g[V0][0] as u32));
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[A1][0] as u32));
                c.g[V0][0] = sx(0u32.wrapping_sub(c.g[A0][0] as u32));
                let negative = (c.g[V0][0] as i64) < (c.g[A0][0] as i64);
                if negative {
                    c.g[V0][0] = c.g[A0][0];
                }
                let settled = (c.g[V0][0] as i64) < 265;
                let drift = c.g[A0][0];
                Addr(c.g[S1][0] as u32).off(0x58).sw(c, drift);
                if !settled {
                    c.cycles += 9;
                    let nonneg2 = (c.g[A2][0] as i64) < (c.g[A0][0] as i64);
                    c.g[V1][0] = sx((c.g[A0][0] as u32).wrapping_add(0x7));
                    if nonneg2 {
                        c.g[V1][0] = c.g[A0][0];
                    }
                    Addr(c.g[S1][0] as u32).off(0x58).sw(c, 0);
                    c.g[A0][0] = Addr(c.g[S1][0] as u32).off(0x4c).lw(c);
                    c.g[V1][0] = sx(((c.g[V1][0] as u32) as i32 >> 3) as u32);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(c.g[V1][0] as u32));
                    let offset = c.g[A0][0];
                    Addr(c.g[S1][0] as u32).off(0x4c).sw(c, offset);
                    c.g[S0][0] = sx((c.g[S2][0] as u32).wrapping_sub(c.g[A0][0] as u32));
                }
            }
        }
        c.cycles += 7;
        c.g[V0][0] = c.g[S0][0];
        frame.restore(c, S1, 0x40);
        frame.restore(c, S0, 0x50);
        frame.restore(c, S2, 0x30);
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
}

/// `void AV_SubtitleInit(AVSubtitle *self)` (0x3b0340).
pub(crate) const AV_SUBTITLE_INIT: Callee = Callee {
    addr: 0x003b_0340,
    f: ee::s13::f_003b0340,
};

/// `void AV_SubtitleSetX(AVSubtitle *self, int x)` (0x3b03a8).
pub(crate) const AV_SUBTITLE_SET_X: Callee = Callee {
    addr: 0x003b_03a8,
    f: ee::s13::f_003b03a8,
};

/// `void AV_SubtitleSetY(AVSubtitle *self, int y)` (0x3b03b0).
pub(crate) const AV_SUBTITLE_SET_Y: Callee = Callee {
    addr: 0x003b_03b0,
    f: ee::s13::f_003b03b0,
};

/// `void AV_SubtitleSetWidth(AVSubtitle *self, int width)` (0x3b03b8).
pub(crate) const AV_SUBTITLE_SET_WIDTH: Callee = Callee {
    addr: 0x003b_03b8,
    f: ee::s13::f_003b03b8,
};

/// `void AV_SubtitleSetHeight(AVSubtitle *self, int height)` (0x3b03c0).
pub(crate) const AV_SUBTITLE_SET_HEIGHT: Callee = Callee {
    addr: 0x003b_03c0,
    f: ee::s13::f_003b03c0,
};

/// `void AV_SubtitleSetStringId(AVSubtitle *self, int id)` (0x3b03c8).
pub(crate) const AV_SUBTITLE_SET_STRING_ID: Callee = Callee {
    addr: 0x003b_03c8,
    f: ee::s13::f_003b03c8,
};

/// `void AV_SubtitleSetFrame(AVSubtitle *self, int frame)` (0x3b03d0).
pub(crate) const AV_SUBTITLE_SET_FRAME: Callee = Callee {
    addr: 0x003b_03d0,
    f: ee::s13::f_003b03d0,
};

/// `void *AV_Audio_Init(AV_Audio *self, int a1, int a2)` (0x3aed40).
pub(crate) const AV_AUDIO_INIT: Callee = Callee {
    addr: 0x003a_ed40,
    f: ee::s13::f_003aed40,
};

/// `int AV_Audio_Start(AV_Audio *self)` (0x3aeef8).
pub(crate) const AV_AUDIO_START: Callee = Callee {
    addr: 0x003a_eef8,
    f: ee::s13::f_003aeef8,
};

/// `void RCMP_MakeCallbacks(...)` (0x3b0758).
pub(crate) const RCMP_MAKE_CALLBACKS: Callee = Callee {
    addr: 0x003b_0758,
    f: ee::s13::f_003b0758,
};

/// `RCMP_DECODER *RCMP_DECODER_ctor(RCMP_DECODER *self, void *key)`
/// (0x3b0430).
pub(crate) const RCMP_DECODER_CTOR: Callee = Callee {
    addr: 0x003b_0430,
    f: ee::s13::f_003b0430,
};

/// `int RCMP_DECODER_DecodeFrame(RCMP_DECODER *d, int a1)` (0x3b0600).
pub(crate) const RCMP_DECODER_DECODE_FRAME: Callee = Callee {
    addr: 0x003b_0600,
    f: ee::s13::f_003b0600,
};

/// `void StreamFile_SetPriority(int handle, int a, int b)` (0x3e0ad8).
pub(crate) const STREAM_FILE_SET_PRIORITY: Callee = Callee {
    addr: 0x003e_0ad8,
    f: ee::s14::f_003e0ad8,
};

/// `int AsyncFile_GetResult(int handle, void *out, int *size)` (0x3df9d8).
pub(crate) const ASYNC_FILE_GET_RESULT: Callee = Callee {
    addr: 0x003d_f9d8,
    f: ee::s14::f_003df9d8,
};

/// `int StreamFile_QueueFile(int h, int a, int b, int c)` (0x3e0d80).
pub(crate) const STREAM_FILE_QUEUE_FILE: Callee = Callee {
    addr: 0x003e_0d80,
    f: ee::s14::f_003e0d80,
};

/// `uint EATimer_GetTicks(void)` (0x3e4e98).
pub(crate) const EA_TIMER_GET_TICKS: Callee = Callee {
    addr: 0x003e_4e98,
    f: ee::s14::f_003e4e98,
};

/// `void RCMP_AV_MS_TIMER_Update(void *timer)` (0x42e508).
pub(crate) const RCMP_AV_MS_TIMER_UPDATE: Callee = Callee {
    addr: 0x0042_e508,
    f: ee::s15::f_0042e508,
};

/// `uint EATimer_GetTickRate(void)` (0x3e5008).
pub(crate) const EA_TIMER_GET_TICK_RATE: Callee = Callee {
    addr: 0x003e_5008,
    f: ee::s14::f_003e5008,
};

/// `int AV_Player_Start(AV_Player *this, int a1, int rate)` (0x3ae450):
/// (re)open the two stream handles, resolve the pending async reads, bring
/// up the audio object and the decoder, start the millisecond timer and set
/// the playback rate. Returns the first decoded frame number (`+0x74`).
pub fn av_player_start(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 22;
        let frame = Frame::open(c, 0x90);
        frame.save(c, S1, 0x70);
        frame.save(c, S4, 0x40);
        c.g[S1][0] = c.g[A0][0];
        frame.save(c, S5, 0x30);
        c.g[S4][0] = c.g[A1][0];
        frame.save(c, S0, 0x80);
        c.g[S5][0] = c.g[A2][0];
        frame.save(c, S2, 0x60);
        c.g[A1][0] = 0x97;
        frame.save(c, S3, 0x50);
        c.g[A2][0] = 0x33;
        frame.save_ra(c, 0x20);
        c.g[RA][0] = sx(0x003a_e48c);
        c.g[A0][0] = Addr(r32(c, S1).wrapping_add(0x34)).lw(c);
        STREAM_FILE_SET_PRIORITY.call(c, 0x003a_e48c)?;
        c.g[A0][0] = Addr(r32(c, S1).wrapping_add(0x30)).lw(c);
        c.g[A1][0] = 0x97;
        c.g[RA][0] = sx(0x003a_e49c);
        c.g[A2][0] = 0x33;
        STREAM_FILE_SET_PRIORITY.call(c, 0x003a_e49c)?;
        c.g[A0][0] = Addr(r32(c, S1).wrapping_add(0x24)).lw(c);
        if c.g[A0][0] == 0 {
            c.g[A0][0] = Addr(r32(c, S1).wrapping_add(0x2c)).lw(c);
        } else {
            c.cycles += 10;
            c.g[A2][0] = sx(sp(c).wrapping_add(0x10));
            c.g[RA][0] = sx(0x003a_e4b4);
            c.g[A1][0] = sx(r32(c, S1).wrapping_add(0x20));
            ASYNC_FILE_GET_RESULT.call(c, 0x003a_e4b4)?;
            c.g[A0][0] = Addr(r32(c, S1).wrapping_add(0x30)).lw(c);
            c.g[A3][0] = 0;
            c.g[A1][0] = Addr(r32(c, S1).wrapping_add(0x20)).lw(c);
            c.g[RA][0] = sx(0x003a_e4c8);
            c.g[A2][0] = Addr(sp(c).wrapping_add(0x10)).lw(c);
            STREAM_FILE_QUEUE_FILE.call(c, 0x003a_e4c8)?;
            c.sw(r32(c, S1).wrapping_add(0x38), c.g[V0][0]);
            c.g[A0][0] = Addr(r32(c, S1).wrapping_add(0x2c)).lw(c);
        }
        c.cycles += 2;
        if c.g[A0][0] == 0 {
            c.g[V0][0] = Addr(r32(c, S1).wrapping_add(0x14)).lw(c);
        } else {
            c.cycles += 10;
            c.g[A2][0] = sx(sp(c).wrapping_add(0x14));
            c.g[RA][0] = sx(0x003a_e4e4);
            c.g[A1][0] = sx(r32(c, S1).wrapping_add(0x28));
            ASYNC_FILE_GET_RESULT.call(c, 0x003a_e4e4)?;
            c.g[A0][0] = Addr(r32(c, S1).wrapping_add(0x34)).lw(c);
            c.g[A3][0] = 0;
            c.g[A1][0] = Addr(r32(c, S1).wrapping_add(0x28)).lw(c);
            c.g[RA][0] = sx(0x003a_e4f8);
            c.g[A2][0] = Addr(sp(c).wrapping_add(0x14)).lw(c);
            STREAM_FILE_QUEUE_FILE.call(c, 0x003a_e4f8)?;
            c.sw(r32(c, S1).wrapping_add(0x3c), c.g[V0][0]);
            c.g[V0][0] = Addr(r32(c, S1).wrapping_add(0x14)).lw(c);
        }
        c.cycles += 2;
        if c.g[V0][0] != 0 {
            c.g[V0][0] = Addr(r32(c, S1).wrapping_add(0x1c)).lw(c);
        } else {
            c.cycles += 3;
            c.g[V0][0] = Addr(r32(c, S1).wrapping_add(0x38)).lw(c);
            c.sw(r32(c, S1).wrapping_add(0x3c), c.g[V0][0]);
            c.g[V0][0] = Addr(r32(c, S1).wrapping_add(0x1c)).lw(c);
        }
        c.cycles += 2;
        if c.g[V0][0] != 0 {
            c.sw(r32(c, S1).wrapping_add(0x54), 0);
            c.cycles += 2;
            c.g[S2][0] = 0x51_0000;
            c.g[S3][0] = 0x49_0000;
        } else {
            c.cycles += 22;
            c.g[T1][0] = 0x51_0000;
            c.g[S0][0] = 0x49_0000;
            c.g[V1][0] = sx(r32(c, T1).wrapping_sub(0x6bd0));
            c.g[V0][0] = Addr(r32(c, T1).wrapping_sub(0x6bd0)).lw(c);
            c.g[T0][0] = Addr(r32(c, V1).wrapping_add(8)).lw(c);
            c.g[A0][0] = sx(r32(c, S0).wrapping_add(0x5210));
            c.g[A1][0] = 0x14;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            let alloc = r32(c, V0);
            c.g[RA][0] = sx(0x003a_e548);
            c.g[S2][0] = c.g[T1][0];
            call_ptr(c, alloc, 0x003a_e548)?;
            c.g[S3][0] = c.g[S0][0];
            c.g[A1][0] = Addr(r32(c, S1).wrapping_add(0x34)).lw(c);
            c.g[A0][0] = c.g[V0][0];
            c.g[RA][0] = sx(0x003a_e55c);
            c.g[A2][0] = Addr(r32(c, S1).wrapping_add(0x3c)).lw(c);
            AV_AUDIO_INIT.call(c, 0x003a_e55c)?;
            c.sw(r32(c, S1), c.g[V0][0]);
            c.g[V1][0] = Addr(r32(c, V0).wrapping_add(0xc)).lw(c);
            c.g[V1][0] = !(0u64 | c.g[V1][0]);
            c.g[V1][0] = sx((c.g[V1][0] as u32) >> 31);
            c.sw(r32(c, S1).wrapping_add(0x54), c.g[V1][0]);
        }
        c.cycles += 5;
        c.sw(r32(c, S1).wrapping_add(0x64), 0);
        c.g[S0][0] = sx(r32(c, S2).wrapping_sub(0x6bd0));
        c.g[V0][0] = Addr(r32(c, S2).wrapping_sub(0x6bd0)).lw(c);
        let no_heap = c.g[V0][0] == 0;
        c.g[V1][0] = 0;
        if !no_heap {
            c.cycles += 2;
            c.g[V0][0] = Addr(r32(c, S0).wrapping_add(4)).lw(c);
            c.g[V1][0] = (0u64 < c.g[V0][0]) as u64;
        }
        c.cycles += 2;
        let no_callbacks = c.g[V1][0] == 0;
        c.g[A2][0] = 0x3b_0000;
        if !no_callbacks {
            c.cycles += 19;
            c.sw(r32(c, S1).wrapping_add(0x60), c.g[S1][0]);
            c.g[A3][0] = 0x3b_0000;
            c.g[A0][0] = c.g[SP][0];
            c.g[A2][0] = sx(r32(c, A2).wrapping_sub(0x1348));
            c.g[A3][0] = sx(r32(c, A3).wrapping_sub(0x12e0));
            c.g[T0][0] = c.g[S4][0];
            c.g[RA][0] = sx(0x003a_e5c0);
            c.g[A1][0] = sx(r32(c, S1).wrapping_add(0x60));
            RCMP_MAKE_CALLBACKS.call(c, 0x003a_e5c0)?;
            c.g[T0][0] = Addr(r32(c, S0).wrapping_add(8)).lw(c);
            c.g[A0][0] = sx(r32(c, S3).wrapping_add(0x5210));
            c.g[V0][0] = Addr(r32(c, S2).wrapping_sub(0x6bd0)).lw(c);
            c.g[A1][0] = 0x1c;
            c.g[A2][0] = 0;
            let alloc = r32(c, V0);
            c.g[RA][0] = sx(0x003a_e5dc);
            c.g[A3][0] = 0;
            call_ptr(c, alloc, 0x003a_e5dc)?;
            c.g[A0][0] = c.g[V0][0];
            c.g[RA][0] = sx(0x003a_e5e8);
            c.g[A1][0] = c.g[SP][0];
            RCMP_DECODER_CTOR.call(c, 0x003a_e5e8)?;
            c.sw(r32(c, S1).wrapping_add(0x64), c.g[V0][0]);
        }
        c.cycles += 25;
        c.g[A0][0] = Addr(r32(c, S1).wrapping_add(0x64)).lw(c);
        c.g[RA][0] = sx(0x003a_e5f8);
        c.g[A1][0] = 0;
        RCMP_DECODER_DECODE_FRAME.call(c, 0x003a_e5f8)?;
        c.sw(r32(c, S1).wrapping_add(0x74), c.g[V0][0]);
        c.g[A1][0] = 0x18;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        c.g[T0][0] = Addr(r32(c, S0).wrapping_add(8)).lw(c);
        c.g[V0][0] = Addr(r32(c, S2).wrapping_sub(0x6bd0)).lw(c);
        let timer_alloc = r32(c, V0);
        c.g[RA][0] = sx(0x003a_e618);
        c.g[A0][0] = sx(r32(c, S3).wrapping_add(0x5210));
        call_ptr(c, timer_alloc, 0x003a_e618)?;
        c.g[S0][0] = c.g[V0][0];
        c.g[RA][0] = sx(0x003a_e624);
        c.sd(r32(c, S0).wrapping_add(8), 0);
        EA_TIMER_GET_TICKS.call(c, 0x003a_e624)?;
        c.g[V1][0] = 0x1000;
        c.sw(r32(c, S0), c.g[V0][0]);
        c.sw(r32(c, S0).wrapping_add(0x10), c.g[V1][0]);
        c.g[A0][0] = c.g[S0][0];
        c.g[RA][0] = sx(0x003a_e63c);
        c.sw(r32(c, S1).wrapping_add(0x5c), c.g[S0][0]);
        RCMP_AV_MS_TIMER_UPDATE.call(c, 0x003a_e63c)?;
        c.g[RA][0] = sx(0x003a_e644);
        EA_TIMER_GET_TICK_RATE.call(c, 0x003a_e644)?;
        c.g[A0][0] = c.ld(r32(c, S0).wrapping_add(8));
        // Either way the timer block ends here: the original branches to the
        // same block exit whether the tick rate came back zero or not.
        c.cycles += 14;
        c.g[A1][0] = Addr(r32(c, S1)).lw(c);
        c.g[V1][0] = c.g[A0][0] << 5;
        c.sw(r32(c, S1).wrapping_add(0x40), c.g[S5][0]);
        c.g[V1][0] = c.g[V1][0].wrapping_sub(c.g[A0][0]);
        c.sw(r32(c, S1).wrapping_add(0x50), 0);
        c.g[V1][0] = c.g[V1][0] << 2;
        c.sw(r32(c, S1).wrapping_add(0x58), 0);
        c.g[V1][0] = c.g[V1][0].wrapping_add(c.g[A0][0]);
        c.g[V1][0] = c.g[V1][0] << 35;
        c.g[V1][0] = ((c.g[V1][0] as i64) >> 32) as u64;
        c.divu(0, 3, 2);
        c.g[V1][0] = c.lo[0];
        let no_audio = c.g[A1][0] == 0;
        c.sw(r32(c, S1).wrapping_add(0x4c), c.g[V1][0]);
        if !no_audio {
            c.cycles += 2;
            c.g[RA][0] = sx(0x003a_e690);
            c.g[A0][0] = c.g[A1][0];
            AV_AUDIO_START.call(c, 0x003a_e690)?;
        }
        c.cycles += 13;
        c.g[A0][0] = c.g[S1][0];
        c.g[RA][0] = sx(0x003a_e69c);
        c.g[A1][0] = 0x1000;
        AV_PLAYER_SET_RATE.call(c, 0x003a_e69c)?;
        c.g[V0][0] = Addr(r32(c, S1).wrapping_add(0x74)).lw(c);
        frame.restore(c, S0, 0x80);
        frame.restore(c, S1, 0x70);
        frame.restore(c, S2, 0x60);
        frame.restore(c, S3, 0x50);
        frame.restore(c, S4, 0x40);
        frame.restore(c, S5, 0x30);
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
}

/// `int AV_ParseSubtitles(SubtitleList* list, const char* text, int len)`
/// (0x3af7f0): copy the 13 subtitle token spellings to the stack, count
/// the entries, allocate the record array (`0x34` bytes each), then walk
/// the text: split lines, match `FRAME`/`STRINGID`/`X`/`Y`/`WIDTH`/
/// `HEIGHT`/`JUSTIFY_X`/`JUSTIFY_Y`/`SHAPE`/`A`/`R`/`G`/`B` through the
/// jump table, parse each value with `AV_ParseIntField`/`AV_ParseJustify`
/// and store it with the matching `AV_SubtitleSet*` setter. Empty input
/// (or no token on any line) stores count 0 and returns. `pc` is read
/// from the machine so a resume after an unwound event or callee
/// re-enters at its recorded arm; there is no separate resume twin.
pub fn av_parse_subtitles(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x003af7f0 => {
                    c.cycles += 64;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x240));
                    c.g[V0][0] = 0x490000;
                    c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x230));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x220));
                    c.g[S0][0] = c.g[SP][0];
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x210));
                    c.g[S1][0] = 0u64;
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x200));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x1f0));
                    c.g[S3][0] = c.g[A0][0];
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x1e0));
                    c.g[A0][0] = 0xffffffffffffffff;
                    c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x1c0));
                    c.g[S5][0] = c.g[A1][0];
                    c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x1b0));
                    c.g[S4][0] = c.g[A2][0];
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x154), c.g[V1][0]);
                    c.g[FP][0] = 0xffffffffffffffff;
                    c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x1d0));
                    c.g[S7][0] = 0u64;
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x1a0), c.g[RA][0]);
                    c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x5340));
                    c.ldl(7, (c.g[V1][0] as u32).wrapping_add(0x7));
                    c.ldr(7, c.g[V1][0] as u32);
                    c.ldl(8, (c.g[V1][0] as u32).wrapping_add(0xf));
                    c.ldr(8, (c.g[V1][0] as u32).wrapping_add(0x8));
                    c.ldl(9, (c.g[V1][0] as u32).wrapping_add(0x17));
                    c.ldr(9, (c.g[V1][0] as u32).wrapping_add(0x10));
                    c.sdl(7, (c.g[SP][0] as u32).wrapping_add(0x7));
                    c.sdr(7, c.g[SP][0] as u32);
                    c.sdl(8, (c.g[SP][0] as u32).wrapping_add(0xf));
                    c.sdr(8, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.sdl(9, (c.g[SP][0] as u32).wrapping_add(0x17));
                    c.sdr(9, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.ldl(7, (c.g[V1][0] as u32).wrapping_add(0x1f));
                    c.ldr(7, (c.g[V1][0] as u32).wrapping_add(0x18));
                    c.ldl(8, (c.g[V1][0] as u32).wrapping_add(0x27));
                    c.ldr(8, (c.g[V1][0] as u32).wrapping_add(0x20));
                    c.ldl(9, (c.g[V1][0] as u32).wrapping_add(0x2f));
                    c.ldr(9, (c.g[V1][0] as u32).wrapping_add(0x28));
                    c.sdl(7, (c.g[SP][0] as u32).wrapping_add(0x1f));
                    c.sdr(7, (c.g[SP][0] as u32).wrapping_add(0x18));
                    c.sdl(8, (c.g[SP][0] as u32).wrapping_add(0x27));
                    c.sdr(8, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.sdl(9, (c.g[SP][0] as u32).wrapping_add(0x2f));
                    c.sdr(9, (c.g[SP][0] as u32).wrapping_add(0x28));
                    c.g[A3][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x30));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x30), c.g[A3][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x118), c.g[A0][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x11c), c.g[A0][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x120), c.g[A0][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x124), c.g[A0][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x128), c.g[A0][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x12c), c.g[A0][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x130), c.g[A0][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x134), c.g[A0][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x138), c.g[A0][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x13c), c.g[A0][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x140), c.g[A0][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x144), c.g[A0][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x148), c.g[A0][0]);
                    c.g[S2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x154));
                    pc = 0x003af8f0;
                    continue;
                }
                0x003af8f0 => {
                    c.cycles += 8;
                    c.g[A0][0] = c.lw(c.g[S0][0] as u32);
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1));
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x4));
                    call_ptr(c, 0x00416810, 0x003a_f900)?;
                    c.sw(c.g[S2][0] as u32, c.g[V0][0]);
                    c.g[V0][0] = (c.g[S1][0] < 0xdu64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x4));
                    if t {
                        if back_edge_unwinds(c, 0x003a_f8f0) {
                            return Ok(());
                        }
                        pc = 0x003af8f0;
                        continue;
                    }
                    pc = 0x003af910;
                    continue;
                }
                0x003af910 => {
                    c.cycles += 5;
                    c.g[A2][0] = 0x1;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x150), 0u64);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x14c), c.g[A2][0]);
                    let t = c.g[S4][0] == 0u64;
                    c.g[S1][0] = 0u64;
                    if t {
                        pc = 0x003af9b4;
                        continue;
                    }
                    pc = 0x003af924;
                    continue;
                }
                0x003af924 => {
                    c.cycles += 3;
                    c.g[S6][0] = 0xa;
                    c.g[S0][0] = c.g[S5][0];
                    pc = 0x003af930;
                    continue;
                }
                0x003af930 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lb(c.g[S0][0] as u32);
                    c.g[A3][0] = 0x9;
                    let t = c.g[V0][0] == c.g[A3][0];
                    c.g[S2][0] = c.g[S0][0];
                    if t {
                        pc = 0x003af950;
                        continue;
                    }
                    pc = 0x003af940;
                    continue;
                }
                0x003af940 => {
                    c.cycles += 4;
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x14c));
                    c.g[T1][0] = 0x1;

                    if c.g[T0][0] != c.g[T1][0] {
                        c.g[V0][0] = c.lb(c.g[S2][0] as u32);
                        pc = 0x003af994;
                        continue;
                    }
                    pc = 0x003af950;
                    continue;
                }
                0x003af950 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0xffffffffffffffff;
                    let t = c.g[FP][0] != c.g[V0][0];
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x14c), 0u64);
                    if t {
                        pc = 0x003af990;
                        continue;
                    }
                    pc = 0x003af95c;
                    continue;
                }
                0x003af95c => {
                    c.cycles += 13;
                    c.g[V0][0] = sx((c.g[S4][0] as u32).wrapping_sub(c.g[S1][0] as u32));
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x154));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x84), c.g[V0][0]);
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x80), c.g[S2][0]);
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x84));
                    c.g[A2][0] = c.g[SP][0];
                    c.g[T0][0] = 0xd;
                    c.g[T1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x88));
                    callee::AV_FIND_TOKEN.call(c, 0x003a_f984)?;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x88));
                    c.g[V0][0] = !(0u64 | c.g[V0][0]);
                    if c.g[V0][0] != 0 {
                        c.g[FP][0] = c.g[S7][0];
                    }
                    pc = 0x003af990;
                    continue;
                }
                0x003af990 => {
                    c.cycles += 1;
                    c.g[V0][0] = c.lb(c.g[S2][0] as u32);
                    pc = 0x003af994;
                    continue;
                }
                0x003af994 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] != c.g[S6][0];
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x003af9a8;
                        continue;
                    }
                    pc = 0x003af99c;
                    continue;
                }
                0x003af99c => {
                    c.cycles += 3;
                    c.g[V1][0] = 0x1;
                    c.g[S7][0] = sx((c.g[S7][0] as u32).wrapping_add(0x1));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x14c), c.g[V1][0]);
                    pc = 0x003af9a8;
                    continue;
                }
                0x003af9a8 => {
                    c.cycles += 3;
                    c.g[V0][0] = (c.g[S1][0] < c.g[S4][0]) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    if t {
                        if back_edge_unwinds(c, 0x003a_f930) {
                            return Ok(());
                        }
                        pc = 0x003af930;
                        continue;
                    }
                    pc = 0x003af9b4;
                    continue;
                }
                0x003af9b4 => {
                    c.cycles += 3;
                    c.g[S6][0] = 0xffffffffffffffff;
                    let t = c.g[FP][0] != c.g[S6][0];
                    c.g[T1][0] = sx((c.g[S7][0] as u32).wrapping_sub(c.g[FP][0] as u32));
                    if t {
                        pc = 0x003af9d8;
                        continue;
                    }
                    pc = 0x003af9c0;
                    continue;
                }
                0x003af9c0 => {
                    c.cycles += 3;
                    c.sw((c.g[S3][0] as u32).wrapping_add(0x4), 0u64);
                    let t = true;
                    c.sw(c.g[S3][0] as u32, 0u64);
                    if t {
                        pc = 0x003b030c;
                        continue;
                    }
                    pc = 0x003af9cc;
                    continue;
                }
                0x003af9cc => {
                    c.cycles += 3;
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1));
                    let t = true;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x14c), c.g[A0][0]);
                    if t {
                        pc = 0x003afb9c;
                        continue;
                    }
                    pc = 0x003af9d8;
                    continue;
                }
                0x003af9d8 => {
                    c.cycles += 18;
                    c.g[A1][0] = 0x34;
                    c.g[S7][0] = sx((c.g[T1][0] as u32).wrapping_sub(0x1));
                    c.g[V1][0] = 0x510000;
                    c.mult(0, 5, 23, 5);
                    c.g[A2][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x6bd0));
                    c.g[T0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = 0x490000;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_sub(0x6bd0));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x5260));
                    c.g[A2][0] = 0u64;
                    c.g[A3][0] = 0u64;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x10));
                    let t = c.g[V0][0] as u32;
                    c.g[S0][0] = sx((c.g[T1][0] as u32).wrapping_sub(0x2));
                    call_ptr(c, t, 0x003a_fa10)?;
                    c.g[S2][0] = sx((c.g[V0][0] as u32).wrapping_add(0x10));
                    c.sw(c.g[V0][0] as u32, c.g[S7][0]);
                    let t = c.g[S0][0] == c.g[S6][0];
                    c.g[S1][0] = c.g[S2][0];
                    if t {
                        pc = 0x003afa3c;
                        continue;
                    }
                    pc = 0x003afa20;
                    continue;
                }
                0x003afa20 => {
                    c.cycles += 2;
                    c.g[S6][0] = 0xffffffffffffffff;
                    pc = 0x003afa28;
                    continue;
                }
                0x003afa28 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x1));
                    AV_SUBTITLE_INIT.call(c, 0x003a_fa34)?;
                    let t = c.g[S0][0] != c.g[S6][0];
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x34));
                    if t {
                        if back_edge_unwinds(c, 0x003a_fa28) {
                            return Ok(());
                        }
                        pc = 0x003afa28;
                        continue;
                    }
                    pc = 0x003afa3c;
                    continue;
                }
                0x003afa3c => {
                    c.cycles += 5;
                    c.sw(c.g[S3][0] as u32, c.g[S2][0]);
                    c.g[S0][0] = 0u64;
                    c.sw((c.g[S3][0] as u32).wrapping_add(0x4), c.g[S7][0]);
                    let t = c.g[S4][0] == 0u64;
                    c.g[S1][0] = 0u64;
                    if t {
                        pc = 0x003afa8c;
                        continue;
                    }
                    pc = 0x003afa50;
                    continue;
                }
                0x003afa50 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lb(c.g[S5][0] as u32);
                    c.g[V0][0] = c.g[V0][0] ^ 0xa;
                    c.g[S2][0] = (c.g[V0][0] < 0x1u64) as u64;
                    let t = c.g[FP][0] == c.g[S2][0];
                    c.g[A2][0] = 0x1;
                    if t {
                        pc = 0x003afa90;
                        continue;
                    }
                    pc = 0x003afa64;
                    continue;
                }
                0x003afa64 => {
                    c.cycles += 1;
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1));
                    pc = 0x003afa68;
                    continue;
                }
                0x003afa68 => {
                    c.cycles += 3;
                    c.g[V0][0] = (c.g[S1][0] < c.g[S4][0]) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = sx((c.g[S5][0] as u32).wrapping_add(c.g[S1][0] as u32));
                    if t {
                        pc = 0x003afa8c;
                        continue;
                    }
                    pc = 0x003afa74;
                    continue;
                }
                0x003afa74 => {
                    c.cycles += 6;
                    c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = c.lb(c.g[V0][0] as u32);
                    c.g[V1][0] = c.g[V0][0] ^ 0xa;
                    if c.g[V1][0] == 0 {
                        c.g[S2][0] = c.g[A0][0];
                    }

                    if c.g[FP][0] != c.g[S2][0] {
                        c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1));
                        if back_edge_unwinds(c, 0x003a_fa68) {
                            return Ok(());
                        }
                        pc = 0x003afa68;
                        continue;
                    }
                    pc = 0x003afa8c;
                    continue;
                }
                0x003afa8c => {
                    c.cycles += 1;
                    c.g[A2][0] = 0x1;
                    pc = 0x003afa90;
                    continue;
                }
                0x003afa90 => {
                    c.cycles += 3;
                    c.g[V0][0] = (c.g[S1][0] < c.g[S4][0]) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x14c), c.g[A2][0]);
                    if t {
                        pc = 0x003afb9c;
                        continue;
                    }
                    pc = 0x003afa9c;
                    continue;
                }
                0x003afa9c => {
                    c.cycles += 1;
                    c.g[V0][0] = sx((c.g[S5][0] as u32).wrapping_add(c.g[S1][0] as u32));
                    pc = 0x003afaa0;
                    continue;
                }
                0x003afaa0 => {
                    c.cycles += 4;
                    c.g[A0][0] = 0x9;
                    c.g[V1][0] = c.lb(c.g[V0][0] as u32);
                    let t = c.g[V1][0] == c.g[A0][0];
                    c.g[S2][0] = c.g[V0][0];
                    if t {
                        pc = 0x003afac0;
                        continue;
                    }
                    pc = 0x003afab0;
                    continue;
                }
                0x003afab0 => {
                    c.cycles += 4;
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x14c));
                    c.g[V0][0] = 0x1;

                    if c.g[A3][0] != c.g[V0][0] {
                        c.g[V1][0] = c.lb(c.g[S2][0] as u32);
                        pc = 0x003afb80;
                        continue;
                    }
                    pc = 0x003afac0;
                    continue;
                }
                0x003afac0 => {
                    c.cycles += 15;
                    c.g[V0][0] = sx((c.g[S4][0] as u32).wrapping_sub(c.g[S1][0] as u32));
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x154));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x90), c.g[V0][0]);
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x8c));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x8c), c.g[S2][0]);
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                    c.g[A2][0] = c.g[SP][0];
                    c.g[T0][0] = 0xd;
                    c.g[T1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x88));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x14c), 0u64);
                    callee::AV_FIND_TOKEN.call(c, 0x003a_faec)?;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x88));
                    c.g[V0][0] = (c.g[V1][0] < 0xdu64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x490000;
                    if t {
                        pc = 0x003afb78;
                        continue;
                    }
                    pc = 0x003afafc;
                    continue;
                }
                0x003afafc => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x5380));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x003afb14 => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x118), c.g[S0][0]);
                    if t {
                        pc = 0x003afb78;
                        continue;
                    }
                    pc = 0x003afb1c;
                    continue;
                }
                0x003afb1c => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x11c), c.g[S0][0]);
                    if t {
                        pc = 0x003afb78;
                        continue;
                    }
                    pc = 0x003afb24;
                    continue;
                }
                0x003afb24 => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x134), c.g[S0][0]);
                    if t {
                        pc = 0x003afb78;
                        continue;
                    }
                    pc = 0x003afb2c;
                    continue;
                }
                0x003afb2c => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x138), c.g[S0][0]);
                    if t {
                        pc = 0x003afb78;
                        continue;
                    }
                    pc = 0x003afb34;
                    continue;
                }
                0x003afb34 => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x120), c.g[S0][0]);
                    if t {
                        pc = 0x003afb78;
                        continue;
                    }
                    pc = 0x003afb3c;
                    continue;
                }
                0x003afb3c => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x124), c.g[S0][0]);
                    if t {
                        pc = 0x003afb78;
                        continue;
                    }
                    pc = 0x003afb44;
                    continue;
                }
                0x003afb44 => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x128), c.g[S0][0]);
                    if t {
                        pc = 0x003afb78;
                        continue;
                    }
                    pc = 0x003afb4c;
                    continue;
                }
                0x003afb4c => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x12c), c.g[S0][0]);
                    if t {
                        pc = 0x003afb78;
                        continue;
                    }
                    pc = 0x003afb54;
                    continue;
                }
                0x003afb54 => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x130), c.g[S0][0]);
                    if t {
                        pc = 0x003afb78;
                        continue;
                    }
                    pc = 0x003afb5c;
                    continue;
                }
                0x003afb5c => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x13c), c.g[S0][0]);
                    if t {
                        pc = 0x003afb78;
                        continue;
                    }
                    pc = 0x003afb64;
                    continue;
                }
                0x003afb64 => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x140), c.g[S0][0]);
                    if t {
                        pc = 0x003afb78;
                        continue;
                    }
                    pc = 0x003afb6c;
                    continue;
                }
                0x003afb6c => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x144), c.g[S0][0]);
                    if t {
                        pc = 0x003afb78;
                        continue;
                    }
                    pc = 0x003afb74;
                    continue;
                }
                0x003afb74 => {
                    c.cycles += 1;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x148), c.g[S0][0]);
                    pc = 0x003afb78;
                    continue;
                }
                0x003afb78 => {
                    c.cycles += 2;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    c.g[V1][0] = c.lb(c.g[S2][0] as u32);
                    pc = 0x003afb80;
                    continue;
                }
                0x003afb80 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0xa;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[A0][0] = 0x1;
                    if t {
                        if back_edge_unwinds(c, 0x003a_f9cc) {
                            return Ok(());
                        }
                        pc = 0x003af9cc;
                        continue;
                    }
                    pc = 0x003afb8c;
                    continue;
                }
                0x003afb8c => {
                    c.cycles += 4;
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = (c.g[S1][0] < c.g[S4][0]) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = sx((c.g[S5][0] as u32).wrapping_add(c.g[S1][0] as u32));
                    if t {
                        if back_edge_unwinds(c, 0x003a_faa0) {
                            return Ok(());
                        }
                        pc = 0x003afaa0;
                        continue;
                    }
                    pc = 0x003afb9c;
                    continue;
                }
                0x003afb9c => {
                    c.cycles += 4;
                    c.g[S0][0] = 0u64;
                    c.g[V0][0] = (c.g[S1][0] < c.g[S4][0]) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[S2][0] = 0u64;
                    if t {
                        pc = 0x003b030c;
                        continue;
                    }
                    pc = 0x003afbac;
                    continue;
                }
                0x003afbac => {
                    c.cycles += 19;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x15c), 0u64);
                    c.g[S7][0] = 0xffffffffffffffff;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x160), 0u64);
                    c.g[S6][0] = 0x34;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x164), 0u64);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x168), 0u64);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x16c), 0u64);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x170), 0u64);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x174), 0u64);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x178), 0u64);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x17c), 0u64);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x180), 0u64);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x184), 0u64);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x188), 0u64);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x18c), 0u64);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x190), 0u64);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x194), 0u64);
                    c.g[V0][0] = sx((c.g[S5][0] as u32).wrapping_add(c.g[S1][0] as u32));
                    pc = 0x003afbf8;
                    continue;
                }
                0x003afbf8 => {
                    c.cycles += 4;
                    c.g[V1][0] = 0x9;
                    c.g[A0][0] = c.lb(c.g[V0][0] as u32);
                    let t = c.g[A0][0] == c.g[V1][0];
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x14c));
                    if t {
                        pc = 0x003afc14;
                        continue;
                    }
                    pc = 0x003afc08;
                    continue;
                }
                0x003afc08 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x1;
                    let t = c.g[T0][0] != c.g[V0][0];
                    c.g[V0][0] = 0xa;
                    if t {
                        pc = 0x003b01a8;
                        continue;
                    }
                    pc = 0x003afc14;
                    continue;
                }
                0x003afc14 => {
                    c.cycles += 8;
                    c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x14c));
                    c.g[V0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1));
                    if c.g[T1][0] == 0 {
                        c.g[S1][0] = c.g[V0][0];
                    }
                    c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x158), c.g[V0][0]);
                    c.g[V0][0] = (c.g[S1][0] < c.g[S4][0]) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = 0u64;
                    if t {
                        pc = 0x003afc64;
                        continue;
                    }
                    pc = 0x003afc34;
                    continue;
                }
                0x003afc34 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V1][0] = sx((c.g[S5][0] as u32).wrapping_add(c.g[S1][0] as u32));
                    if t {
                        pc = 0x003afc50;
                        continue;
                    }
                    pc = 0x003afc3c;
                    continue;
                }
                0x003afc3c => {
                    c.cycles += 1;
                    pc = 0x003afc40;
                    continue;
                }
                0x003afc40 => {
                    c.cycles += 4;
                    c.g[V0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[V0][0] = (c.g[V0][0] < c.g[S4][0]) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x003afc64;
                        continue;
                    }
                    pc = 0x003afc50;
                    continue;
                }
                0x003afc50 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lbu(c.g[V1][0] as u32);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x9));
                    c.g[V0][0] = (c.g[V0][0] < 0x2u64) as u64;

                    if c.g[V0][0] == 0u64 {
                        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                        if back_edge_unwinds(c, 0x003a_fc40) {
                            return Ok(());
                        }
                        pc = 0x003afc40;
                        continue;
                    }
                    pc = 0x003afc64;
                    continue;
                }
                0x003afc64 => {
                    c.cycles += 3;
                    c.g[FP][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    let t = c.g[FP][0] == c.g[S4][0];
                    c.g[V0][0] = sx((c.g[S5][0] as u32).wrapping_add(c.g[FP][0] as u32));
                    if t {
                        pc = 0x003afc7c;
                        continue;
                    }
                    pc = 0x003afc70;
                    continue;
                }
                0x003afc70 => {
                    c.cycles += 3;
                    c.g[V1][0] = c.lb(c.g[V0][0] as u32);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x150), c.g[V1][0]);
                    c.sb(c.g[V0][0] as u32, 0u64);
                    pc = 0x003afc7c;
                    continue;
                }
                0x003afc7c => {
                    c.cycles += 3;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x118));
                    let t = c.g[S0][0] != c.g[A0][0];
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x14c), 0u64);
                    if t {
                        pc = 0x003afce4;
                        continue;
                    }
                    pc = 0x003afc88;
                    continue;
                }
                0x003afc88 => {
                    c.cycles += 23;
                    c.g[V1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x1));
                    c.g[A3][0] = c.lw(c.g[S3][0] as u32);
                    c.g[V0][0] = ((c.g[S7][0] as i64) < (c.g[V1][0] as i64)) as u64;
                    c.g[A1][0] = sx((c.g[S4][0] as u32).wrapping_sub(c.g[S1][0] as u32));
                    if c.g[V0][0] == 0 {
                        c.g[V1][0] = 0u64;
                    }
                    c.g[A0][0] = sx((c.g[S5][0] as u32).wrapping_add(c.g[S1][0] as u32));
                    c.mult(0, 3, 3, 22);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x98), c.g[A1][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x94), c.g[A0][0]);
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x98));
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x94));
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x9c));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A3][0] as u32));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x14));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x9c), c.g[V0][0]);
                    callee::AV_PARSE_INT_FIELD.call(c, 0x003a_fcc8)?;
                    c.g[A0][0] = c.lw(c.g[S3][0] as u32);
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x194));
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x9c));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[A2][0] as u32));
                    AV_SUBTITLE_SET_FRAME.call(c, 0x003a_fcdc)?;
                    let t = true;
                    c.g[S0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x158));
                    if t {
                        pc = 0x003b0194;
                        continue;
                    }
                    pc = 0x003afce4;
                    continue;
                }
                0x003afce4 => {
                    c.cycles += 3;
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x11c));
                    let t = c.g[S0][0] != c.g[A3][0];
                    c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x120));
                    if t {
                        pc = 0x003afd4c;
                        continue;
                    }
                    pc = 0x003afcf0;
                    continue;
                }
                0x003afcf0 => {
                    c.cycles += 23;
                    c.g[V1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x1));
                    c.g[A3][0] = c.lw(c.g[S3][0] as u32);
                    c.g[V0][0] = ((c.g[S7][0] as i64) < (c.g[V1][0] as i64)) as u64;
                    c.g[A1][0] = sx((c.g[S4][0] as u32).wrapping_sub(c.g[S1][0] as u32));
                    if c.g[V0][0] == 0 {
                        c.g[V1][0] = 0u64;
                    }
                    c.g[A0][0] = sx((c.g[S5][0] as u32).wrapping_add(c.g[S1][0] as u32));
                    c.mult(0, 3, 3, 22);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0xa4), c.g[A1][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0xa0), c.g[A0][0]);
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa4));
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa8));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A3][0] as u32));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x10));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0xa8), c.g[V0][0]);
                    callee::AV_PARSE_INT_FIELD.call(c, 0x003a_fd30)?;
                    c.g[A0][0] = c.lw(c.g[S3][0] as u32);
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x190));
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xa8));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[T0][0] as u32));
                    AV_SUBTITLE_SET_STRING_ID.call(c, 0x003a_fd44)?;
                    let t = true;
                    c.g[S0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x158));
                    if t {
                        pc = 0x003b0194;
                        continue;
                    }
                    pc = 0x003afd4c;
                    continue;
                }
                0x003afd4c => {
                    c.cycles += 2;
                    let t = c.g[S0][0] != c.g[T1][0];
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x124));
                    if t {
                        pc = 0x003afdb0;
                        continue;
                    }
                    pc = 0x003afd54;
                    continue;
                }
                0x003afd54 => {
                    c.cycles += 23;
                    c.g[V1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x1));
                    c.g[A3][0] = c.lw(c.g[S3][0] as u32);
                    c.g[V0][0] = ((c.g[S7][0] as i64) < (c.g[V1][0] as i64)) as u64;
                    c.g[A1][0] = sx((c.g[S4][0] as u32).wrapping_sub(c.g[S1][0] as u32));
                    if c.g[V0][0] == 0 {
                        c.g[V1][0] = 0u64;
                    }
                    c.g[A0][0] = sx((c.g[S5][0] as u32).wrapping_add(c.g[S1][0] as u32));
                    c.mult(0, 3, 3, 22);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0xb0), c.g[A1][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0xac), c.g[A0][0]);
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0xb0));
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0xac));
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0xb4));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A3][0] as u32));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0xb4), c.g[V0][0]);
                    callee::AV_PARSE_INT_FIELD.call(c, 0x003a_fd94)?;
                    c.g[A0][0] = c.lw(c.g[S3][0] as u32);
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x18c));
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xb4));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    AV_SUBTITLE_SET_WIDTH.call(c, 0x003a_fda8)?;
                    let t = true;
                    c.g[S0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x158));
                    if t {
                        pc = 0x003b0194;
                        continue;
                    }
                    pc = 0x003afdb0;
                    continue;
                }
                0x003afdb0 => {
                    c.cycles += 2;
                    let t = c.g[S0][0] != c.g[V1][0];
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x128));
                    if t {
                        pc = 0x003afe14;
                        continue;
                    }
                    pc = 0x003afdb8;
                    continue;
                }
                0x003afdb8 => {
                    c.cycles += 23;
                    c.g[V1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x1));
                    c.g[A3][0] = c.lw(c.g[S3][0] as u32);
                    c.g[V0][0] = ((c.g[S7][0] as i64) < (c.g[V1][0] as i64)) as u64;
                    c.g[A1][0] = sx((c.g[S4][0] as u32).wrapping_sub(c.g[S1][0] as u32));
                    if c.g[V0][0] == 0 {
                        c.g[V1][0] = 0u64;
                    }
                    c.g[A0][0] = sx((c.g[S5][0] as u32).wrapping_add(c.g[S1][0] as u32));
                    c.mult(0, 3, 3, 22);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0xbc), c.g[A1][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0xb8), c.g[A0][0]);
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0xbc));
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0xb8));
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0xc0));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A3][0] as u32));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0xc0), c.g[V0][0]);
                    callee::AV_PARSE_INT_FIELD.call(c, 0x003a_fdf8)?;
                    c.g[A0][0] = c.lw(c.g[S3][0] as u32);
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x188));
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xc0));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[A2][0] as u32));
                    AV_SUBTITLE_SET_HEIGHT.call(c, 0x003a_fe0c)?;
                    let t = true;
                    c.g[S0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x158));
                    if t {
                        pc = 0x003b0194;
                        continue;
                    }
                    pc = 0x003afe14;
                    continue;
                }
                0x003afe14 => {
                    c.cycles += 2;
                    let t = c.g[S0][0] != c.g[A3][0];
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x12c));
                    if t {
                        pc = 0x003afe78;
                        continue;
                    }
                    pc = 0x003afe1c;
                    continue;
                }
                0x003afe1c => {
                    c.cycles += 5;
                    c.g[A0][0] = sx((c.g[S5][0] as u32).wrapping_add(c.g[S1][0] as u32));
                    c.g[A1][0] = sx((c.g[S4][0] as u32).wrapping_sub(c.g[S1][0] as u32));
                    callee::AV_PARSE_JUSTIFY.call(c, 0x003a_fe28)?;
                    let t = c.g[V0][0] == c.g[S7][0];
                    c.g[A1][0] = c.g[V0][0];
                    if t {
                        pc = 0x003afe48;
                        continue;
                    }
                    pc = 0x003afe30;
                    continue;
                }
                0x003afe30 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.lw(c.g[S3][0] as u32);
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x184));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[T0][0] as u32));
                    callee::AV_SUBTITLE_SET_JUSTIFY_X.call(c, 0x003a_fe40)?;
                    let t = true;
                    c.g[S0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x158));
                    if t {
                        pc = 0x003b0194;
                        continue;
                    }
                    pc = 0x003afe48;
                    continue;
                }
                0x003afe48 => {
                    c.cycles += 12;
                    c.g[V0][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x1));
                    c.g[A1][0] = c.lw(c.g[S3][0] as u32);
                    c.g[V1][0] = ((c.g[S7][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x180));
                    if c.g[V1][0] == 0 {
                        c.g[V0][0] = 0u64;
                    }
                    c.mult(0, 3, 2, 22);
                    c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[T1][0] as u32));
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A1][0] as u32));
                    c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x18));
                    callee::AV_SUBTITLE_SET_JUSTIFY_X.call(c, 0x003a_fe70)?;
                    let t = true;
                    c.g[S0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x158));
                    if t {
                        pc = 0x003b0194;
                        continue;
                    }
                    pc = 0x003afe78;
                    continue;
                }
                0x003afe78 => {
                    c.cycles += 2;
                    let t = c.g[S0][0] != c.g[A0][0];
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x130));
                    if t {
                        pc = 0x003afedc;
                        continue;
                    }
                    pc = 0x003afe80;
                    continue;
                }
                0x003afe80 => {
                    c.cycles += 5;
                    c.g[A0][0] = sx((c.g[S5][0] as u32).wrapping_add(c.g[S1][0] as u32));
                    c.g[A1][0] = sx((c.g[S4][0] as u32).wrapping_sub(c.g[S1][0] as u32));
                    callee::AV_PARSE_JUSTIFY.call(c, 0x003a_fe8c)?;
                    let t = c.g[V0][0] == c.g[S7][0];
                    c.g[A1][0] = c.g[V0][0];
                    if t {
                        pc = 0x003afeac;
                        continue;
                    }
                    pc = 0x003afe94;
                    continue;
                }
                0x003afe94 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.lw(c.g[S3][0] as u32);
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x17c));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[A2][0] as u32));
                    callee::AV_SUBTITLE_SET_JUSTIFY_Y.call(c, 0x003a_fea4)?;
                    let t = true;
                    c.g[S0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x158));
                    if t {
                        pc = 0x003b0194;
                        continue;
                    }
                    pc = 0x003afeac;
                    continue;
                }
                0x003afeac => {
                    c.cycles += 12;
                    c.g[V0][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x1));
                    c.g[A1][0] = c.lw(c.g[S3][0] as u32);
                    c.g[V1][0] = ((c.g[S7][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x178));
                    if c.g[V1][0] == 0 {
                        c.g[V0][0] = 0u64;
                    }
                    c.mult(0, 3, 2, 22);
                    c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A3][0] as u32));
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A1][0] as u32));
                    c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x1c));
                    callee::AV_SUBTITLE_SET_JUSTIFY_Y.call(c, 0x003a_fed4)?;
                    let t = true;
                    c.g[S0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x158));
                    if t {
                        pc = 0x003b0194;
                        continue;
                    }
                    pc = 0x003afedc;
                    continue;
                }
                0x003afedc => {
                    c.cycles += 2;
                    let t = c.g[S0][0] != c.g[A0][0];
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x134));
                    if t {
                        pc = 0x003aff40;
                        continue;
                    }
                    pc = 0x003afee4;
                    continue;
                }
                0x003afee4 => {
                    c.cycles += 23;
                    c.g[V1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x1));
                    c.g[A3][0] = c.lw(c.g[S3][0] as u32);
                    c.g[V0][0] = ((c.g[S7][0] as i64) < (c.g[V1][0] as i64)) as u64;
                    c.g[A1][0] = sx((c.g[S4][0] as u32).wrapping_sub(c.g[S1][0] as u32));
                    if c.g[V0][0] == 0 {
                        c.g[V1][0] = 0u64;
                    }
                    c.g[A0][0] = sx((c.g[S5][0] as u32).wrapping_add(c.g[S1][0] as u32));
                    c.mult(0, 3, 3, 22);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0xc8), c.g[A1][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0xc4), c.g[A0][0]);
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0xc8));
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0xc4));
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0xcc));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A3][0] as u32));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x20));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0xcc), c.g[V0][0]);
                    callee::AV_PARSE_INT_FIELD.call(c, 0x003a_ff24)?;
                    c.g[A0][0] = c.lw(c.g[S3][0] as u32);
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x174));
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xcc));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[A2][0] as u32));
                    callee::AV_SUBTITLE_SET_SHAPE.call(c, 0x003a_ff38)?;
                    let t = true;
                    c.g[S0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x158));
                    if t {
                        pc = 0x003b0194;
                        continue;
                    }
                    pc = 0x003aff40;
                    continue;
                }
                0x003aff40 => {
                    c.cycles += 2;
                    let t = c.g[S0][0] != c.g[A3][0];
                    c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x138));
                    if t {
                        pc = 0x003affa4;
                        continue;
                    }
                    pc = 0x003aff48;
                    continue;
                }
                0x003aff48 => {
                    c.cycles += 23;
                    c.g[V1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x1));
                    c.g[A3][0] = c.lw(c.g[S3][0] as u32);
                    c.g[V0][0] = ((c.g[S7][0] as i64) < (c.g[V1][0] as i64)) as u64;
                    c.g[A1][0] = sx((c.g[S4][0] as u32).wrapping_sub(c.g[S1][0] as u32));
                    if c.g[V0][0] == 0 {
                        c.g[V1][0] = 0u64;
                    }
                    c.g[A0][0] = sx((c.g[S5][0] as u32).wrapping_add(c.g[S1][0] as u32));
                    c.mult(0, 3, 3, 22);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0xd4), c.g[A1][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0xd0), c.g[A0][0]);
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0xd4));
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0xd0));
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0xd8));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A3][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0xd8), c.g[V0][0]);
                    callee::AV_PARSE_INT_FIELD.call(c, 0x003a_ff88)?;
                    c.g[A0][0] = c.lw(c.g[S3][0] as u32);
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x170));
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xd8));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[T0][0] as u32));
                    AV_SUBTITLE_SET_X.call(c, 0x003a_ff9c)?;
                    let t = true;
                    c.g[S0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x158));
                    if t {
                        pc = 0x003b0194;
                        continue;
                    }
                    pc = 0x003affa4;
                    continue;
                }
                0x003affa4 => {
                    c.cycles += 2;
                    let t = c.g[S0][0] != c.g[T1][0];
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x13c));
                    if t {
                        pc = 0x003b0008;
                        continue;
                    }
                    pc = 0x003affac;
                    continue;
                }
                0x003affac => {
                    c.cycles += 23;
                    c.g[V1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x1));
                    c.g[A3][0] = c.lw(c.g[S3][0] as u32);
                    c.g[V0][0] = ((c.g[S7][0] as i64) < (c.g[V1][0] as i64)) as u64;
                    c.g[A1][0] = sx((c.g[S4][0] as u32).wrapping_sub(c.g[S1][0] as u32));
                    if c.g[V0][0] == 0 {
                        c.g[V1][0] = 0u64;
                    }
                    c.g[A0][0] = sx((c.g[S5][0] as u32).wrapping_add(c.g[S1][0] as u32));
                    c.mult(0, 3, 3, 22);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0xe0), c.g[A1][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0xdc), c.g[A0][0]);
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0xe0));
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0xdc));
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0xe4));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A3][0] as u32));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0xe4), c.g[V0][0]);
                    callee::AV_PARSE_INT_FIELD.call(c, 0x003a_ffec)?;
                    c.g[A0][0] = c.lw(c.g[S3][0] as u32);
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x16c));
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xe4));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    AV_SUBTITLE_SET_Y.call(c, 0x003b_0000)?;
                    let t = true;
                    c.g[S0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x158));
                    if t {
                        pc = 0x003b0194;
                        continue;
                    }
                    pc = 0x003b0008;
                    continue;
                }
                0x003b0008 => {
                    c.cycles += 2;
                    let t = c.g[S0][0] != c.g[V1][0];
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x140));
                    if t {
                        pc = 0x003b006c;
                        continue;
                    }
                    pc = 0x003b0010;
                    continue;
                }
                0x003b0010 => {
                    c.cycles += 23;
                    c.g[V1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x1));
                    c.g[A3][0] = c.lw(c.g[S3][0] as u32);
                    c.g[V0][0] = ((c.g[S7][0] as i64) < (c.g[V1][0] as i64)) as u64;
                    c.g[A1][0] = sx((c.g[S4][0] as u32).wrapping_sub(c.g[S1][0] as u32));
                    if c.g[V0][0] == 0 {
                        c.g[V1][0] = 0u64;
                    }
                    c.g[A0][0] = sx((c.g[S5][0] as u32).wrapping_add(c.g[S1][0] as u32));
                    c.mult(0, 3, 3, 22);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0xec), c.g[A1][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0xe8), c.g[A0][0]);
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0xec));
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0xe8));
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0xf0));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A3][0] as u32));
                    c.g[V0][0] = c.lbu((c.g[V1][0] as u32).wrapping_add(0x24));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0xf0), c.g[V0][0]);
                    callee::AV_PARSE_INT_FIELD.call(c, 0x003b_0050)?;
                    c.g[A0][0] = c.lw(c.g[S3][0] as u32);
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x168));
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xf0));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[A2][0] as u32));
                    callee::AV_SUBTITLE_SET_COLOR0.call(c, 0x003b_0064)?;
                    let t = true;
                    c.g[S0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x158));
                    if t {
                        pc = 0x003b0194;
                        continue;
                    }
                    pc = 0x003b006c;
                    continue;
                }
                0x003b006c => {
                    c.cycles += 2;
                    let t = c.g[S0][0] != c.g[A3][0];
                    c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x144));
                    if t {
                        pc = 0x003b00d0;
                        continue;
                    }
                    pc = 0x003b0074;
                    continue;
                }
                0x003b0074 => {
                    c.cycles += 23;
                    c.g[V1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x1));
                    c.g[A3][0] = c.lw(c.g[S3][0] as u32);
                    c.g[V0][0] = ((c.g[S7][0] as i64) < (c.g[V1][0] as i64)) as u64;
                    c.g[A1][0] = sx((c.g[S4][0] as u32).wrapping_sub(c.g[S1][0] as u32));
                    if c.g[V0][0] == 0 {
                        c.g[V1][0] = 0u64;
                    }
                    c.g[A0][0] = sx((c.g[S5][0] as u32).wrapping_add(c.g[S1][0] as u32));
                    c.mult(0, 3, 3, 22);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0xf8), c.g[A1][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0xf4), c.g[A0][0]);
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0xf8));
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0xf4));
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0xfc));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A3][0] as u32));
                    c.g[V0][0] = c.lbu((c.g[V1][0] as u32).wrapping_add(0x25));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0xfc), c.g[V0][0]);
                    callee::AV_PARSE_INT_FIELD.call(c, 0x003b_00b4)?;
                    c.g[A0][0] = c.lw(c.g[S3][0] as u32);
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x164));
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xfc));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[T0][0] as u32));
                    callee::AV_SUBTITLE_SET_COLOR1.call(c, 0x003b_00c8)?;
                    let t = true;
                    c.g[S0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x158));
                    if t {
                        pc = 0x003b0194;
                        continue;
                    }
                    pc = 0x003b00d0;
                    continue;
                }
                0x003b00d0 => {
                    c.cycles += 2;
                    let t = c.g[S0][0] != c.g[T1][0];
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x148));
                    if t {
                        pc = 0x003b0134;
                        continue;
                    }
                    pc = 0x003b00d8;
                    continue;
                }
                0x003b00d8 => {
                    c.cycles += 23;
                    c.g[V1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x1));
                    c.g[A3][0] = c.lw(c.g[S3][0] as u32);
                    c.g[V0][0] = ((c.g[S7][0] as i64) < (c.g[V1][0] as i64)) as u64;
                    c.g[A1][0] = sx((c.g[S4][0] as u32).wrapping_sub(c.g[S1][0] as u32));
                    if c.g[V0][0] == 0 {
                        c.g[V1][0] = 0u64;
                    }
                    c.g[A0][0] = sx((c.g[S5][0] as u32).wrapping_add(c.g[S1][0] as u32));
                    c.mult(0, 3, 3, 22);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x104), c.g[A1][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x100), c.g[A0][0]);
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x104));
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x100));
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x108));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A3][0] as u32));
                    c.g[V0][0] = c.lbu((c.g[V1][0] as u32).wrapping_add(0x26));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x108), c.g[V0][0]);
                    callee::AV_PARSE_INT_FIELD.call(c, 0x003b_0118)?;
                    c.g[A0][0] = c.lw(c.g[S3][0] as u32);
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x160));
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x108));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    callee::AV_SUBTITLE_SET_COLOR2.call(c, 0x003b_012c)?;
                    let t = true;
                    c.g[S0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x158));
                    if t {
                        pc = 0x003b0194;
                        continue;
                    }
                    pc = 0x003b0134;
                    continue;
                }
                0x003b0134 => {
                    c.cycles += 2;
                    let t = c.g[S0][0] != c.g[V1][0];
                    c.g[S0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x158));
                    if t {
                        pc = 0x003b0194;
                        continue;
                    }
                    pc = 0x003b013c;
                    continue;
                }
                0x003b013c => {
                    c.cycles += 22;
                    c.g[V1][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x1));
                    c.g[A3][0] = c.lw(c.g[S3][0] as u32);
                    c.g[V0][0] = ((c.g[S7][0] as i64) < (c.g[V1][0] as i64)) as u64;
                    c.g[A1][0] = sx((c.g[S4][0] as u32).wrapping_sub(c.g[S1][0] as u32));
                    if c.g[V0][0] == 0 {
                        c.g[V1][0] = 0u64;
                    }
                    c.g[A0][0] = sx((c.g[S5][0] as u32).wrapping_add(c.g[S1][0] as u32));
                    c.mult(0, 3, 3, 22);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x110), c.g[A1][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x10c), c.g[A0][0]);
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x110));
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10c));
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x114));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A3][0] as u32));
                    c.g[V0][0] = c.lbu((c.g[V1][0] as u32).wrapping_add(0x27));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x114), c.g[V0][0]);
                    callee::AV_PARSE_INT_FIELD.call(c, 0x003b_017c)?;
                    c.g[A0][0] = c.lw(c.g[S3][0] as u32);
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x15c));
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x114));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[A2][0] as u32));
                    callee::AV_SUBTITLE_SET_COLOR3.call(c, 0x003b_0190)?;
                    c.g[S0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x158));
                    pc = 0x003b0194;
                    continue;
                }
                0x003b0194 => {
                    c.cycles += 2;
                    let t = c.g[FP][0] == c.g[S4][0];
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x150));
                    if t {
                        pc = 0x003b0300;
                        continue;
                    }
                    pc = 0x003b019c;
                    continue;
                }
                0x003b019c => {
                    c.cycles += 3;
                    c.g[V0][0] = sx((c.g[S5][0] as u32).wrapping_add(c.g[FP][0] as u32));
                    let t = true;
                    c.sb(c.g[V0][0] as u32, c.g[A3][0]);
                    if t {
                        pc = 0x003b0300;
                        continue;
                    }
                    pc = 0x003b01a8;
                    continue;
                }
                0x003b01a8 => {
                    c.cycles += 2;
                    let t = c.g[A0][0] != c.g[V0][0];
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x003b0300;
                        continue;
                    }
                    pc = 0x003b01b0;
                    continue;
                }
                0x003b01b0 => {
                    c.cycles += 84;
                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x4));
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x15c));
                    c.mult(0, 6, 18, 22);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                    c.g[A0][0] = c.lw(c.g[S3][0] as u32);
                    c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_add(0x34));
                    c.g[V1][0] = (c.g[S2][0] < c.g[V0][0]) as u64;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x15c), c.g[T0][0]);
                    if c.g[V1][0] != 0 {
                        c.g[V0][0] = c.g[S2][0];
                    }
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x160));
                    c.g[A1][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x164));
                    c.mult(0, 2, 2, 22);
                    c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x168));
                    c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x34));
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x16c));
                    c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_add(0x34));
                    c.g[T1][0] = sx((c.g[T1][0] as u32).wrapping_add(0x34));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x160), c.g[A3][0]);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x34));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x164), c.g[T0][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x168), c.g[T1][0]);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x16c), c.g[V1][0]);
                    c.g[S0][0] = 0u64;
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x170));
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x174));
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x178));
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x34));
                    c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x17c));
                    c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x34));
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x180));
                    c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_add(0x34));
                    c.g[T1][0] = sx((c.g[T1][0] as u32).wrapping_add(0x34));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x170), c.g[A2][0]);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x34));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x174), c.g[A3][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x17c), c.g[T1][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x180), c.g[V1][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x178), c.g[T0][0]);
                    c.ldl(4, (c.g[A1][0] as u32).wrapping_sub(0x2d));
                    c.ldr(4, (c.g[A1][0] as u32).wrapping_sub(0x34));
                    c.ldl(6, (c.g[A1][0] as u32).wrapping_sub(0x25));
                    c.ldr(6, (c.g[A1][0] as u32).wrapping_sub(0x2c));
                    c.ldl(7, (c.g[A1][0] as u32).wrapping_sub(0x1d));
                    c.ldr(7, (c.g[A1][0] as u32).wrapping_sub(0x24));
                    c.ldl(8, (c.g[A1][0] as u32).wrapping_sub(0x15));
                    c.ldr(8, (c.g[A1][0] as u32).wrapping_sub(0x1c));
                    c.sdl(4, (c.g[V0][0] as u32).wrapping_add(0x7));
                    c.sdr(4, c.g[V0][0] as u32);
                    c.sdl(6, (c.g[V0][0] as u32).wrapping_add(0xf));
                    c.sdr(6, (c.g[V0][0] as u32).wrapping_add(0x8));
                    c.sdl(7, (c.g[V0][0] as u32).wrapping_add(0x17));
                    c.sdr(7, (c.g[V0][0] as u32).wrapping_add(0x10));
                    c.sdl(8, (c.g[V0][0] as u32).wrapping_add(0x1f));
                    c.sdr(8, (c.g[V0][0] as u32).wrapping_add(0x18));
                    c.ldl(4, (c.g[A1][0] as u32).wrapping_sub(0xd));
                    c.ldr(4, (c.g[A1][0] as u32).wrapping_sub(0x14));
                    c.ldl(6, (c.g[A1][0] as u32).wrapping_sub(0x5));
                    c.ldr(6, (c.g[A1][0] as u32).wrapping_sub(0xc));
                    c.g[A3][0] = c.lw((c.g[A1][0] as u32).wrapping_sub(0x4));
                    c.sdl(4, (c.g[V0][0] as u32).wrapping_add(0x27));
                    c.sdr(4, (c.g[V0][0] as u32).wrapping_add(0x20));
                    c.sdl(6, (c.g[V0][0] as u32).wrapping_add(0x2f));
                    c.sdr(6, (c.g[V0][0] as u32).wrapping_add(0x28));
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x30), c.g[A3][0]);
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x188));
                    c.g[A3][0] = 0x1;
                    c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x184));
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x18c));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x34));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x190));
                    c.g[T1][0] = sx((c.g[T1][0] as u32).wrapping_add(0x34));
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x194));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x34));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x34));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x184), c.g[T1][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x188), c.g[V0][0]);
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x34));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x18c), c.g[V1][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x190), c.g[A0][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x194), c.g[A2][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x14c), c.g[A3][0]);
                    pc = 0x003b0300;
                    continue;
                }
                0x003b0300 => {
                    c.cycles += 3;
                    c.g[V0][0] = (c.g[S1][0] < c.g[S4][0]) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = sx((c.g[S5][0] as u32).wrapping_add(c.g[S1][0] as u32));
                    if t {
                        if back_edge_unwinds(c, 0x003a_fbf8) {
                            return Ok(());
                        }
                        pc = 0x003afbf8;
                        continue;
                    }
                    pc = 0x003b030c;
                    continue;
                }
                0x003b030c => {
                    c.cycles += 12;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x230));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x220));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x210));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x200));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x1f0));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x1e0));
                    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x1d0));
                    c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x1c0));
                    c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x1b0));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x1a0));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x240));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x003af7f0, 0x003b033c);
                    return Ok(());
                }
            }
        }
    })
}

/// The subtitle-record size `AV_FindSubtitleByFrame` indexes with; the frame
/// number is at +0x14, the count at +0x4 and the record base at +0.
#[cfg(test)]
pub(crate) const SUBTITLE_RECORD: usize = 0x34;

// ---------------------------------------------------------------------------
// DXT colour block.

// ---------------------------------------------------------------------------
// MPEG2 bitstream init / read.

// ---------------------------------------------------------------------------
// MPEG-2 decoder wrappers (s13): the codec is the object at `decoder + 0x14`

/// `a + off`.
#[inline(always)]
pub(crate) fn p(a: u32, off: u32) -> u32 {
    a.wrapping_add(off)
}

/// `int RCMP_DECODER_GetChunk(RCMP_DECODER* d)` (0x3b06b0): return the pending
/// word if set, else call the decoder's `fn(self, arg, &out)` and return the
/// word it wrote.
pub fn rcmp_decoder_get_chunk(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 6;
        let frame = Frame::open(c, 0x20);
        c.g[V0][0] = c.g[A0][0];
        frame.save_ra(c, 0x10);
        let this = r32(c, V0);
        c.g[V1][0] = c.lw(this);
        if c.g[V1][0] != 0 {
            c.sw(this, 0);
            c.cycles += 2;
            c.sw(sp(c), c.g[V1][0]);
            c.g[V0][0] = c.g[V1][0];
        } else {
            c.cycles += 6;
            c.g[A2][0] = sx(sp(c));
            c.g[V0][0] = c.lw(this.wrapping_add(8));
            let method = r32(c, V0);
            c.g[A1][0] = c.lw(this.wrapping_add(4));
            call_ptr(c, method, 0x003b_06d8)?;
            c.g[V0][0] = c.lw(sp(c));
        }
        c.cycles += 3;
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// AV player.

// ---------------------------------------------------------------------------
// Codec / effects.

/// `AV_Audio_Init(self, a1, a2)` (0x3aed40): prepare an audio stream cache
/// entry. If the stream module is not up yet, just poke the stream system
/// and return `self`; otherwise clear the entry, build the play parameters,
/// size and open the stream, queue the file, and mark the entry ready.
pub fn av_audio_init(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 12;
        let frame = Frame::open(c, 0x70);
        let _this = abi::arg(c, 0);
        frame.save(c, 17, 0x50);
        frame.save(c, 18, 0x40);
        c.g[S1][0] = c.g[A0][0];
        frame.save(c, 19, 0x30);
        c.g[S2][0] = c.g[A1][0];
        frame.save(c, 16, 0x60);
        c.sd(p(sp(c), 0x20), c.g[RA][0]);
        c.g[RA][0] = sx(0x003a_ed68);
        c.g[S3][0] = c.g[A2][0];
        c.pc = 0x003b_5440;
        ee::s13::SND_IsInitialized(c);
        if c.pc != 0x003a_ed68 {
            return Err(Unwound);
        }
        let ready = c.g[V0][0] != 0;
        c.g[V0][0] = sx(0xffff_ffff);
        if !ready {
            c.cycles += 4;
            call_ptr(c, 0x003e_62b0, 0x003a_ed78)?;
            c.g[V0][0] = c.g[S1][0];
        } else {
            c.cycles += 37;
            c.sw(p(c.g[S1][0] as u32, 4), 0);
            c.g[A0][0] = c.g[SP][0];
            c.sw(p(c.g[S1][0] as u32, 0xc), c.g[V0][0]);
            c.sw(p(c.g[S1][0] as u32, 0x10), c.g[V0][0]);
            c.g[RA][0] = sx(0x003a_ed94);
            c.pc = 0x003b_a020;
            ee::s13::SND_InitPlayParams(c);
            if c.pc != 0x003a_ed94 {
                return Err(Unwound);
            }
            c.g[A0][0] = 1;
            c.g[RA][0] = sx(0x003a_eda0);
            c.g[A1][0] = 0x1e;
            c.pc = 0x003b_7ac8;
            ee::s13::SNDSTRM_CalcMemSize(c);
            if c.pc != 0x003a_eda0 {
                return Err(Unwound);
            }
            c.g[V1][0] = 0x51_0000;
            c.g[S0][0] = c.g[V0][0];
            c.g[A0][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x6bd0));
            c.g[V0][0] = lw_4(c, (c.g[V1][0] as u32).wrapping_sub(0x6bd0));
            c.g[T0][0] = lw_4(c, p(c.g[A0][0] as u32, 8));
            c.g[A1][0] = c.g[S0][0];
            c.g[A0][0] = 0x49_0000;
            c.g[A2][0] = 0;
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x5250));
            let t = c.g[V0][0] as u32;
            c.g[RA][0] = sx(0x003a_edcc);
            c.g[A3][0] = 0;
            c.pc = t;
            ssx3_ee_rt::funcs::call_indirect(c, t);
            if c.pc != 0x003a_edcc {
                return Err(Unwound);
            }
            c.g[A1][0] = c.g[SP][0];
            c.g[T1][0] = c.g[S0][0];
            c.g[A0][0] = c.g[S2][0];
            c.g[T0][0] = c.g[V0][0];
            c.g[A2][0] = 1;
            c.g[A3][0] = 0x1e;
            c.g[RA][0] = sx(0x003a_edec);
            c.sw(p(c.g[S1][0] as u32, 4), c.g[V0][0]);
            c.pc = 0x003b_7e38;
            ee::s13::SNDSTRM_OpenEx(c);
            if c.pc != 0x003a_edec {
                return Err(Unwound);
            }
            c.g[A2][0] = c.g[S3][0];
            c.g[A0][0] = c.g[V0][0];
            c.sw(p(c.g[S1][0] as u32, 0xc), c.g[V0][0]);
            c.g[RA][0] = sx(0x003a_ee00);
            c.g[A1][0] = sx(0xffff_ffff);
            c.pc = 0x003b_7de8;
            ee::s13::SNDSTRM_QueueFile(c);
            if c.pc != 0x003a_ee00 {
                return Err(Unwound);
            }
            c.g[AT][0] = 0x3f80_0000;
            c.mtc1(1, 0);
            c.sw(p(c.g[S1][0] as u32, 0x10), c.g[V0][0]);
            c.swc1(0, c.g[S1][0] as u32);
            c.g[V0][0] = c.g[S1][0];
        }
        c.cycles += 7;
        frame.restore(c, 16, 0x60);
        frame.restore(c, 17, 0x50);
        frame.restore(c, 18, 0x40);
        frame.restore(c, 19, 0x30);
        c.g[RA][0] = c.ld(p(sp(c), 0x20));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
        c.pc = t;
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Texture / SHP.

// ------------------------------------------------ tWScriptCache_GetObjectSlot

// ---------------------------------------------------------------------------
// tWScriptCache_Relocate.

/// `EAC_GetUnpackedSize(...)` (0x3b4818).
pub(crate) const EAC_GET_UNPACKED_SIZE: Callee = Callee {
    addr: 0x003b_4818,
    f: ee::s13::EAC_GetUnpackedSize,
};

/// `EAC_Unpack(...)` (0x3b47f8).
pub(crate) const EAC_UNPACK: Callee = Callee {
    addr: 0x003b_47f8,
    f: ee::s13::EAC_Unpack,
};

/// `void cWScriptCacheEntry_update(entry* e)` (0x3acad0): an entry in state
/// 1 polls its resource (`0x3df980`); once it is ready it probes the data
/// (`0x3df9d8`), unpacks a new buffer when the size is positive and stores
/// the entry's state word (`sh`) as 1 or 2.
pub fn twscript_cache_poll_load(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 9;
        let frame = Frame::open(c, 0x40);
        c.g[V0][0] = 1;
        frame.save(c, 17, 0x20);
        frame.save_ra(c, 0x10);
        c.g[S1][0] = c.g[A0][0];
        frame.save(c, 16, 0x30);
        c.g[S0][0] = c.lh(r32(c, S1));
        // The generated exits that skip the store reload s0 only on the
        // not-ready paths; the unpack-size exit leaves s0 as it is.
        let mut reload_s0 = true;
        'body: {
            if c.g[S0][0] != c.g[V0][0] {
                break 'body;
            }
            c.cycles += 4;
            c.g[A0][0] = c.lw(r32(c, S1).wrapping_add(0x4));
            call_ptr(c, 0x003d_f980, 0x003a_cafc)?;
            if c.g[V0][0] != c.g[S0][0] {
                break 'body;
            }
            c.cycles += 9;
            c.g[A0][0] = c.lw(r32(c, S1).wrapping_add(0x4));
            c.g[A1][0] = c.g[SP][0];
            c.sw(sp(c), 0);
            c.g[A2][0] = c.g[SP][0] | 0x4;
            c.sw(sp(c).wrapping_add(0x4), 0);
            call_ptr(c, 0x003d_f9d8, 0x003a_cb1c)?;
            c.g[A0][0] = c.lw(sp(c));
            c.g[V0][0] = c.lw(sp(c).wrapping_add(0x4));
            if c.g[A0][0] != 0 {
                c.cycles += 2;
                let nonpositive = (c.g[V0][0] as i64) <= 0;
                c.g[V0][0] = 0x2;
                if nonpositive {
                    // Leaves through the epilogue with s0 unreloaded.
                    reload_s0 = false;
                    break 'body;
                }
                'b94: {
                    'b6c: {
                        c.cycles += 4;
                        EAC_GET_UNPACKED_SIZE.call(c, 0x003a_cb38)?;
                        let no_size = (c.g[V0][0] as i64) <= 0;
                        c.g[A1][0] = 0x490000;
                        if no_size {
                            break 'b6c;
                        }
                        c.cycles += 11;
                        c.g[A0][0] = c.g[V0][0];
                        c.g[A1][0] = sx(r32(c, A1).wrapping_add(0x5080));
                        c.g[A2][0] = 0x2000_0000;
                        c.g[A3][0] = 0;
                        call_ptr(c, 0x0031_7e30, 0x003a_cb54)?;
                        c.g[A0][0] = c.lw(sp(c));
                        c.g[A1][0] = c.g[V0][0];
                        c.sw(r32(c, S1).wrapping_add(0x8), c.g[V0][0]);
                        EAC_UNPACK.call(c, 0x003a_cb64)?;
                        break 'b94;
                    }
                    c.cycles += 10;
                    c.g[A0][0] = c.lw(sp(c).wrapping_add(0x4));
                    c.g[A1][0] = sx(r32(c, A1).wrapping_add(0x5080));
                    c.g[A2][0] = 0x2000_0000;
                    c.g[A3][0] = 0;
                    call_ptr(c, 0x0031_7e30, 0x003a_cb80)?;
                    c.g[A2][0] = c.lw(sp(c).wrapping_add(0x4));
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = c.lw(sp(c));
                    c.sw(r32(c, S1).wrapping_add(0x8), c.g[V0][0]);
                    call_ptr(c, 0x003e_6574, 0x003a_cb94)?;
                }
                c.cycles += 2;
                c.g[A0][0] = c.lw(sp(c));
                call_ptr(c, 0x0025_23a8, 0x003a_cb9c)?;
            }
            // Store the state word (`'b_3acb9c` exit).
            c.cycles += 2;
            c.sh(r32(c, S1), c.g[V0][0]);
        }
        if reload_s0 {
            frame.restore(c, 16, 0x30);
        }
        c.cycles += 4;
        frame.restore(c, 17, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

/// `void cWScriptCacheEntry_load(entry* e, int fileNum)` (0x3acbb8): the
/// entry's file load: format the name, allocate 0x100 bytes for the data and
/// set the entry's state (`sh`) to 1 when the file is non-empty, else 2.
pub fn twscript_cache_load(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 30;
        let frame = Frame::open(c, 0x50);
        c.g[V0][0] = 0x4a_0000;
        frame.save(c, 17, 0x30);
        c.g[A2][0] = c.g[A1][0];
        frame.save(c, 16, 0x40);
        c.g[S1][0] = c.g[A0][0];
        frame.save_ra(c, 0x20);
        c.g[S0][0] = sx(sp(c).wrapping_add(0x10));
        c.sh(r32(c, S1).wrapping_add(0x2), 0);
        c.g[A1][0] = sx(r32(c, V0).wrapping_add(0x47c0));
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, 0x0031_86d0, 0x003a_cbe8)?;
        c.g[A2][0] = 0x4a_0000;
        c.g[A0][0] = c.g[SP][0];
        c.g[A2][0] = sx(r32(c, A2).wrapping_add(0x4818));
        c.g[A1][0] = c.g[S0][0];
        call_ptr(c, 0x0031_8630, 0x003a_cbfc)?;
        c.g[A0][0] = c.lw(sp(c));
        c.g[A1][0] = 0x100;
        call_ptr(c, 0x003d_f690, 0x003a_cc08)?;
        c.sw(r32(c, S1).wrapping_add(0x4), c.g[V0][0]);
        c.g[A0][0] = c.g[SP][0];
        c.g[A1][0] = 2;
        call_ptr(c, 0x0031_8260, 0x003a_cc18)?;
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = 2;
        call_ptr(c, 0x0031_8260, 0x003a_cc24)?;
        c.g[V0][0] = c.lw(r32(c, S1).wrapping_add(0x4));
        let non_empty = (c.g[V0][0] as i64) > 0;
        c.g[V0][0] = 1;
        if !non_empty {
            c.cycles += 1;
            c.g[V0][0] = 2;
        }
        c.cycles += 6;
        c.sh(r32(c, S1), c.g[V0][0]);
        frame.restore(c, 16, 0x40);
        frame.restore(c, 17, 0x30);
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// SHP image headers.
//
// An SHP image starts with a 16-byte header: the format byte at +0 (low
// seven bits the pixel format, bit 7 set when the pixels are RefPack
// compressed), the offset of the next block in the chain in the upper 24
// bits of the word at +0, the width (+4) and height (+6) as halves, and a
// flags word at +0xc (bits 28-31 the last mip level, bit 13 set when the
// pixels are swizzled, bit 12 when the pixel data lives at the offset
// stored at +0x10 instead of right after the header). Other blocks of a
// chain ("o", "i", "p", "|") have their own formats.

/// Header fields.
pub(crate) const SHP_WIDTH: u32 = 0x4;

pub(crate) const SHP_HEIGHT: u32 = 0x6;

pub(crate) const SHP_FLAGS: u32 = 0xc;

/// The pixel data (or, with [`SHP_FLAG_DATA_AT_OFFSET`], its offset).
pub(crate) const SHP_DATA: u32 = 0x10;

pub(crate) const SHP_HEADER_SIZE: u64 = 0x10;

/// Flags bit: the pixel data is at the offset stored at [`SHP_DATA`].
pub(crate) const SHP_FLAG_DATA_AT_OFFSET: u64 = 0x1000;

/// Format byte of an extra "o" block (unknown contents) and of the "i"
/// block that ends with the tag `"USE"`.
pub(crate) const SHP_BLOCK_O: u64 = 0x6f;

pub(crate) const SHP_BLOCK_I: u64 = 0x69;

/// The allocator the SHP code calls through (`void* (*)(const char* name,
/// int size, int, int align, int heap)`; `MEM_AllocNamedAlignedHook` in the
/// image) and the matching free hook after it.
pub(crate) const SHP_ALLOC_HOOK: u32 = 0x0044_c454;

/// The allocator `SHP_Unpack` calls through (`void* (*)(const char* name,
/// int size, int)`).
#[cfg(test)]
pub(crate) const SHP_UNPACK_ALLOC_HOOK: u32 = 0x0044_c450;

/// `"SHP%dx%dx%d"`: the allocation name of a new image.
pub(crate) const SHP_NAME_FORMAT: u64 = 0x0049_56b0;

/// `SHPHeader* SHP_Create(int w, int h, int bpp, int palBpp, int maxLevel,
/// int heap, int extra1, int extra2)` (0x3b2a68): allocate an image chain
/// (`SHP_CalcAllocSize` bytes, 16-byte aligned, named `"SHP<w>x<h>x<bpp>"`,
/// through the allocator hook with `heap`) and lay it out with
/// `SHP_InitHeader`. Null when the size is 0 or the allocation fails.
pub fn shp_create(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 25;
        let frame = Frame::open(c, 0xc0);
        frame.save(c, S2, 0x90);
        frame.save(c, S3, 0x80);
        frame.save(c, S4, 0x70);
        frame.save(c, S5, 0x60);
        frame.save(c, S6, 0x50);
        frame.save(c, S7, 0x40);
        frame.save(c, FP, 0x30);
        // s2 w, s3 h, s4 bpp, s6 palBpp, s7 maxLevel, s5 heap, fp extra1;
        // extra2 at 0x10(sp); the name is built at 0(sp).
        c.g[S2][0] = c.g[A0][0];
        c.g[S3][0] = c.g[A1][0];
        c.g[S4][0] = c.g[A2][0];
        c.g[S5][0] = c.g[T1][0];
        c.g[S6][0] = c.g[A3][0];
        c.g[S7][0] = c.g[T0][0];
        let extra2_slot = Addr(frame.at(c, 0x10));
        extra2_slot.sw(c, c.g[T3][0]);
        c.g[FP][0] = c.g[T2][0];
        frame.save(c, S0, 0xb0);
        frame.save(c, S1, 0xa0);
        frame.save_ra(c, 0x20);
        c.g[T1][0] = c.g[FP][0];
        c.g[T2][0] = c.g[T3][0];
        callee::SHP_CALC_ALLOC_SIZE.call(c, 0x003b_2ac0)?;
        c.g[S1][0] = c.g[V0][0];
        let empty = c.g[S1][0] == 0;
        c.g[S0][0] = 0;
        if !empty {
            c.cycles += 18;
            c.g[A0][0] = c.g[SP][0];
            c.g[A1][0] = SHP_NAME_FORMAT;
            c.g[A2][0] = c.g[S2][0];
            c.g[A3][0] = c.g[S3][0];
            c.g[T0][0] = c.g[S4][0];
            callee::SPRINTF.call(c, 0x003b_2ae8)?;
            c.g[V1][0] = 0x45_0000;
            c.g[A1][0] = c.g[S1][0];
            c.g[V0][0] = Addr(SHP_ALLOC_HOOK).lw(c);
            c.g[T0][0] = c.g[S5][0];
            c.g[A0][0] = c.g[SP][0];
            c.g[A2][0] = 0;
            c.g[A3][0] = 0x10;
            call_ptr(c, r32(c, V0), 0x003b_2b08)?;
            c.g[S0][0] = c.g[V0][0];
            let failed = c.g[S0][0] == 0;
            let extra2_slot = Addr(frame.at(c, 0x10));
            c.g[T3][0] = extra2_slot.lw(c);
            if !failed {
                c.cycles += 8;
                c.g[A1][0] = c.g[S2][0];
                c.g[A2][0] = c.g[S3][0];
                c.g[A3][0] = c.g[S4][0];
                c.g[T0][0] = c.g[S6][0];
                c.g[T1][0] = c.g[S7][0];
                c.g[T2][0] = c.g[FP][0];
                c.g[A0][0] = c.g[S0][0];
                callee::SHP_INIT_HEADER.call(c, 0x003b_2b34)?;
            }
        }
        c.cycles += 13;
        c.g[V0][0] = c.g[S0][0];
        frame.restore(c, S1, 0xa0);
        frame.restore(c, S0, 0xb0);
        frame.restore(c, S2, 0x90);
        frame.restore(c, S3, 0x80);
        frame.restore(c, S4, 0x70);
        frame.restore(c, S5, 0x60);
        frame.restore(c, S6, 0x50);
        frame.restore(c, S7, 0x40);
        frame.restore(c, FP, 0x30);
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
}

/// Format byte of the block holding an image's long name (from +4).
pub(crate) const SHP_BLOCK_LONG_NAME: u64 = 0x70;

/// Block formats with their own size rules: the "i" block (+6 bit 4: a
/// size at +4, 0 meaning 0xf0), an "o" block (size at +4), the long-name
/// block (a string) and the "|" block (+4 counts 8-byte entries).
pub(crate) const SHP_BLOCK_PIPE: u64 = 0x7c;

/// Format bit 7: an image whose pixels are RefPack-compressed.
pub(crate) const SHP_FORMAT_COMPRESSED: u64 = 0x80;

/// `int SHP_GetBlockSize(const SHPHeader* block)` (0x3b3bb0): the bytes of
/// one block of an image chain. "o": its size + 8; "|": 8 per entry + 8;
/// "p": the long name + NUL + 4; "i": 16, or 16 + its size; images: the
/// header and pixel data (`SHP_CalcPixelDataSize` from the header's format,
/// size, mip levels and swizzle flag bit 13), or for compressed images the
/// RefPack stream's packed size + 16 (0 when its unpacked size is 0).
pub fn shp_get_block_size(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 8;
        let frame = Frame::open(c, 0x30);
        // v1 the block.
        c.g[V1][0] = c.g[A0][0];
        frame.save(c, S0, 0x20);
        c.g[V0][0] = SHP_BLOCK_O;
        frame.save_ra(c, 0x10);
        let block = Addr(r32(c, V1));
        c.g[A0][0] = block.lbu(c);
        let o_block = c.g[A0][0] == c.g[V0][0];
        c.g[S0][0] = 0;
        'size: {
            if o_block {
                c.cycles += 3;
                c.g[V0][0] = block.off(4).lw(c);
                c.g[V0][0] = sx(r32(c, V0).wrapping_add(8));
                break 'size;
            }
            c.cycles += 3;
            c.g[V0][0] = (c.g[A0][0] < SHP_BLOCK_LONG_NAME) as u64;
            let below = c.g[V0][0] != 0;
            c.g[V0][0] = SHP_BLOCK_I;
            if below {
                c.cycles += 2;
                if c.g[A0][0] == c.g[V0][0] {
                    c.g[V0][0] = block.off(6).lhu(c);
                    c.cycles += 3;
                    c.g[V0][0] &= 0x10;
                    if c.g[V0][0] == 0 {
                        c.g[V0][0] = SHP_HEADER_SIZE;
                        break 'size;
                    }
                    c.cycles += 5;
                    c.g[V0][0] = block.off(4).lhu(c);
                    c.g[V1][0] = 0xf0;
                    if c.g[V0][0] == 0 {
                        c.g[V0][0] = c.g[V1][0];
                    }
                    c.g[V0][0] = sx(r32(c, V0).wrapping_add(SHP_HEADER_SIZE as u32));
                    break 'size;
                }
                c.cycles += 2;
            } else {
                c.cycles += 3;
                c.g[V0][0] = SHP_BLOCK_LONG_NAME;
                if c.g[A0][0] == c.g[V0][0] {
                    c.cycles += 4;
                    c.g[A0][0] = sx(r32(c, V1).wrapping_add(4));
                    callee::STRLEN.call(c, 0x003b_3c14)?;
                    c.g[V0][0] = sx(r32(c, V0).wrapping_add(5));
                    break 'size;
                }
                c.cycles += 3;
                c.g[V0][0] = SHP_BLOCK_PIPE;
                if c.g[A0][0] == c.g[V0][0] {
                    c.g[V0][0] = block.off(4).lw(c);
                    c.cycles += 3;
                    c.g[V0][0] = sx(r32(c, V0) << 3);
                    c.g[V0][0] = sx(r32(c, V0).wrapping_add(8));
                    break 'size;
                }
                c.cycles += 2;
            }
            // An image.
            c.g[V0][0] = block.lbu(c);
            c.cycles += 3;
            c.g[V0][0] &= SHP_FORMAT_COMPRESSED;
            if c.g[V0][0] != 0 {
                c.cycles += 4;
                c.g[V0][0] = block.off(SHP_FLAGS).lw(c) & SHP_FLAG_DATA_AT_OFFSET;
                let at_offset = c.g[V0][0] != 0;
                let packed_size = frame.at(c, 0);
                Addr(packed_size).sw(c, 0);
                if at_offset {
                    c.cycles += 3;
                    c.g[V0][0] = block.off(SHP_DATA).lw(c);
                    c.g[A0][0] = sx(r32(c, V1).wrapping_add(r32(c, V0)));
                } else {
                    c.cycles += 1;
                    c.g[A0][0] = sx(r32(c, V1).wrapping_add(SHP_DATA));
                }
                c.cycles += 4;
                c.g[A1][0] = c.g[SP][0];
                callee::REFPACK_GET_SIZES.call(c, 0x003b_3c88)?;
                let empty = c.g[V0][0] == 0;
                c.g[V0][0] = Addr(frame.at(c, 0)).lw(c);
                if !empty {
                    c.cycles += 2;
                    c.g[S0][0] = sx(r32(c, V0).wrapping_add(SHP_HEADER_SIZE as u32));
                }
            } else {
                c.g[A3][0] = block.off(SHP_FLAGS).lw(c);
                c.cycles += 8;
                c.g[A2][0] = block.off(SHP_HEIGHT).lh(c);
                c.g[T0][0] = sx(((r32(c, A3) as i32) >> 13) as u32);
                c.g[A0][0] = block.lbu(c);
                c.g[A1][0] = block.off(SHP_WIDTH).lh(c);
                c.g[A3][0] = sx(r32(c, A3) >> 28);
                c.g[T0][0] &= 1;
                callee::SHP_CALC_PIXEL_DATA_SIZE.call(c, 0x003b_3cb4)?;
                c.g[S0][0] = c.g[V0][0];
            }
            c.cycles += 1;
            c.g[V0][0] = c.g[S0][0];
        }
        c.cycles += 4;
        frame.restore(c, S0, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

pub(crate) mod shp_header {}

/// `int SND_GetOutputLatency(void)` (0x3b5f60): nonzero path calls the
/// platform latency hook, but both arms return 0.
pub(crate) const SND_GET_OUTPUT_LATENCY: Callee = Callee {
    addr: 0x003b_5f60,
    f: ee::s13::f_003b5f60,
};

/// `void MPEG2_picture_coding_extension(void)` (0x3b20b8): parse the
/// picture coding extension (f-codes, intra/predictive vectors, divisibility
/// flags, qscale type, intra-VLC, alternate scan) into the decoder globals.
pub fn mpeg2_picture_coding_extension(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 68;
        let frame = Frame::open(c, 0x30);
        c.g[A0][0] = 0x4;
        frame.save(c, S0, 0x20);
        frame.save(c, S1, 0x10);
        frame.save_ra(c, 0);
        c.g[S1][0] = 0x51_0000;
        callee::MPEG2_GET_BITS.call(c, 0x003b_20d4)?;
        c.g[S0][0] = 0x51_0000;
        c.g[A0][0] = 0x4;
        Addr((c.g[S0][0] as u32).wrapping_sub(0x6a90)).sw(c, c.g[V0][0]);
        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x6a90));
        callee::MPEG2_GET_BITS.call(c, 0x003b_20e8)?;
        c.g[A0][0] = 0x4;
        Addr((c.g[S0][0] as u32).wrapping_add(0x4)).sw(c, c.g[V0][0]);
        callee::MPEG2_GET_BITS.call(c, 0x003b_20f4)?;
        c.g[A0][0] = 0x4;
        Addr((c.g[S0][0] as u32).wrapping_add(0x8)).sw(c, c.g[V0][0]);
        callee::MPEG2_GET_BITS.call(c, 0x003b_2100)?;
        c.g[A0][0] = 0x2;
        Addr((c.g[S0][0] as u32).wrapping_add(0xc)).sw(c, c.g[V0][0]);
        callee::MPEG2_GET_BITS.call(c, 0x003b_210c)?;
        c.g[V1][0] = 0x51_0000;
        c.g[A0][0] = 0x2;
        Addr((c.g[V1][0] as u32).wrapping_sub(0x6a80)).sw(c, c.g[V0][0]);
        callee::MPEG2_GET_BITS.call(c, 0x003b_211c)?;
        c.g[V1][0] = 0x51_0000;
        c.g[A0][0] = 0x1;
        Addr((c.g[V1][0] as u32).wrapping_sub(0x6a7c)).sw(c, c.g[V0][0]);
        callee::MPEG2_GET_BITS.call(c, 0x003b_212c)?;
        c.g[V1][0] = 0x51_0000;
        c.g[A0][0] = 0x1;
        Addr((c.g[V1][0] as u32).wrapping_sub(0x6a78)).sw(c, c.g[V0][0]);
        callee::MPEG2_GET_BITS.call(c, 0x003b_213c)?;
        c.g[V1][0] = 0x51_0000;
        c.g[A0][0] = 0x1;
        Addr((c.g[V1][0] as u32).wrapping_sub(0x6a74)).sw(c, c.g[V0][0]);
        callee::MPEG2_GET_BITS.call(c, 0x003b_214c)?;
        c.g[V1][0] = 0x51_0000;
        c.g[A0][0] = 0x1;
        Addr((c.g[V1][0] as u32).wrapping_sub(0x6a70)).sw(c, c.g[V0][0]);
        callee::MPEG2_GET_BITS.call(c, 0x003b_215c)?;
        c.g[V1][0] = Addr((c.g[S1][0] as u32).wrapping_sub(0x5f78)).lw(c);
        c.g[A0][0] = 0x1;
        Addr((c.g[V1][0] as u32).wrapping_add(0x428)).sw(c, c.g[V0][0]);
        callee::MPEG2_GET_BITS.call(c, 0x003b_216c)?;
        c.g[V1][0] = 0x51_0000;
        c.g[A0][0] = 0x1;
        Addr((c.g[V1][0] as u32).wrapping_sub(0x6a6c)).sw(c, c.g[V0][0]);
        callee::MPEG2_GET_BITS.call(c, 0x003b_217c)?;
        c.g[V1][0] = Addr((c.g[S1][0] as u32).wrapping_sub(0x5f78)).lw(c);
        c.g[A0][0] = 0x1;
        Addr((c.g[V1][0] as u32).wrapping_add(0x42c)).sw(c, c.g[V0][0]);
        callee::MPEG2_GET_BITS.call(c, 0x003b_218c)?;
        c.g[V1][0] = 0x51_0000;
        c.g[A0][0] = 0x1;
        Addr((c.g[V1][0] as u32).wrapping_sub(0x6a68)).sw(c, c.g[V0][0]);
        callee::MPEG2_GET_BITS.call(c, 0x003b_219c)?;
        c.g[V1][0] = 0x51_0000;
        c.g[A0][0] = 0x1;
        Addr((c.g[V1][0] as u32).wrapping_sub(0x6a64)).sw(c, c.g[V0][0]);
        callee::MPEG2_GET_BITS.call(c, 0x003b_21ac)?;
        c.g[V1][0] = 0x51_0000;
        c.g[A0][0] = 0x1;
        Addr((c.g[V1][0] as u32).wrapping_sub(0x6a60)).sw(c, c.g[V0][0]);
        callee::MPEG2_GET_BITS.call(c, 0x003b_21bc)?;
        c.g[V1][0] = 0x51_0000;
        Addr((c.g[V1][0] as u32).wrapping_sub(0x6a5c)).sw(c, c.g[V0][0]);
        if c.g[V0][0] != 0 {
            c.cycles += 20;
            c.g[A0][0] = 0x1;
            callee::MPEG2_GET_BITS.call(c, 0x003b_21d0)?;
            c.g[V1][0] = 0x51_0000;
            c.g[A0][0] = 0x3;
            Addr((c.g[V1][0] as u32).wrapping_sub(0x6a58)).sw(c, c.g[V0][0]);
            callee::MPEG2_GET_BITS.call(c, 0x003b_21e0)?;
            c.g[V1][0] = 0x51_0000;
            c.g[A0][0] = 0x1;
            Addr((c.g[V1][0] as u32).wrapping_sub(0x6a54)).sw(c, c.g[V0][0]);
            callee::MPEG2_GET_BITS.call(c, 0x003b_21f0)?;
            c.g[V1][0] = 0x51_0000;
            c.g[A0][0] = 0x7;
            Addr((c.g[V1][0] as u32).wrapping_sub(0x6a50)).sw(c, c.g[V0][0]);
            callee::MPEG2_GET_BITS.call(c, 0x003b_2200)?;
            c.g[V1][0] = 0x51_0000;
            c.g[A0][0] = 0x8;
            Addr((c.g[V1][0] as u32).wrapping_sub(0x6a4c)).sw(c, c.g[V0][0]);
            callee::MPEG2_GET_BITS.call(c, 0x003b_2210)?;
            c.g[V1][0] = 0x51_0000;
            Addr((c.g[V1][0] as u32).wrapping_sub(0x6a48)).sw(c, c.g[V0][0]);
        }
        c.cycles += 5;
        frame.restore(c, S0, 0x20);
        frame.restore(c, S1, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

#[cfg(test)]
pub(crate) mod tests {

    use super::*;
    use crate::difftest::check;
    use crate::difftest::check_lohi;

    use crate::difftest::events::check_events;
    use crate::difftest::events::driven;
    use crate::difftest::events::schedule;
    use crate::difftest::fakes;
    use crate::difftest::fakes::covered;

    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::FAKE;

    use crate::difftest::fill;

    use crate::difftest::put_words;
    use crate::difftest::scramble;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    pub(crate) use crate::game::ai::ai::tests::strict;

    pub(crate) use crate::game::ai::ai::tests::SEEDS as SEEDS_10;

    pub(crate) use crate::game::camera::trigger::cameratriggerfactory::tests::base_6;

    pub(crate) use crate::game::fe::festatetrophyroom::tests::w;

    use ssx3_ee as ee;

    pub(crate) const SEEDS: u32 = 300;

    // ------------------------------------------------------ AV player/audio

    // -----------------------------------------------------------------------
    // RCMP_IsMpegChunkTag.

    driven!(gen_chunk_tag, ssx3_ee::s13::f_003b11f0__generated);

    // ---------------------------------------------------------------- MPEG-2

    #[test]
    fn rcmp_decoder_get_chunk_matches() {
        covered(
            ee::s13::f_003b06b0__generated,
            rcmp_decoder_get_chunk,
            60,
            &|c, seed| {
                let mut r = machine(c, seed, 0x3b_06b0, 1);
                let obj = DATA + 0x1000;
                c.bus
                    .write32(obj, if seed % 2 == 0 { 0 } else { r.next_u32() });
                c.bus.write32(obj + 4, r.next_u32());
                c.bus.write32(obj + 8, FAKE);
                c.g[A0][0] = sx(obj);
            },
        );
    }

    // -----------------------------------------------------------------------
    // 0x3acc90 tWScriptCache_Free.

    // ------------------------------------------------------------- AV player

    // ------------------------------------------------------------- codec

    // ------------------------------------------------------- script engine

    // -----------------------------------------------------------------------
    // World and game states.

    #[test]
    fn av_audio_init_matches() {
        // Only the "stream module not up yet" path: the ready path opens a
        // stream through the IOP, which a test machine cannot do.
        strict(
            ee::s13::f_003aed40__generated,
            av_audio_init,
            SEEDS_10,
            &|c, seed| {
                let r = base_6(c, seed, 0xed40, 0);
                let _ = r;
                let this = DATA + 0x100;
                c.bus.write8(0x0050_aa5c, 0);
                w(c, 0x0045_0da4, 0);
                c.g[A0][0] = sx(this);
                c.g[A1][0] = sx(DATA + 0x200);
                c.g[A2][0] = (seed % 3) as u64;
            },
        );
    }

    // ------------------------------------------------ tWScriptCache_GetObjectSlot

    // ------------------------------------------------ tWScriptCache_Relocate

    pub(crate) use crate::game::world::worldview::tests::machine_2;
    pub(crate) use crate::game::world::worldview::tests::SEEDS_8 as SEEDS_12;

    #[test]
    fn twscript_cache_poll_load_matches() {
        check(
            ee::s13::f_003acad0__generated,
            twscript_cache_poll_load,
            SEEDS_12,
            &|c, seed| {
                machine_2(c, seed, 0x3aca, 0x003a_cad0);
                let entry = DATA + 0x100;
                // Entry states 0..=2: the generated code only works on state 1.
                c.bus.write16(entry, (seed % 3) as u16);
                c.bus.write32(entry + 4, DATA + 0x200);
                c.g[A0][0] = sx(entry);
            },
        );
    }

    #[test]
    fn twscript_cache_load_matches() {
        check(
            ee::s13::f_003acbb8__generated,
            twscript_cache_load,
            SEEDS_12,
            &|c, seed| {
                machine_2(c, seed, 0x3acb, 0x003a_cbb8);
                let entry = DATA + 0x100;
                c.g[A0][0] = sx(entry);
                c.g[A1][0] = (seed % 4) as u64;
                c.g[GP][0] = crate::difftest::GAME_GP as u64;
            },
        );
    }

    use crate::difftest::check_paths;

    use crate::difftest::elf_image;

    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    /// A machine for the SHP tests: scrambled registers, the game's gp and
    /// its image (the bits-per-pixel table `SHP_GetBpp` reads), `pc` at the
    /// function's entry.
    pub(crate) fn shp_machine(c: &mut Cpu, seed: u32, salt: u64, entry: u32) -> Rng {
        let mut r = Rng(0x5e1f_7a3b_0c4d_9e21 ^ (seed as u64) << 12 ^ salt);
        scramble(c, &mut r);
        c.g[GP][0] = GAME_GP as u64;
        elf_image(c);
        c.pc = entry;
        r
    }

    /// Gate of the counted unwinds: magic, the index of the counted call
    /// that unwinds, the calls counted so far. Every fake below (and the
    /// cost fakes) counts its calls while the gate is set, so a seed can
    /// make the k-th counted call of a run unwind; otherwise they run the
    /// real body.
    pub(crate) const SHP_UNWIND_GATE: u32 = DATA + 0xf_eb00;

    pub(crate) const SHP_UNWIND_MAGIC: u32 = 0x5348_5057;

    /// Count a call; true (with `pc` at an unwind address) when it is the
    /// one the gate names.
    pub(crate) fn shp_unwind_at_count(c: &mut Cpu) -> bool {
        if c.bus.read32(SHP_UNWIND_GATE) != SHP_UNWIND_MAGIC {
            return false;
        }
        let n = c.bus.read32(SHP_UNWIND_GATE + 8);
        c.bus.write32(SHP_UNWIND_GATE + 8, n + 1);
        if n != c.bus.read32(SHP_UNWIND_GATE + 4) {
            return false;
        }
        c.pc = 0xdead_0000 | (n & 0xfff) << 4;
        true
    }

    /// A counting fake for a callee slot: the real body unless the count
    /// says unwind.
    macro_rules! shp_counting_fake {
        ($fake:ident, $prev:ident, $generated:path) => {
            pub(crate) static $prev: AtomicUsize = AtomicUsize::new(0);
            pub(crate) fn $fake(c: &mut Cpu) {
                if shp_unwind_at_count(c) {
                    return;
                }
                fakes::fall_back(c, &$prev, $generated)
            }
        };
    }

    shp_counting_fake!(
        shp_count_format_from_bpp,
        SHP_COUNT_PREV_FORMAT_FROM_BPP,
        ee::s13::f_003b3da8__generated
    );

    shp_counting_fake!(
        shp_count_get_bpp,
        SHP_COUNT_PREV_GET_BPP,
        ee::s13::f_003b39d8__generated
    );

    shp_counting_fake!(
        shp_count_palette_entries,
        SHP_COUNT_PREV_PALETTE_ENTRIES,
        ee::s13::f_003b2688__generated
    );

    shp_counting_fake!(
        shp_count_get_entry_name,
        SHP_COUNT_PREV_GET_ENTRY_NAME,
        ee::s13::f_003b3d00__generated
    );

    shp_counting_fake!(
        shp_count_psmt4,
        SHP_COUNT_PREV_PSMT4,
        ee::s13::f_003b42b0__generated
    );

    shp_counting_fake!(
        shp_count_psmt8,
        SHP_COUNT_PREV_PSMT8,
        ee::s13::f_003b4338__generated
    );

    shp_counting_fake!(
        shp_count_psmct16,
        SHP_COUNT_PREV_PSMCT16,
        ee::s13::f_003b43c0__generated
    );

    shp_counting_fake!(
        shp_count_psmct32,
        SHP_COUNT_PREV_PSMCT32,
        ee::s13::f_003b4448__generated
    );

    /// Hook every counting fake (and the cost fakes, which count too) and
    /// make the `target`-th counted call unwind.
    pub(crate) fn shp_unwind_setup(c: &mut Cpu, target: u32) {
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003B3DA8),
            shp_count_format_from_bpp,
            &SHP_COUNT_PREV_FORMAT_FROM_BPP,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003B39D8),
            shp_count_get_bpp,
            &SHP_COUNT_PREV_GET_BPP,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003B2688),
            shp_count_palette_entries,
            &SHP_COUNT_PREV_PALETTE_ENTRIES,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003B3D00),
            shp_count_get_entry_name,
            &SHP_COUNT_PREV_GET_ENTRY_NAME,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003B42B0),
            shp_count_psmt4,
            &SHP_COUNT_PREV_PSMT4,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003B4338),
            shp_count_psmt8,
            &SHP_COUNT_PREV_PSMT8,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003B43C0),
            shp_count_psmct16,
            &SHP_COUNT_PREV_PSMCT16,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003B4448),
            shp_count_psmct32,
            &SHP_COUNT_PREV_PSMCT32,
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003E6448),
            shp_init_header_fake_mem_set,
            &SHP_INIT_HEADER_PREV_MEM_SET,
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00417828),
            shp_fake_sprintf_alloc,
            &SHP_ALLOC_PREV_SPRINTF,
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003E6574),
            shp_fake_mem_copy,
            &SHP_COPY_PREV_MEM_COPY,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003B2E78),
            shp_decode_dxt_fake_color_block,
            &SHP_DECODE_DXT_PREV_COLOR,
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_004165A8),
            shps_fake_strcmp,
            &SHPS_PREV_STRCMP,
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00416810),
            shp_block_size_fake_strlen,
            &SHP_BLOCK_SIZE_PREV_STRLEN,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003B47F8),
            shp_fake_eac_unpack,
            &SHP_UNPACK_PREV_EAC,
        );
        put_words(c, SHP_UNWIND_GATE, &[SHP_UNWIND_MAGIC, target, 0]);
    }

    /// Seeds past a test's `base` seeds are unwind seeds: fixture seed
    /// `fixtures[s % len]`, unwinding at counted call `s / len` (`s` the
    /// seed less `base`). Returns the fixture seed and the target.
    pub(crate) fn shp_unwind_seed(seed: u32, base: u32, fixtures: &[u32]) -> (u32, Option<u32>) {
        if seed < base {
            return (seed, None);
        }
        let s = seed - base;
        let n = fixtures.len() as u32;
        (fixtures[(s % n) as usize], Some(s / n))
    }

    driven!(gen_shp_calc_image_size, ee::s13::f_003b2558__generated);

    /// Where the SHP tests build images (16-byte aligned, inside the
    /// filled area).
    pub(crate) const SHP_TEST_IMAGE: u32 = DATA + 0x1230;

    /// Gate of the `EA_MemSet` fake below: magic, the image (whose header
    /// clear stays real), the palette data offset the fake leaves.
    pub(crate) const SHP_INIT_HEADER_GATE: u32 = DATA + 0xf_e400;

    pub(crate) const SHP_INIT_HEADER_MAGIC: u32 = 0x5348_5049;

    pub(crate) static SHP_INIT_HEADER_PREV_MEM_SET: AtomicUsize = AtomicUsize::new(0);

    /// `EA_MemSet` for `SHP_InitHeader`'s palette tests: with the gate set,
    /// a 16-byte clear of any block but the image instead leaves a header
    /// whose data is at the offset stored at gate+8 (flags bit 12), so the
    /// palette fill takes its "data elsewhere" arm.
    pub(crate) fn shp_init_header_fake_mem_set(c: &mut Cpu) {
        if shp_unwind_at_count(c) {
            return;
        }
        let gate = SHP_INIT_HEADER_GATE;
        if c.bus.read32(gate) != SHP_INIT_HEADER_MAGIC
            || c.g[A2][0] != SHP_HEADER_SIZE
            || r32(c, A0) == c.bus.read32(gate + 4)
        {
            return fakes::fall_back(
                c,
                &SHP_INIT_HEADER_PREV_MEM_SET,
                ee::s14::f_003e6448__generated,
            );
        }
        let block = r32(c, A0);
        let offset = c.bus.read32(gate + 8);
        put_words(c, block, &[0, 0, 0, SHP_FLAG_DATA_AT_OFFSET as u32, offset]);
        c.cycles += 4;
        c.pc = c.g[RA][0] as u32;
    }

    driven!(gen_shp_init_header, ee::s13::f_003b27c8__generated);

    /// Gate of `shp_fake_sprintf_alloc`: magic, the block the allocator
    /// returns (0: fails), and which kind of call unwinds (1 a name, 2 an
    /// allocation, 3 an "i" text, else none).
    pub(crate) const SHP_ALLOC_GATE: u32 = DATA + 0xf_e500;

    pub(crate) const SHP_ALLOC_MAGIC: u32 = 0x5348_5043;

    pub(crate) static SHP_ALLOC_PREV_SPRINTF: AtomicUsize = AtomicUsize::new(0);

    /// `sprintf` for the SHP tests, also standing in for the allocator
    /// (the tests point the allocator hooks at `sprintf`), told apart by
    /// the return address. With the gate set: `SHP_Create`'s name costs 24
    /// cycles and returns 11; the allocations of `SHP_Create`, `SHP_Clone`
    /// and `SHP_Unpack` cost 9 and return the gate's block;
    /// `SHP_Relocate`'s "i" text costs 24 and returns 6 (nothing written).
    /// Any of them can unwind instead.
    pub(crate) fn shp_fake_sprintf_alloc(c: &mut Cpu) {
        if shp_unwind_at_count(c) {
            return;
        }
        let gate = SHP_ALLOC_GATE;
        let ra = c.g[RA][0] as u32;
        let kind = match ra {
            0x003b_2ae8 => 1,
            0x003b_2b08 | 0x003b_46d8 | 0x003b_364c | 0x003b_3798 => 2,
            0x003b_4644 => 3,
            _ => 0,
        };
        if c.bus.read32(gate) != SHP_ALLOC_MAGIC || kind == 0 {
            return fakes::fall_back(c, &SHP_ALLOC_PREV_SPRINTF, ee::s15::f_00417828__generated);
        }
        match kind {
            1 => {
                c.cycles += 24;
                c.g[V0][0] = 11;
            }
            2 => {
                c.cycles += 9;
                c.g[V0][0] = c.bus.read32(gate + 4) as u64;
            }
            _ => {
                c.cycles += 24;
                c.g[V0][0] = 6;
            }
        }
        c.g[V1][0] = 0x5348_5000 | kind as u64;
        c.pc = if c.bus.read32(gate + 8) == kind {
            0xdead_0000 | kind << 4
        } else {
            ra
        };
    }

    /// Hook `shp_fake_sprintf_alloc` and point both allocator hooks at
    /// `sprintf`; with `block` the gate is set (`unwind` as above).
    pub(crate) fn shp_alloc_setup(c: &mut Cpu, block: Option<u32>, unwind: u32) {
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00417828),
            shp_fake_sprintf_alloc,
            &SHP_ALLOC_PREV_SPRINTF,
        );
        c.bus.write32(SHP_ALLOC_HOOK, 0x0041_7828);
        c.bus.write32(SHP_UNPACK_ALLOC_HOOK, 0x0041_7828);
        if let Some(block) = block {
            put_words(c, SHP_ALLOC_GATE, &[SHP_ALLOC_MAGIC, block, unwind]);
        }
    }

    /// Gate of `shp_fake_mem_copy`.
    pub(crate) const SHP_COPY_GATE: u32 = DATA + 0xf_e900;

    pub(crate) const SHP_COPY_MAGIC: u32 = 0x5348_504d;

    pub(crate) static SHP_COPY_PREV_MEM_COPY: AtomicUsize = AtomicUsize::new(0);

    /// `EA_MemCopy` at a fixed cost (20 cycles) for the chain tests' path
    /// totals: copies the bytes front to back.
    pub(crate) fn shp_fake_mem_copy(c: &mut Cpu) {
        if shp_unwind_at_count(c) {
            return;
        }
        if c.bus.read32(SHP_COPY_GATE) != SHP_COPY_MAGIC {
            return fakes::fall_back(c, &SHP_COPY_PREV_MEM_COPY, ee::s14::f_003e6574__generated);
        }
        let (dst, src, n) = (r32(c, A0), r32(c, A1), r32(c, A2) as i32);
        for i in 0..n.max(0) as u32 {
            let b = c.bus.read8(src + i);
            c.bus.write8(dst + i, b);
        }
        c.cycles += 20;
        c.g[V0][0] = c.g[A0][0];
        c.pc = c.g[RA][0] as u32;
    }

    /// `SHP_Create` call state: `seed % 6` picks a fixed shape (0: the size
    /// comes to 0; 1: the allocation fails; 2: 1x1 at 32 bpp) or random
    /// sizes, depths, palettes and extras (3-5); the allocation fails for
    /// `seed / 6 % 5 == 0`; the name or the allocation unwinds for
    /// `seed / 30 % 4` 1 or 2.
    pub(crate) fn create_call(c: &mut Cpu, seed: u32) {
        let (seed, unwind_at) = shp_unwind_seed(seed, 360, &[2]);
        let mut r = shp_machine(c, seed, 0x2a68, 0x003b_2a68);
        fill(c, &mut r, DATA + 0x1000, 0x800);
        let fails = seed % 6 == 1 || (seed % 6 >= 3 && seed / 6 % 5 == 0);
        let unwind = if seed % 6 < 3 { 0 } else { seed / 30 % 4 };
        shp_alloc_setup(c, Some(if fails { 0 } else { SHP_TEST_IMAGE }), unwind);
        // (w, h, bpp, palBpp, maxLevel, extra1, extra2)
        let args: [u32; 7] = match seed % 6 {
            0 => [1, 1, 32, 0, 0, 0, 0xffff_ffdc],
            1 | 2 => [1, 1, 32, 0, 0, 0, 0],
            _ => {
                const DEPTHS: [u32; 5] = [0, 4, 8, 16, 32];
                const PALETTES: [u32; 5] = [0, 15, 16, 24, 32];
                let extra = |r: &mut Rng| {
                    if r.next_u32() % 2 == 0 {
                        0
                    } else {
                        0x10 + r.next_u32() % 0x30
                    }
                };
                [
                    1 + r.next_u32() % 16,
                    1 + r.next_u32() % 16,
                    DEPTHS[(r.next_u32() % 5) as usize],
                    PALETTES[(r.next_u32() % 5) as usize],
                    r.next_u32() % 5,
                    extra(&mut r),
                    extra(&mut r),
                ]
            }
        };
        let [w, h, bpp, palette, max_level, extra1, extra2] = args;
        c.g[A0][0] = sx(w);
        c.g[A1][0] = sx(h);
        c.g[A2][0] = sx(bpp);
        c.g[A3][0] = sx(palette);
        c.g[T0][0] = sx(max_level);
        c.g[T1][0] = sx(r.next_u32());
        c.g[T2][0] = sx(extra1);
        c.g[T3][0] = sx(extra2);
        if let Some(k) = unwind_at {
            shp_unwind_setup(c, k);
        }
    }

    /// Totals: the size comes to 0 (extra2 -0x24 cancels a 1x1 32 bpp
    /// image) 232; the allocation fails 282; a 1x1 32 bpp image 525. Seeds
    /// 360..371 unwind at each counted call of the 1x1 image (inside
    /// CalcAllocSize, the name, the allocation, inside InitHeader).
    #[test]
    fn shp_create_matches() {
        check_paths(
            ee::s13::f_003b2a68__generated,
            shp_create,
            372,
            &[232, 282, 525],
            &|c, seed| create_call(c, seed),
        );
    }

    driven!(
        gen_shp_decode_dxt_alpha_block,
        ee::s13::f_003b2b90__generated
    );

    driven!(gen_shp_dxt_alpha_is_opaque, ee::s13::f_003b3308__generated);

    /// Gate of `shp_decode_dxt_fake_color_block`.
    pub(crate) const SHP_DECODE_DXT_GATE: u32 = DATA + 0xf_e600;

    pub(crate) const SHP_DECODE_DXT_MAGIC: u32 = 0x5348_5044;

    pub(crate) static SHP_DECODE_DXT_PREV_COLOR: AtomicUsize = AtomicUsize::new(0);

    /// `SHP_DecodeDXTColorBlock` for `SHP_DecodeDXT`'s path totals: with
    /// the gate set it costs 10 cycles and leaves the block's first word
    /// xor the pitch at the output.
    pub(crate) fn shp_decode_dxt_fake_color_block(c: &mut Cpu) {
        if shp_unwind_at_count(c) {
            return;
        }
        if c.bus.read32(SHP_DECODE_DXT_GATE) != SHP_DECODE_DXT_MAGIC {
            return fakes::fall_back(
                c,
                &SHP_DECODE_DXT_PREV_COLOR,
                ee::s13::f_003b2e78__generated,
            );
        }
        let block = r32(c, A2);
        let v = c.bus.read32(block) ^ r32(c, A1);
        let out = r32(c, A0);
        c.bus.write32(out, v);
        c.cycles += 10;
        c.pc = c.g[RA][0] as u32;
    }

    driven!(gen_shp_decode_dxt, ee::s13::f_003b33b0__generated);

    /// Write a NUL-terminated string.
    pub(crate) fn shps_put_str(c: &mut Cpu, at: u32, text: &[u8]) {
        for (i, b) in text.iter().chain(&[0]).enumerate() {
            c.bus.write8(at + i as u32, *b);
        }
    }

    /// Gate of `shps_fake_strcmp`.
    pub(crate) const SHPS_GATE: u32 = DATA + 0xf_e700;

    pub(crate) const SHPS_MAGIC: u32 = 0x5348_5053;

    pub(crate) static SHPS_PREV_STRCMP: AtomicUsize = AtomicUsize::new(0);

    /// `strcmp` at a fixed cost (12 cycles) for the shape-sheet path
    /// totals: 0 when the strings are equal, else 1.
    pub(crate) fn shps_fake_strcmp(c: &mut Cpu) {
        if shp_unwind_at_count(c) {
            return;
        }
        if c.bus.read32(SHPS_GATE) != SHPS_MAGIC {
            return fakes::fall_back(c, &SHPS_PREV_STRCMP, ee::s15::f_004165a8__generated);
        }
        let (a, b) = (r32(c, A0), r32(c, A1));
        let mut differs = 0;
        for i in 0..64 {
            let (x, y) = (c.bus.read8(a + i), c.bus.read8(b + i));
            if x != y {
                differs = 1;
                break;
            }
            if x == 0 {
                break;
            }
        }
        c.cycles += 12;
        c.g[V0][0] = differs;
        c.pc = c.g[RA][0] as u32;
    }

    driven!(gen_shp_find_long_name, ee::s13::f_003b3a10__generated);

    driven!(gen_shp_calc_pixel_data_size, ee::s13::f_003b3a50__generated);

    /// Gate of `shp_block_size_fake_strlen`.
    pub(crate) const SHP_BLOCK_SIZE_GATE: u32 = DATA + 0xf_e800;

    pub(crate) const SHP_BLOCK_SIZE_MAGIC: u32 = 0x5348_504c;

    pub(crate) static SHP_BLOCK_SIZE_PREV_STRLEN: AtomicUsize = AtomicUsize::new(0);

    /// `strlen` at a fixed cost (9 cycles) for `SHP_GetBlockSize`'s path
    /// totals.
    pub(crate) fn shp_block_size_fake_strlen(c: &mut Cpu) {
        if shp_unwind_at_count(c) {
            return;
        }
        if c.bus.read32(SHP_BLOCK_SIZE_GATE) != SHP_BLOCK_SIZE_MAGIC {
            return fakes::fall_back(
                c,
                &SHP_BLOCK_SIZE_PREV_STRLEN,
                ee::s15::f_00416810__generated,
            );
        }
        let at = r32(c, A0);
        let mut n = 0;
        while n < 0x100 && c.bus.read8(at + n) != 0 {
            n += 1;
        }
        c.cycles += 9;
        c.g[V0][0] = n as u64;
        c.pc = c.g[RA][0] as u32;
    }

    /// A RefPack stream of `unpacked` bytes that ends at once (6 bytes).
    pub(crate) fn shp_put_refpack_header(c: &mut Cpu, at: u32, unpacked: u32) {
        let bytes = [
            0x10,
            0xfb,
            (unpacked >> 16) as u8,
            (unpacked >> 8) as u8,
            unpacked as u8,
            0xfc,
        ];
        for (i, b) in bytes.iter().enumerate() {
            c.bus.write8(at + i as u32, *b);
        }
    }

    /// `SHP_GetBlockSize` call on one block (`seed % 9`): "o"; "i" without
    /// and with a size; "|"; "p" (strlen fake on for `seed / 9 % 2 == 0`);
    /// a 4x4 32-bit image; a compressed image (its stream at +0x10, or at
    /// an offset for `seed / 9 % 2 == 1`); one whose stream is empty; a
    /// random image header.
    pub(crate) fn block_size_call(c: &mut Cpu, seed: u32) -> Rng {
        let mut r = shp_machine(c, seed, 0x3bb0, 0x003b_3bb0);
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00416810),
            shp_block_size_fake_strlen,
            &SHP_BLOCK_SIZE_PREV_STRLEN,
        );
        let block = SHP_TEST_IMAGE;
        fill(c, &mut r, block, 0x40);
        let alt = seed / 9 % 2 == 1;
        let word0 = r.next_u32() & !0xff;
        let set_format = |c: &mut Cpu, format: u32| c.bus.write32(block, word0 | format);
        match seed % 9 {
            0 => set_format(c, SHP_BLOCK_O as u32),
            1 => {
                set_format(c, SHP_BLOCK_I as u32);
                c.bus.write16(block + 6, (r.next_u32() as u16) & !0x10);
            }
            2 => {
                set_format(c, SHP_BLOCK_I as u32);
                c.bus.write16(block + 6, (r.next_u32() as u16) | 0x10);
                c.bus
                    .write16(block + 4, if alt { 0 } else { r.next_u32() as u16 });
            }
            3 => set_format(c, SHP_BLOCK_PIPE as u32),
            4 => {
                set_format(c, SHP_BLOCK_LONG_NAME as u32);
                let len = r.next_u32() % 20;
                let name: Vec<u8> = (0..len).map(|i| b'a' + (i % 26) as u8).collect();
                shps_put_str(c, block + 4, &name);
                if !alt {
                    c.bus.write32(SHP_BLOCK_SIZE_GATE, SHP_BLOCK_SIZE_MAGIC);
                }
            }
            5 => {
                put_words(c, block, &[word0 | 5, 4 | 4 << 16, 0, 0]);
            }
            6 | 7 => {
                set_format(c, 0x85);
                let unpacked = if seed % 9 == 7 {
                    0
                } else {
                    1 + r.next_u32() % 0x1000
                };
                let flags = r.next_u32() & !(SHP_FLAG_DATA_AT_OFFSET as u32);
                if alt && seed % 9 == 6 {
                    c.bus
                        .write32(block + SHP_FLAGS, flags | SHP_FLAG_DATA_AT_OFFSET as u32);
                    c.bus.write32(block + SHP_DATA, 0x21);
                    shp_put_refpack_header(c, block + 0x21, unpacked);
                } else {
                    c.bus.write32(block + SHP_FLAGS, flags);
                    shp_put_refpack_header(c, block + SHP_DATA, unpacked);
                }
            }
            _ => {
                const FORMATS: [u32; 10] = [1, 2, 3, 4, 5, 0x20, 0x21, 0x60, 0x62, 0x7d];
                set_format(c, FORMATS[(r.next_u32() % 10) as usize]);
                c.bus.write16(block + 4, (r.next_u32() % 80) as u16);
                c.bus.write16(block + 6, (r.next_u32() % 80) as u16);
            }
        }
        c.g[A0][0] = sx(block);
        r
    }

    /// Totals: "o" 15; "i" 20 / 25; "|" 24; "p" (strlen fake) 31; a 4x4
    /// 32-bit image 100; compressed 77, with its stream at an offset 79,
    /// empty 75.
    #[test]
    fn shp_get_block_size_matches() {
        check_paths(
            ee::s13::f_003b3bb0__generated,
            shp_get_block_size,
            272,
            &[15, 20, 25, 24, 31, 100, 77, 79, 75],
            &|c, seed| {
                // Seeds 270, 271: unwinding at strlen ("p") and inside
                // SHP_CalcPixelDataSize (the 4x4 image).
                let (seed, unwind) = shp_unwind_seed(seed, 270, &[4, 5]);
                block_size_call(c, seed);
                if let Some(k) = unwind {
                    shp_unwind_setup(c, k);
                }
            },
        );
    }

    driven!(gen_shp_find_info_data, ee::s13::f_003b3d40__generated);

    driven!(gen_shp_get_pixel_ptr, ee::s13::f_003b4010__generated);

    driven!(gen_shp_calc_total_size, ee::s13::f_003b4478__generated);

    driven!(gen_shp_relocate, ee::s13::f_003b4540__generated);

    /// Gate of `shp_fake_eac_unpack`.
    pub(crate) const SHP_UNPACK_GATE: u32 = DATA + 0xf_ea00;

    pub(crate) const SHP_UNPACK_MAGIC: u32 = 0x5348_5055;

    pub(crate) static SHP_UNPACK_PREV_EAC: AtomicUsize = AtomicUsize::new(0);

    /// `EAC_Unpack` for `SHP_Unpack`'s tests (the streams are not real):
    /// 30 cycles, the first source word xor a pattern to the destination.
    pub(crate) fn shp_fake_eac_unpack(c: &mut Cpu) {
        if shp_unwind_at_count(c) {
            return;
        }
        if c.bus.read32(SHP_UNPACK_GATE) != SHP_UNPACK_MAGIC {
            return fakes::fall_back(c, &SHP_UNPACK_PREV_EAC, ee::s13::f_003b47f8__generated);
        }
        let (src, dst) = (r32(c, A0), r32(c, A1));
        let v = c.bus.read32(src) ^ 0x5a5a_5a5a;
        c.bus.write32(dst, v);
        c.cycles += 30;
        c.pc = c.g[RA][0] as u32;
    }

    driven!(gen_shp_unpack, ee::s13::f_003b3578__generated);

    use crate::difftest::compare;

    /// Int-field fixture: the pointer, length and output words plus the
    /// 16-byte head scratch.
    pub(crate) const AVINT_PP: u32 = DATA + 0x1410;

    pub(crate) const AVINT_PLEN: u32 = DATA + 0x1414;

    pub(crate) const AVINT_OUT: u32 = DATA + 0x1418;

    pub(crate) const AVINT_STR: u32 = DATA + 0x1420;

    pub(crate) fn av_int_setup(c: &mut Cpu, seed: u32) {
        // `seed % 4`: 0 empty (returns 0, output untouched), 1 delimiter
        // mid-string (restore + value), 2 delimiter first (empty head,
        // returns 0), 3 digits-or-nothing to the end. A short length stops
        // the scan before the delimiter.
        machine(c, seed, 0x3af5_60, 0);
        for i in 0..8 {
            c.bus.write32(AVINT_STR + 4 * i, 0xdead_beef);
        }
        c.bus.write32(AVINT_PP, AVINT_STR);
        c.bus.write32(AVINT_OUT, 0xdead_beef);
        let (text, len): (&[u8], u32) = match seed % 4 {
            0 => (b"", 0),
            1 => (b"12\n34", 5),
            2 => (b"\n789", 4),
            _ => match seed / 4 % 3 {
                0 => (b"456", 3),
                1 => (b"-12", 3),
                _ => (b"abc", 3),
            },
        };
        for (i, &b) in text.iter().enumerate() {
            c.bus.write8(AVINT_STR + i as u32, b);
        }
        c.bus.write8(AVINT_STR + text.len() as u32, 0);
        let len = if seed % 4 == 1 && seed / 16 % 2 == 0 {
            2
        } else {
            len
        };
        c.bus.write32(AVINT_PLEN, 0xdead_beef);
        c.bus.write32(AVINT_PLEN, len);
        c.g[A0][0] = AVINT_PP as u64;
        c.g[A1][0] = AVINT_PLEN as u64;
        c.g[A2][0] = AVINT_OUT as u64;
    }

    /// Justify fixture: the game-fixed name/value tables plus subject and
    /// dictionary scratch.
    pub(crate) const AVJUSTIFY_NAMES: u32 = 0x0049_5290;

    pub(crate) const AVJUSTIFY_VALS: u32 = 0x0049_52a8;

    pub(crate) const AVJUSTIFY_S: u32 = DATA + 0x1410;

    pub(crate) const AVJUSTIFY_DICT: u32 = DATA + 0x1500;

    pub(crate) const AVJUSTIFY_CTYPE: u32 = 0x0049_9c81;

    pub(crate) fn av_justify_setup(c: &mut Cpu, seed: u32) {
        // `seed % 6`: 0 empty (miss), 1 exact (first entry), 2 case-folded
        // (second entry), 3 tabbed (miss + restore), 4 CR (fourth entry +
        // restore), 5 unknown (miss, no restore).
        machine(c, seed, 0x3af4_28, 0);
        for ch in b'A'..=b'Z' {
            c.bus.write8(AVJUSTIFY_CTYPE + ch as u32, 1);
        }
        const WORDS: [&[u8]; 5] = [b"left", b"right", b"center", b"top", b"up"];
        const VALS: [u32; 5] = [10, 20, 30, 40, 50];
        for (i, w) in WORDS.iter().enumerate() {
            let at = AVJUSTIFY_DICT + i as u32 * 0x10;
            for (j, &b) in w.iter().enumerate() {
                c.bus.write8(at + j as u32, b);
            }
            c.bus.write8(at + w.len() as u32, 0);
            c.bus.write32(AVJUSTIFY_NAMES + 4 * i as u32, at);
            c.bus.write32(AVJUSTIFY_VALS + 4 * i as u32, VALS[i]);
        }
        for i in 0..8 {
            c.bus.write32(AVJUSTIFY_S + 4 * i, 0xdead_beef);
        }
        let (text, len): (&[u8], u32) = match seed % 6 {
            0 => (b"", 0),
            1 => (b"left", 4),
            2 => (b"RIGHT", 5),
            3 => (b"cen\tter", 7),
            4 => (b"top\r", 4),
            _ => (b"zzz", 3),
        };
        for (i, &b) in text.iter().enumerate() {
            c.bus.write8(AVJUSTIFY_S + i as u32, b);
        }
        c.bus.write8(AVJUSTIFY_S + text.len() as u32, 0);
        c.pc = 0x003a_f428;
        c.g[A0][0] = AVJUSTIFY_S as u64;
        c.g[A1][0] = len as u64;
    }

    #[test]
    fn av_parse_justify_paths() {
        // One total per arm (seed % 6): empty 182, exact 210, case-folded
        // 281, tabbed 348, CR 304, unknown 284. Inputs are fixed per arm,
        // so the `AV_StrICmp` costs are stable.
        require_paths(
            ee::s13::f_003af428__generated,
            200,
            &[182, 210, 281, 348, 304, 284],
            &av_justify_setup,
        );
    }

    /// Token fixture: subject/pointer/length/output words, the word and
    /// length lists, and dictionary scratch.
    pub(crate) const AVTOKEN_PS: u32 = DATA + 0x1410;

    pub(crate) const AVTOKEN_PLEN: u32 = DATA + 0x1414;

    pub(crate) const AVTOKEN_OUT: u32 = DATA + 0x1418;

    pub(crate) const AVTOKEN_WORDS: u32 = DATA + 0x1420;

    pub(crate) const AVTOKEN_LENS: u32 = DATA + 0x1430;

    pub(crate) const AVTOKEN_S: u32 = DATA + 0x1440;

    pub(crate) const AVTOKEN_DICT: u32 = DATA + 0x1500;

    pub(crate) const AVTOKEN_CTYPE: u32 = 0x0049_9c81;

    pub(crate) fn av_find_token_setup(c: &mut Cpu, seed: u32) {
        // `seed % 7`: 0 null subject, 1 empty remainder, 2 match at (0,0),
        // 3 empty-word match, 4 match at (3,1), 5 leading whitespace, 6 no
        // match (with and without words).
        machine(c, seed, 0x3af6_70, 0);
        for ch in [0x20u32, 0x09, 0x0a, 0x0d] {
            c.bus.write8(AVTOKEN_CTYPE + ch, 8);
        }
        for ch in b'A'..=b'Z' {
            c.bus.write8(AVTOKEN_CTYPE + ch as u32, 1);
        }
        const WORDS: [&[u8]; 3] = [b"alpha", b"beta", b""];
        for (i, w) in WORDS.iter().enumerate() {
            let at = AVTOKEN_DICT + i as u32 * 0x10;
            for (j, &b) in w.iter().enumerate() {
                c.bus.write8(at + j as u32, b);
            }
            c.bus.write8(at + w.len() as u32, 0);
            c.bus.write32(AVTOKEN_WORDS + 4 * i as u32, at);
            c.bus.write32(AVTOKEN_LENS + 4 * i as u32, w.len() as u32);
        }
        for i in 0..8 {
            c.bus.write32(AVTOKEN_S + 4 * i, 0xdead_beef);
        }
        let (text, len, nwords): (Option<&[u8]>, u32, u32) = match seed % 7 {
            0 => (None, 0, 3),
            1 => (Some(b""), 0, 2),
            2 => (Some(b"alpha rest"), 10, 3),
            3 => (Some(b"zz beta"), 7, 3),
            4 => (Some(b"zz beta"), 7, 2),
            5 => (Some(b"  alpha"), 7, 3),
            _ => (Some(b"zzz"), 3, if seed / 7 % 2 == 0 { 2 } else { 0 }),
        };
        if let Some(text) = text {
            for (i, &b) in text.iter().enumerate() {
                c.bus.write8(AVTOKEN_S + i as u32, b);
            }
            c.bus.write8(AVTOKEN_S + text.len() as u32, 0);
            c.bus.write32(AVTOKEN_PS, AVTOKEN_S);
        } else {
            c.bus.write32(AVTOKEN_PS, 0);
        }
        c.bus.write32(AVTOKEN_PLEN, 0xdead_beef);
        c.bus.write32(AVTOKEN_PLEN, len);
        c.bus.write32(AVTOKEN_OUT, 0xdead_beef);
        c.pc = 0x003a_f670;
        c.g[A0][0] = AVTOKEN_PS as u64;
        c.g[A1][0] = AVTOKEN_PLEN as u64;
        c.g[A2][0] = AVTOKEN_WORDS as u64;
        c.g[A3][0] = AVTOKEN_LENS as u64;
        c.g[T0][0] = nwords as u64;
        c.g[T1][0] = AVTOKEN_OUT as u64;
    }

    #[test]
    fn av_find_token_paths() {
        // One total per arm (seed % 7): null 32, empty 47, match-(0,0) 143,
        // empty-word 112, match-(3,1) 292, whitespace 163, no-match 201
        // (two words) or 75 (no words). Inputs are fixed per arm, so the
        // `AV_SkipWhitespace` costs are stable.
        require_paths(
            ee::s13::f_003af670__generated,
            200,
            &[32, 47, 143, 112, 292, 163, 201, 75],
            &av_find_token_setup,
        );
    }

    /// The EATimer tick-rate word both time tests sample.
    pub(crate) const AVTIME_TICK_RATE: u32 = 0x0045_0dc8;

    /// Time fixture: player, timer and owner scratch plus the SND globals
    /// the status path samples (null stream table, latency flag byte).
    pub(crate) const AVTIME_PLAYER: u32 = DATA + 0x1410;

    pub(crate) const AVTIME_TIMER: u32 = DATA + 0x1500;

    pub(crate) const AVTIME_OWNER: u32 = DATA + 0x1540;

    pub(crate) const AVTIME_STREAM_COUNT: u32 = 0x0050_a92e;

    pub(crate) const AVTIME_STREAM_TABLE: u32 = 0x0050_a0a0;

    /// 0x510000 - 0x55a4: the flag byte `SND_GetOutputLatency` samples.
    pub(crate) const AVTIME_LATENCY: u32 = 0x0051_0000 - 0x55a4;

    #[test]
    fn av_player_get_time_ms_matches() {
        // `seed % 2` enables the sound block; `seed / 2 % 2` lags the
        // stream; `seed / 4 % 3` settles the drift or pushes it past the
        // reset; `seed / 12 % 2` drives both latency-flag arms.
        check_lohi(
            ee::s13::f_003ae9a0__generated,
            av_player_get_time_ms,
            200,
            &|c, seed| {
                machine(c, seed, 0x3ae9_a0, 0);
                c.bus.write32(AVTIME_TICK_RATE, 1000);
                c.bus.write32(AVTIME_STREAM_COUNT, 1);
                c.bus.write32(AVTIME_STREAM_TABLE, 0);
                c.bus.write8(AVTIME_LATENCY, (seed / 12 % 2) as u8);
                for i in 0..0x20 {
                    c.bus.write32(AVTIME_PLAYER + 4 * i, 0xdead_beef);
                }
                c.bus.write32(AVTIME_PLAYER, AVTIME_OWNER);
                let (drift, offset) = match seed / 4 % 3 {
                    0 => (0, 0),
                    1 => (100, 0),
                    _ => (0, 500),
                };
                c.bus.write32(AVTIME_PLAYER + 0x4c, offset);
                c.bus.write32(
                    AVTIME_PLAYER + 0x50,
                    if seed / 2 % 2 == 0 { 0 } else { 0xffff_ffff },
                );
                c.bus.write32(AVTIME_PLAYER + 0x54, (seed % 2) as u32);
                c.bus.write32(AVTIME_PLAYER + 0x58, drift);
                c.bus.write32(AVTIME_PLAYER + 0x5c, AVTIME_TIMER);
                for i in 0..8 {
                    c.bus.write32(AVTIME_TIMER + 4 * i, 0xdead_beef);
                }
                c.bus.write64(AVTIME_TIMER + 0x8, 0);
                c.bus.write32(AVTIME_TIMER + 0x10, 0x1000);
                c.bus.write32(AVTIME_OWNER + 0xc, 0);
                c.g[A0][0] = AVTIME_PLAYER as u64;
            },
        );
    }

    /// Drift-boundary values: drift -1 (the `nonneg` A2=-1 boundary),
    /// drift 7 and 8 (the (A0+7)>>3 shift boundary), and a lagging stream
    /// with drift that propagates past both shifts to the stored fields.
    /// Outputs are prefilled nonzero so every store is checked.
    #[test]
    fn av_player_get_time_ms_drift_matches() {
        check_lohi(
            ee::s13::f_003ae9a0__generated,
            av_player_get_time_ms,
            32,
            &|c, seed| {
                machine(c, seed, 0x3ae9_a0, 0);
                c.bus.write32(AVTIME_TICK_RATE, 1000);
                c.bus.write32(AVTIME_STREAM_COUNT, 1);
                c.bus.write32(AVTIME_STREAM_TABLE, 0);
                c.bus.write8(AVTIME_LATENCY, (seed % 2) as u8);
                for i in 0..0x20 {
                    c.bus.write32(AVTIME_PLAYER + 4 * i, 0xdead_beef);
                }
                c.bus.write32(AVTIME_PLAYER, AVTIME_OWNER);
                let drift: u32 = match seed % 4 {
                    0 => 0xffff_ffff,
                    1 => 7,
                    2 => 8,
                    _ => 100,
                };
                c.bus.write32(AVTIME_PLAYER + 0x4c, 0x1111_1111);
                c.bus.write32(AVTIME_PLAYER + 0x50, 0xffff_ffff);
                c.bus.write32(AVTIME_PLAYER + 0x54, 1);
                c.bus.write32(AVTIME_PLAYER + 0x58, drift);
                c.bus.write32(AVTIME_PLAYER + 0x5c, AVTIME_TIMER);
                for i in 0..8 {
                    c.bus.write32(AVTIME_TIMER + 4 * i, 0xdead_beef);
                }
                c.bus.write64(AVTIME_TIMER + 0x8, 0);
                c.bus.write32(AVTIME_TIMER + 0x10, 0x1000);
                c.bus.write32(AVTIME_OWNER + 0xc, 0);
                c.g[A0][0] = AVTIME_PLAYER as u64;
            },
        );
    }

    #[test]
    fn av_parse_int_field_paths() {
        // Arm totals, one per branch shape (the "456"/"abc" coincidence is
        // real: `strtol` costs the same digits-or-nothing run; RAM differs).
        require_paths(
            ee::s13::f_003af560__generated,
            200,
            &[411, 425, 431, 442, 440, 461],
            &av_int_setup,
        );
    }

    /// Fresh machine with the BELibrary/world singletons, the SND-not-ready
    /// flag (`lb(0x50aa5c)`) and the assert-not-busy word clear, the tick
    /// globals scribbled, and the wsAlloc/free slots (`gp - 0x6bd0/0x6bcc`)
    /// pointed at the test fake. Returns the RNG for fixture garbage.
    pub(crate) fn av_test_base(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = machine(c, seed, salt, 0);
        c.bus.write32(GAME_GP - 0x1f04, DATA + 0x30_0000);
        c.bus.write32(GAME_GP - 0x848, DATA + 0x31_0000);
        c.bus.write8(0x0050_aa5c, 0);
        c.bus.write32(0x0045_0da4, 0);
        c.bus.write32(0x0045_0dcc, 0x1111_1111);
        c.bus.write32(0x0045_0dc8, 0);
        c.bus.write32(0x0050_9430, FAKE);
        c.bus.write32(0x0050_9434, FAKE);
        c.bus.write32(0x0050_9438, 0);
        r
    }

    /// Fill `words` words at `addr` with nonzero garbage.
    pub(crate) fn av_fill_words(c: &mut Cpu, r: &mut Rng, addr: u32, words: u32) {
        for i in 0..words {
            c.bus.write32(addr + 4 * i, r.next_u32() | 0x0101_0101);
        }
    }

    /// Gate for the stream fakes below: they answer only while this word holds
    /// `AVSTREAM_CTRL_KEY` (otherwise the slot body they replaced runs).
    /// `AVSTREAM_CHUNKVAL` is what the queued-chunk fake returns: 0 for the
    /// empty arm, the forged chunk for the chunk arms. The stream-queue
    /// internals (`Validate`/mutex/list walk) stay on the other side of this
    /// boundary; everything downstream (tag dispatch, codec paths, release)
    /// runs real.
    pub(crate) const AVSTREAM_CTRL: u32 = DATA + 0x3100;

    pub(crate) const AVSTREAM_CTRL_KEY: u32 = 0x5354_5245;

    pub(crate) static AVSTREAM_PREV_ISIDLE: AtomicUsize = AtomicUsize::new(0);

    pub(crate) fn avstream_gated(c: &mut Cpu) -> bool {
        c.bus.read32(AVSTREAM_CTRL) == AVSTREAM_CTRL_KEY
    }

    /// `StreamFile_IsIdle`: the stream is idle, so the chunk loop exits.
    /// `StreamFile_GetChunk` stays real: the fixtures forge a draining
    /// stream and the test proves it drains.
    pub(crate) fn avstream_fake_isidle(c: &mut Cpu) {
        if !avstream_gated(c) {
            return fakes::fall_back(c, &AVSTREAM_PREV_ISIDLE, ee::s14::f_003e1530__generated);
        }
        fakes::fake_call(c, 0x003e_1530);
        c.g[V0][0] = 1;
    }

    pub(crate) fn avstream_install_isidle_fake() {
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003E1530),
            avstream_fake_isidle,
            &AVSTREAM_PREV_ISIDLE,
        );
    }

    pub(crate) fn av_start_setup(c: &mut Cpu, seed: u32) {
        let mut r = av_test_base(c, seed, 0xae450);
        avstream_install_isidle_fake();
        c.bus.write32(AVSTREAM_CTRL, AVSTREAM_CTRL_KEY);
        let this = DATA + 0x1410;
        let arm = seed % 6;
        av_fill_words(c, &mut r, this, 0x1e);
        let stream = DATA + 0x1900;
        av_fill_words(c, &mut r, stream, 5);
        c.bus.write32(stream + 0x10, 0x1000);
        let hp1 = DATA + 0x1a10;
        let hp2 = DATA + 0x1a20;
        c.bus.write32(hp1, hp2);
        c.bus.write32(hp2, 0x1234_5678);
        let bad = arm == 1;
        c.pc = 0x003a_e450;
        c.g[A0][0] = this as u64;
        c.g[A1][0] = 0x700;
        c.g[A2][0] = 0x800;
        c.bus.write32(this + 0x34, if bad { hp1 } else { 0 });
        c.bus.write32(this + 0x30, if bad { hp1 } else { 0 });
        c.bus.write32(
            this + 0x24,
            match arm {
                2 => 5,
                _ => 0,
            },
        );
        c.bus.write32(
            this + 0x2c,
            match arm {
                3 => 9,
                _ => 0,
            },
        );
        c.bus.write32(this + 0x14, if arm == 5 { 0 } else { 1 });
        c.bus.write32(this + 0x1c, if arm >= 4 { 0 } else { 1 });
        c.bus.write32(this + 0x5c, stream);
        c.bus.write32(this, 0);
        c.bus.write32(0x0050_9430, if arm >= 4 { FAKE } else { 0 });
    }

    #[test]
    fn av_player_start_matches() {
        check_paths(
            ee::s13::f_003ae450__generated,
            av_player_start,
            36,
            &[236, 244, 383, 398, 772],
            &av_start_setup,
        );
        // The two async blocks land in different fields: arm C resolves
        // handle 1 into +0x38, arm C2 resolves handle 2 into +0x3c. The
        // queue call returns slot 0 for the forged handles (not -1).
        for seed in [2u32, 8, 14, 20, 26, 32] {
            let mut c = crate::difftest::fresh();
            av_start_setup(&mut c, seed);
            assert_eq!(seed % 6, 2);
            av_player_start(&mut c);
            assert_eq!(c.bus.read32(DATA + 0x1410 + 0x38), 0);
        }
        for seed in [3u32, 9, 15, 21, 27, 33] {
            let mut c = crate::difftest::fresh();
            av_start_setup(&mut c, seed);
            assert_eq!(seed % 6, 3);
            av_player_start(&mut c);
            assert_eq!(c.bus.read32(DATA + 0x1410 + 0x3c), 0);
        }
        // The held old body now calls typed callees that charge no cycles,
        // so arms 4 and 5 share the same 772-cycle total.
    }

    /// Value-boundary fixtures (arm 5, which runs the audio-init path):
    /// a heap word at the wsAlloc free slot (so `no_heap` is false and the
    /// V0==0 boundary is hit) and a nonzero audio word (so `!(0&V1)`
    /// differs). Outputs are prefilled nonzero and checked by the RAM
    /// comparison. (Timer ticks stay 0: TIMER_UPDATE zeroes the fresh
    /// timer's +8 before it is read, so the shift mutants need a
    /// ticking timer, documented as a gap.)
    pub(crate) fn av_start_values_setup(c: &mut Cpu, seed: u32) {
        av_start_setup(c, seed);
        // Heap with a zero word at +4 (V0==0 boundary for the `<` test).
        c.bus.write32(0x0050_a430, DATA + 0x4000);
        c.bus.write32(DATA + 0x4000 + 4, 0);
        // Nonzero audio word with bit 31 set (arm-5 AudioInit returns a
        // stable address; bit 31 survives the >>31 sign test below).
        c.bus.write32(0x0083_a7d0 + 0xc, 0x8abc_def0);
    }

    #[test]
    fn av_player_start_values_matches() {
        check(
            ee::s13::f_003ae450__generated,
            av_player_start,
            36,
            &av_start_values_setup,
        );
    }

    /// The subtitle list struct, text buffer and record array for the
    /// parser test. The record array is the forced result of the one
    /// allocator call (first miss-hook call, index 0).
    pub(crate) const AVPARSE_LIST: u32 = DATA + 0x200;

    pub(crate) const AVPARSE_TEXT: u32 = DATA + 0x1000;

    pub(crate) const AVPARSE_RECORDS: u32 = DATA + 0x6_0000;

    /// Real-shaped subtitle text by shape: empty, one full entry, many
    /// entries, overlong lines, token-free junk. Numbers vary with the seed
    /// (frames/timings); every buffer is NUL-terminated past its length.
    pub(crate) fn avparse_subtitle_text(shape: u32, seed: u32) -> Vec<u8> {
        match shape {
            0 => Vec::new(),
            1 => format!(
                "FRAME\t{}\nSTRINGID\t{}\nX\t{}\nY\t{}\nWIDTH\t{}\nHEIGHT\t{}\nJUSTIFY_X\t0\nJUSTIFY_Y\t0\nSHAPE\t1\nA\t255\nR\t{}\nG\t{}\nB\t{}\n",
                seed % 100000,
                seed % 997,
                100 + seed % 400,
                50 + seed % 300,
                200 + seed % 200,
                60,
                (seed % 256) as u8,
                ((seed / 7) % 256) as u8,
                ((seed / 13) % 256) as u8,
            )
            .into_bytes(),
            2 => {
                let mut v = Vec::new();
                for i in 0..8u32 {
                    v.extend_from_slice(
                        format!("FRAME\t{}\nSTRINGID\t{}\n", seed % 50000 + i, i)
                            .as_bytes(),
                    );
                }
                v
            }
            3 => {
                let mut v = b"FRAME\t".to_vec();
                v.extend(std::iter::repeat(b'9').take(200));
                v.extend_from_slice(b"\nX\t");
                v.extend(std::iter::repeat(b'Z').take(250));
                v.extend_from_slice(b"\nSTRINGID\t7\n");
                v
            }
            _ => b"hello world\n\t \n\x01\x02\tend\nno keywords here\n".to_vec(),
        }
    }

    /// Fixture for av_parse_subtitles: game image for the token table, jump
    /// table and strlen targets; bounded NUL-terminated text; a writable
    /// record array sized for the entry counts above. Every loop in the
    /// parser is bounded by the text length or the entry count, so every
    /// shape terminates on both sides. The RAM comparison checks the parsed
    /// tables (record count, per-record fields, strings), not only the
    /// return value.
    pub(crate) fn avparse_subtitle_setup(c: &mut Cpu, seed: u32) {
        fakes::machine(c, seed, 0x03af, 0);
        elf_image(c);
        let text = avparse_subtitle_text(seed % 5, seed);
        for (i, b) in text.iter().enumerate() {
            c.bus.write8(AVPARSE_TEXT + i as u32, *b);
        }
        c.bus.write8(AVPARSE_TEXT + text.len() as u32, 0);
        for i in 0..64 * SUBTITLE_RECORD / 4 {
            c.bus.write32(AVPARSE_RECORDS + 4 * i as u32, 0xDEAD_BEEF);
        }
        c.bus.write32(fakes::LOG_RESULTS, AVPARSE_RECORDS);
        c.bus.write32(AVPARSE_LIST, 0xA5A5_A5A5);
        c.bus.write32(AVPARSE_LIST + 4, 0x5A5A_5A5A);
        c.bus.write32(0x0050_9430, fakes::FAKE);
        c.g[A0][0] = AVPARSE_LIST as u64;
        c.g[A1][0] = AVPARSE_TEXT as u64;
        c.g[A2][0] = text.len() as u64;
        c.pc = 0x003a_f7f0;
    }

    #[test]
    fn av_parse_subtitles_matches() {
        check(
            ee::s13::f_003af7f0__generated,
            av_parse_subtitles,
            300,
            &avparse_subtitle_setup,
        );
    }

    /// Event delivery without unwinds: a Deliver-only schedule on a running
    /// guest thread, so every loop back edge (top-level and nested) delivers
    /// without ever unwinding. Unwind seeds are deliberately excluded here:
    /// an unwind inside a nested `AV_FindToken`/`AV_ParseJustify` call leaves
    /// `drive` re-entering the top function at the nested head, which the
    /// top-level `match pc` cannot resume (the gccrt-fix-1 precedent for
    /// `check_eh_spec`). Live unwinds land only in the shape-0 test below;
    /// every used-form head is also entered directly by the resume test, and
    /// the nested functions carry their own driven Unwind tests below.
    #[test]
    fn av_parse_subtitles_events_matches() {
        driven!(avparse_gen_driven, ee::s13::f_003af7f0__generated);
        driven!(avparse_hand_driven, av_parse_subtitles);
        check_events(avparse_gen_driven, avparse_hand_driven, 96, &|c, seed| {
            let mut r = fakes::machine(c, seed, 0x03af_0000 + seed as u64, 0);
            elf_image(c);
            let text = avparse_subtitle_text(seed % 5, seed);
            for (i, b) in text.iter().enumerate() {
                c.bus.write8(AVPARSE_TEXT + i as u32, *b);
            }
            c.bus.write8(AVPARSE_TEXT + text.len() as u32, 0);
            for i in 0..64 * SUBTITLE_RECORD / 4 {
                c.bus.write32(AVPARSE_RECORDS + 4 * i as u32, 0xDEAD_BEEF);
            }
            c.bus.write32(fakes::LOG_RESULTS, AVPARSE_RECORDS);
            c.bus.write32(AVPARSE_LIST, 0xA5A5_A5A5);
            c.bus.write32(AVPARSE_LIST + 4, 0x5A5A_5A5A);
            c.bus.write32(0x0050_9430, fakes::FAKE);
            c.g[A0][0] = AVPARSE_LIST as u64;
            c.g[A1][0] = AVPARSE_TEXT as u64;
            c.g[A2][0] = text.len() as u64;
            c.g[RA][0] = crate::difftest::RA as u64;
            // Stock schedule for the running thread, then force Deliver:
            // no VBlank, so events deliver without ever unwinding.
            let _ = schedule(c, &mut r, seed, 0x003a_f7f0);
            ssx3_ps2::platform::machine_of(&mut c.bus.plat)
                .sched
                .next_vblank = 1 << 40;
            c.next_event = c.cycles + (r.next_u32() % 48) as u64;
            crate::difftest::events::Events::Deliver
        });
    }

    /// The eight loop-event heads of av_parse_subtitles: the back edges the
    /// generated body checks (`c.pc = HEAD; if c.event() { return; }`). Each
    /// entry below is one resume head exercised by direct entry.
    pub(crate) const AVPARSE_RESUME_HEADS: [u32; 8] = [
        0x003a_f8f0, // token-table copy loop
        0x003a_f930, // first token scan
        0x003a_f9cc, // next entry
        0x003a_fa28, // subtitle-record init loop
        0x003a_fa68, // line token scan
        0x003a_faa0, // per-byte token scan
        0x003a_fbf8, // entry line scan
        0x003a_fc40, // end-of-line scan
    ];

    /// Fixture for one direct-entry resume head: the stack frame in place
    /// (token pointers and lengths copied, slots cleared, RA saved), the
    /// list/text/records of the normal fixture, and the registers the arm
    /// reads set to mid-loop values. Terminates on both sides like the
    /// normal fixture (every loop stays bounded by the text or the count).
    pub(crate) fn avparse_resume_setup(c: &mut Cpu, seed: u32, head: u32) {
        let mut r = fakes::machine(c, seed, 0x03af_1000 + head as u64, 0);
        elf_image(c);
        let text = avparse_subtitle_text(1, seed);
        for (i, b) in text.iter().enumerate() {
            c.bus.write8(AVPARSE_TEXT + i as u32, *b);
        }
        c.bus.write8(AVPARSE_TEXT + text.len() as u32, 0);
        for i in 0..64 * SUBTITLE_RECORD / 4 {
            c.bus.write32(AVPARSE_RECORDS + 4 * i as u32, 0xDEAD_BEEF);
        }
        c.bus.write32(fakes::LOG_RESULTS, AVPARSE_RECORDS);
        c.bus.write32(AVPARSE_LIST, AVPARSE_RECORDS + 0x10);
        c.bus.write32(AVPARSE_LIST + 4, 5);
        c.bus.write32(0x0050_9430, fakes::FAKE);
        // Stack frame as the entry arm leaves it.
        let sp = crate::difftest::SP - 0x240;
        c.g[SP][0] = sp as u64;
        for i in 0..0x240 / 4 {
            c.bus.write32(sp + 4 * i as u32, r.next_u32() | 1);
        }
        for i in 0..13u32 {
            let ptr = c.bus.read32(0x0049_5340 + 4 * i);
            c.bus.write32(sp + 4 * i, ptr);
            let mut len = 0u32;
            while c.bus.read8(ptr + len) != 0 {
                len += 1;
            }
            c.bus.write32(sp + 0x40 + 4 * i, len);
        }
        c.bus.write32(sp + 0x154, sp + 0x40);
        let resume_len = c.bus.read32(0x0049_5340 + 0x30);
        c.bus.write32(sp + 0x30, resume_len);
        for (i, slot) in [
            0x118u32, 0x11c, 0x120, 0x124, 0x128, 0x12c, 0x130, 0x134, 0x138, 0x13c, 0x140, 0x144,
            0x148,
        ]
        .into_iter()
        .enumerate()
        {
            c.bus.write32(sp + slot, i as u32);
        }
        for off in [
            0x15cu32, 0x160, 0x164, 0x168, 0x16c, 0x170, 0x174, 0x178, 0x17c, 0x180, 0x184, 0x188,
            0x18c, 0x190, 0x194,
        ] {
            c.bus.write32(sp + off, 0);
        }
        c.bus.write32(sp + 0x14c, 1);
        c.bus.write32(sp + 0x150, 0);
        c.bus.write32(sp + 0x158, 1);
        c.bus.write32(sp + 0x88, 0);
        c.bus.write32(sp + 0x1a0, crate::difftest::RA);
        c.g[RA][0] = crate::difftest::RA as u64;
        // Canonical mid-parse registers; each head below overrides its own.
        c.g[S0][0] = 0;
        c.g[S1][0] = 0;
        c.g[S2][0] = 0;
        c.g[S3][0] = AVPARSE_LIST as u64;
        c.g[S4][0] = text.len() as u64;
        c.g[S5][0] = AVPARSE_TEXT as u64;
        c.g[S6][0] = 0xa;
        c.g[S7][0] = 0;
        c.g[FP][0] = u64::MAX;
        c.g[A0][0] = 0;
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        c.g[T0][0] = 0;
        c.g[T1][0] = 0;
        match head {
            0x003a_f8f0 => {
                c.g[S0][0] = 0x0049_5340 + 0x18;
                c.g[S1][0] = 6;
                c.g[S2][0] = (sp + 0x40 + 0x18) as u64;
            }
            0x003a_f930 => {
                c.g[S0][0] = (AVPARSE_TEXT + 2) as u64;
                c.g[S1][0] = 2;
            }
            0x003a_f9cc => {
                c.g[S1][0] = 4;
                c.g[A0][0] = 0x003a_fb14;
            }
            0x003a_fa28 => {
                c.g[S1][0] = (AVPARSE_RECORDS + 0x10) as u64;
                c.g[S0][0] = 1;
                c.g[S6][0] = u64::MAX;
            }
            0x003a_fa68 => {
                c.g[S1][0] = 0;
            }
            0x003a_faa0 => {
                c.g[S1][0] = 2;
                c.g[V0][0] = (AVPARSE_TEXT + 2) as u64;
                c.g[S0][0] = 0;
                c.g[FP][0] = 0;
            }
            0x003a_fbf8 => {
                c.g[S0][0] = 0;
                c.g[S1][0] = 2;
                c.g[V0][0] = (AVPARSE_TEXT + 2) as u64;
            }
            _ => {
                // 0x3afc40: end-of-line scan from the line start.
                c.g[S1][0] = 0;
                c.g[A0][0] = 0;
                c.g[V1][0] = AVPARSE_TEXT as u64;
            }
        }
        c.pc = head;
    }

    /// One direct-entry resume per used-form loop head: the same frame and
    /// register state on both sides, compared to equality (registers,
    /// cycles, RAM). Together with the events test above this pins all
    /// eight back edges with and without delivery.
    #[test]
    fn av_parse_subtitles_resume_matches() {
        for head in AVPARSE_RESUME_HEADS {
            let r = compare(ee::s13::f_003af7f0__generated, av_parse_subtitles, &|c| {
                avparse_resume_setup(c, 0xC0DE, head)
            });
            assert!(r.hard.is_empty(), "head {head:#x}: {:#?}", r.hard);
        }
    }

    /// Token-per-line subtitle entries: line 0 is a FRAME filler (so phase 1
    /// matches and allocates), line 1 holds each of the 13 known tokens, so
    /// the phase-2 forward search records its slot and phase 3 dispatches
    /// its field handler. JUSTIFY_X/Y use real justification names (hit
    /// path); the rest use distinctive numbers checked field by field below.
    pub(crate) const AVPARSE_TOKENS: [&str; 13] = [
        "FRAME",
        "STRINGID",
        "X",
        "Y",
        "WIDTH",
        "HEIGHT",
        "JUSTIFY_X",
        "JUSTIFY_Y",
        "SHAPE",
        "A",
        "R",
        "G",
        "B",
    ];

    pub(crate) fn avparse_token_first_text(which: usize, seed: u32) -> Vec<u8> {
        let num = 100 + (seed % 400);
        // JUSTIFY_X/Y alternate hit and miss names by seed so both the
        // known-name and default paths run.
        let val_of = |tok: &str| match tok {
            "JUSTIFY_X" if seed % 2 == 0 => "left".to_string(),
            "JUSTIFY_Y" if seed % 2 == 1 => "TOP".to_string(),
            "JUSTIFY_X" | "JUSTIFY_Y" => "BOGUS".to_string(),
            _ => format!("{num}"),
        };
        // Line 0 is FRAME (phase-1 match); line 1 is token `which`.
        let mut v = Vec::new();
        v.extend_from_slice(format!("FRAME\t{num}\n").as_bytes());
        v.extend_from_slice(
            format!(
                "{}\t{}\n",
                AVPARSE_TOKENS[which],
                val_of(AVPARSE_TOKENS[which])
            )
            .as_bytes(),
        );
        v
    }

    pub(crate) fn avparse_token_first_setup(c: &mut Cpu, seed: u32) {
        fakes::machine(c, seed, 0x03af, 0);
        elf_image(c);
        // which = seed % 13 rotates the line-1 token through all 13 kinds.
        let text = avparse_token_first_text(seed as usize % 13, seed);
        for (i, b) in text.iter().enumerate() {
            c.bus.write8(AVPARSE_TEXT + i as u32, *b);
        }
        c.bus.write8(AVPARSE_TEXT + text.len() as u32, 0);
        for i in 0..64 * SUBTITLE_RECORD / 4 {
            c.bus.write32(AVPARSE_RECORDS + 4 * i as u32, 0xDEAD_BEEF);
        }
        c.bus.write32(fakes::LOG_RESULTS, AVPARSE_RECORDS);
        c.bus.write32(AVPARSE_LIST, 0xA5A5_A5A5);
        c.bus.write32(AVPARSE_LIST + 4, 0x5A5A_5A5A);
        c.bus.write32(0x0050_9430, fakes::FAKE);
        c.g[A0][0] = AVPARSE_LIST as u64;
        c.g[A1][0] = AVPARSE_TEXT as u64;
        c.g[A2][0] = text.len() as u64;
        c.pc = 0x003a_f7f0;
    }

    #[test]
    fn av_parse_subtitles_token_first_matches() {
        check(
            ee::s13::f_003af7f0__generated,
            av_parse_subtitles,
            130,
            &avparse_token_first_setup,
        );
    }

    /// Field-by-field proof that the token-first entries dispatch the right
    /// handler: record 0 carries line 1's parsed value in its token's
    /// field (INIT defaults are 32/350/600/50/-1/-1/2/2/0 with zero colors).
    #[test]
    fn av_parse_subtitles_token_first_fields() {
        // (token index, record word, expected value). JUSTIFY_X hits on
        // even seeds (left=3), JUSTIFY_Y on odd seeds (TOP=1); other seeds
        // take the default path.
        for k in 0..13usize {
            let seed = match k {
                6 => 0u32,
                7 => 1u32,
                _ => 1u32,
            };
            let mut c = crate::difftest::fresh();
            avparse_subtitle_setup(&mut c, seed);
            let text = avparse_token_first_text(k, seed);
            for (i, b) in text.iter().enumerate() {
                c.bus.write8(AVPARSE_TEXT + i as u32, *b);
            }
            c.bus.write8(AVPARSE_TEXT + text.len() as u32, 0);
            c.g[A2][0] = text.len() as u64;
            av_parse_subtitles(&mut c);
            let rec = AVPARSE_RECORDS + 0x10;
            let mut w = |o: u32| c.bus.read32(rec + o);
            let num = 100 + (seed % 400);
            match k {
                0 => assert_eq!(w(0x14), num, "FRAME field"),
                1 => assert_eq!(w(0x10), num, "STRINGID field"),
                2 => assert_eq!(w(0x00), num, "X field"),
                3 => assert_eq!(w(0x04), num, "Y field"),
                4 => assert_eq!(w(0x08), num, "WIDTH field"),
                5 => assert_eq!(w(0x0c), num, "HEIGHT field"),
                6 => assert_eq!(w(0x18), 3, "JUSTIFY_X left"),
                7 => assert_eq!(w(0x1c), 1, "JUSTIFY_Y TOP"),
                8 => assert_eq!(w(0x20), num, "SHAPE field"),
                9 => assert_eq!(c.bus.read8(rec + 0x24), num as u8, "A color byte"),
                10 => assert_eq!(c.bus.read8(rec + 0x25), num as u8, "R color byte"),
                11 => assert_eq!(c.bus.read8(rec + 0x26), num as u8, "G color byte"),
                _ => assert_eq!(c.bus.read8(rec + 0x27), num as u8, "B color byte"),
            }
        }
    }

    /// Boundary shapes: no trailing LF (S1==S4 at the scan ends), a VT byte
    /// (whitespace class 0x0b), a leading LF (entry-scan loop iterates), and
    /// a tab-first line. Each pins a loop bound or byte class the five main
    /// shapes never hit.
    pub(crate) fn avparse_boundary_text(which: u32, seed: u32) -> Vec<u8> {
        let num = 100 + (seed % 400);
        match which % 4 {
            0 => format!("FRAME\t{num}\nX\t{num}").into_bytes(),
            1 => format!("FRAME\t{num}\nX\x0b{num}\n").into_bytes(),
            2 => format!("\nFRAME\t{num}\nX\t{num}\n").into_bytes(),
            _ => format!("\t{num}\nFRAME\t{num}\n").into_bytes(),
        }
    }

    pub(crate) fn avparse_boundary_setup(c: &mut Cpu, seed: u32) {
        fakes::machine(c, seed, 0x03af, 0);
        elf_image(c);
        let text = avparse_boundary_text(seed % 4, seed);
        for (i, b) in text.iter().enumerate() {
            c.bus.write8(AVPARSE_TEXT + i as u32, *b);
        }
        c.bus.write8(AVPARSE_TEXT + text.len() as u32, 0);
        for i in 0..64 * SUBTITLE_RECORD / 4 {
            c.bus.write32(AVPARSE_RECORDS + 4 * i as u32, 0xDEAD_BEEF);
        }
        c.bus.write32(fakes::LOG_RESULTS, AVPARSE_RECORDS);
        c.bus.write32(AVPARSE_LIST, 0xA5A5_A5A5);
        c.bus.write32(AVPARSE_LIST + 4, 0x5A5A_5A5A);
        c.bus.write32(0x0050_9430, fakes::FAKE);
        c.g[A0][0] = AVPARSE_LIST as u64;
        c.g[A1][0] = AVPARSE_TEXT as u64;
        c.g[A2][0] = text.len() as u64;
        c.pc = 0x003a_f7f0;
    }

    #[test]
    fn av_parse_subtitles_boundary_matches() {
        check(
            ee::s13::f_003af7f0__generated,
            av_parse_subtitles,
            120,
            &avparse_boundary_setup,
        );
    }

    /// First unwind on each of the eight loop-event heads: a tuned VBlank
    /// time per head (calibrated: f8f0 ~200, f930 ~1500, fa28 ~2600,
    /// fa68 ~3300 on leading-LF text, faa0 ~3100, f9cc ~3900, fc40 ~4000,
    /// fbf8 ~4500), with the per-head resume count asserted. VBlank is
    /// consumed by the first unwind, so each driven side resumes exactly
    /// once at that head (combined {head: 2}).
    #[test]
    fn av_parse_subtitles_first_unwind_per_head() {
        use crate::difftest::events::{compare_schedule, take_resumes};
        driven!(avparse_gen_first, ee::s13::f_003af7f0__generated);
        driven!(avparse_hand_first, av_parse_subtitles);
        // (head, VBlank offset, leading-LF text?).
        const CASES: [(u32, u64, bool); 8] = [
            (0x003a_f8f0, 200, false),
            (0x003a_f930, 1500, false),
            (0x003a_f9cc, 3900, false),
            (0x003a_fa28, 2600, false),
            (0x003a_fa68, 3300, true),
            (0x003a_faa0, 3100, false),
            (0x003a_fbf8, 4500, false),
            (0x003a_fc40, 4000, false),
        ];
        for (head, toff, leading_lf) in CASES {
            let setup = |c: &mut Cpu| {
                avparse_subtitle_setup(c, 1);
                if leading_lf {
                    c.bus.write8(AVPARSE_TEXT, b'\n');
                    let text = avparse_subtitle_text(1, 1);
                    for (i, b) in text.iter().enumerate() {
                        c.bus.write8(AVPARSE_TEXT + 1 + i as u32, *b);
                    }
                    c.bus.write8(AVPARSE_TEXT + 1 + text.len() as u32, 0);
                    c.g[A2][0] = (text.len() + 1) as u64;
                }
                let saved = (c.g[A0], c.g[A1], c.g[31]);
                ssx3_ps2::kernel::start_main_thread(c, 0x003a_f7f0, 0, 0);
                (c.g[A0], c.g[A1], c.g[31]) = saved;
                c.pc = 0x003a_f7f0;
                c.cycles = 10000;
                c.next_event = 10000;
                ssx3_ps2::platform::machine_of(&mut c.bus.plat)
                    .sched
                    .next_vblank = 10000 + toff;
            };
            take_resumes();
            let r = crate::difftest::compare_with(
                avparse_gen_first,
                avparse_hand_first,
                &setup,
                |a, b, hard| {
                    compare_schedule(a, b, hard);
                },
            );
            assert!(r.hard.is_empty(), "head {head:#x}: {:#?}", r.hard);
            let resumes = take_resumes();
            let mut expected = std::collections::BTreeMap::new();
            expected.insert(head, 2);
            assert_eq!(resumes, expected, "head {head:#x}");
        }
    }
    use crate::difftest::require_paths;

    // ---------- PS2_SONY_CODEC_INTERNAL_Open ----------

    driven!(dtor_gen, ee::s13::f_003b09a0__generated);

    driven!(dtor_edge2_gen, ee::s13::f_003b09a0__generated);

    /// Bitstream fixture shared by the MPEG2 header/extension ports: the
    /// hardware bit-buffer struct lives at `DATA + 0x1000` (byte pointer to
    /// `DATA + 0x2000`, buffered word + valid-bit count planted by the
    /// caller), the globals the parsers store to (`0x509400..0x510000`) and
    /// the quant-table bytes they load (`0x44c200..0x44c300`) are prefilled
    /// with distinctive non-zero patterns.
    pub(crate) fn mpeg2_bitstream_setup(c: &mut Cpu, seed: u32) {
        let mut r = Rng(0x003b_0000 ^ (seed as u64).wrapping_mul(0x9e37_79b9));
        scramble(c, &mut r);
        let mut w = 0x509400u32;
        while w < 0x510000 {
            c.bus.write32(w, 0xa5a5_0000 | (w & 0xffff));
            w += 4;
        }
        let mut b = 0x44c200u32;
        let mut k = seed.wrapping_mul(0x85eb_ca6b).wrapping_add(0xc2b2_ae35);
        while b < 0x44c300 {
            k = k.wrapping_mul(0x85eb_ca6b).wrapping_add(0xc2b2_ae35);
            c.bus.write8(b, ((k >> 13) as u8) | 0x11);
            b += 1;
        }
        c.bus.write32(DATA + 0x1000, DATA + 0x2000);
        c.bus
            .write32(DATA + 0x1004, 0x1234_5678 ^ seed.wrapping_mul(0x1f3b_52d5));
        c.bus.write32(DATA + 0x1008, 0x100);
        c.bus.write32(0x51_0000 - 0x5f78, DATA + 0x1000);
        get_bits_spy_on(c);
    }

    /// Gate word of the `MPEG2_Get_Bits` spy ([`get_bits_spy_on`]); the
    /// call count follows it, the log starts at `+0x10`.
    pub(crate) const GET_BITS_SPY: u32 = 0x0098_0000;
    const GET_BITS_SPY_MAGIC: u32 = 0x5350_5931;
    static GET_BITS_SPY_PREV: AtomicUsize = AtomicUsize::new(0);

    fn get_bits_spy(c: &mut Cpu) {
        if c.bus.read32(GET_BITS_SPY) == GET_BITS_SPY_MAGIC {
            let n = c.bus.read32(GET_BITS_SPY + 4);
            let p = GET_BITS_SPY + 0x10 + (n % 0x1000) * 0x18;
            for (i, r) in [S0, S1, S2, SP, RA, A0].into_iter().enumerate() {
                c.bus.write32(p + 4 * i as u32, c.g[r][0] as u32);
            }
            c.bus.write32(GET_BITS_SPY + 4, n + 1);
        }
        fakes::fall_back(c, &GET_BITS_SPY_PREV, ee::s13::f_003b1300__generated)
    }

    /// Log `s0`-`s2`, `sp`, `ra` and `a0` at every `MPEG2_Get_Bits` entry
    /// (then run the real body), so a register the callee saves on its
    /// stack is compared at each call even when a later call overwrites
    /// that stack word with the same value on both sides.
    pub(crate) fn get_bits_spy_on(c: &mut Cpu) {
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003B1300),
            get_bits_spy,
            &GET_BITS_SPY_PREV,
        );
        c.bus.write32(GET_BITS_SPY, GET_BITS_SPY_MAGIC);
    }

    /// Stream-driven fixture: the whole stream is the byte list (MSB-first),
    /// with the first 4 bytes preloaded as the buffered word and the valid
    /// count at 32, so the first start-code scan starts byte-aligned. The
    /// decoder struct past the bit buffer (the matrices at `+0x10..+0x410`
    /// and the flags after them) is prefilled distinctive non-zero, and the
    /// game image supplies the zigzag and default-matrix tables.
    pub(crate) fn mpeg2_stream_setup(c: &mut Cpu, seed: u32, bytes: &[u8]) {
        mpeg2_bitstream_setup(c, seed);
        assert!(bytes.len() >= 4);
        let mut w = 0u32;
        for i in 0..4 {
            w = (w << 8) | bytes[i] as u32;
        }
        c.bus.write32(DATA + 0x1004, w);
        c.bus.write32(DATA + 0x1008, 32);
        for (i, b) in bytes.iter().enumerate().skip(4) {
            c.bus.write8(DATA + 0x2000 + (i - 4) as u32, *b);
        }
        let mut o = 0x1010u32;
        while o < 0x1800 {
            c.bus.write32(DATA + o, 0x5a5a_0000 | o);
            o += 4;
        }
        mpeg2_game_tables(c);
    }

    /// The real game tables the header parsers read (zigzag scan at
    /// `0x44c218`, default intra matrix at `0x44c298`), over the
    /// distinctive fill of [`mpeg2_bitstream_setup`].
    pub(crate) fn mpeg2_game_tables(c: &mut Cpu) {
        let keep: Vec<u32> = (0x509400u32..0x510000)
            .step_by(4)
            .map(|w| c.bus.read32(w))
            .collect();
        elf_image(c);
        for (i, w) in (0x509400u32..0x510000).step_by(4).enumerate() {
            c.bus.write32(w, keep[i]);
        }
    }

    /// Refill rows for the header leaves: a seed-hashed stream (MSB first)
    /// with `count` valid bits in the buffered word and the bits past them
    /// zero, so `MPEG2_Flush_Buffer` refills inside the leaf and leaves the
    /// buffered word in `A0`. `fill` replaces every stream byte when given
    /// (`0x00`/`0xff` steer the leaves' flag arms).
    pub(crate) fn mpeg2_refill_setup(c: &mut Cpu, seed: u32, count: u32, fill: Option<u8>) {
        assert!((25..=32).contains(&count));
        let mut r = Rng((0x003b_1290 ^ (seed as u64).wrapping_mul(0x9e37_79b9)) | 1);
        let bytes: Vec<u8> = (0..48)
            .map(|_| fill.unwrap_or_else(|| r.next_u32() as u8))
            .collect();
        mpeg2_stream_setup(c, seed, &bytes);
        let w = c.bus.read32(DATA + 0x1004);
        c.bus
            .write32(DATA + 0x1004, w & (u64::MAX << (32 - count)) as u32);
        c.bus.write32(DATA + 0x1008, count);
    }

    /// Every row of `setup` refills in `generated`: the byte pointer at
    /// `DATA + 0x1000` ends past the stream start.
    pub(crate) fn require_refill(
        generated: ssx3_ee_rt::funcs::GuestFn,
        seeds: u32,
        setup: &dyn Fn(&mut Cpu, u32),
    ) {
        for seed in 0..seeds {
            let mut c = crate::difftest::fresh();
            setup(&mut c, seed);
            crate::difftest::run_generated(&mut c, generated);
            assert!(
                c.bus.read32(DATA + 0x1000) > DATA + 0x2000,
                "seed {seed}: no refill"
            );
        }
    }

    #[test]
    fn mpeg2_picture_coding_extension_matches() {
        let setup: &dyn Fn(&mut Cpu, u32) = &|c, seed| {
            mpeg2_bitstream_setup(c, seed);
            // The composite-display flag is the last bit read: all-zero
            // skips the extra block, all-one runs it.
            let fill = if seed % 2 == 0 {
                0x0000_0000
            } else {
                0xffff_ffff
            };
            c.bus.write32(DATA + 0x1004, fill);
            c.bus.write32(DATA + 0x1008, 0x100);
        };
        check(
            ee::s13::f_003b20b8__generated,
            mpeg2_picture_coding_extension,
            200,
            setup,
        );
        require_paths(ee::s13::f_003b20b8__generated, 200, &[617, 807], setup);
        // Refill rows: real stream, count 25-32 from the seed, all-zero,
        // all-one or hashed bytes (`seed % 4`), so the reads refill.
        let refill: &dyn Fn(&mut Cpu, u32) = &|c, seed| {
            let fill = [Some(0x00), Some(0xff), None, None][(seed % 4) as usize];
            mpeg2_refill_setup(c, seed, 25 + seed / 4 % 8, fill);
        };
        check(
            ee::s13::f_003b20b8__generated,
            mpeg2_picture_coding_extension,
            64,
            refill,
        );
        require_paths(
            ee::s13::f_003b20b8__generated,
            64,
            &[659, 673, 891, 905],
            refill,
        );
        require_refill(ee::s13::f_003b20b8__generated, 64, refill);
    }

    driven!(gen_mpeg2_sequence_header, ee::s13::f_003b14f0__generated);

    driven!(
        gen_mpeg2_quant_matrix_extension,
        ee::s13::f_003b1d58__generated
    );

    driven!(gen_mpeg2_next_start_code, ee::s13::f_003b1498__generated);

    driven!(gen_mpeg2_get_hdr, ee::s13::f_003b13d8__generated);

    driven!(
        gen_mpeg2_extension_and_user_data,
        ee::s13::f_003b1988__generated
    );
}
