//! `src/sound/bankmonitor.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::abi::r32;

use crate::call;
use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;

use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;

use crate::call::Unwound;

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
        0x002a_efa8,
        path_plat_refresh_status,
        "PATH_PlatRefreshStatus",
    ),
    (
        0x002b_25c8,
        song_instance_get_request_status,
        "SongInstance_GetRequestStatus",
    ),
    (
        0x002b_2600,
        song_instance_get_position_ms,
        "SongInstance_GetPositionMs",
    ),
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
    (0x003d_3900, path_track_queue_node, "PATH_TrackQueueNode"),
    (0x003d_3d20, path_track_advance, "PATH_TrackAdvance"),
    (
        0x003d_41a8,
        path_track_submit_queue,
        "PATH_TrackSubmitQueue",
    ),
    (0x002a_f960, speech_bank_load, "SpeechBank_Load"),
    
    
    
    
    
    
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
    (0x003c_fc30, path_execute_action, "PATH_ExecuteAction"),
    
    
    
    
    
    
    
    
    
    
    
    
    
    (
        0x002a_ec58,
        path_plat_get_track_status,
        "PATH_PlatGetTrackStatus",
    ),
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    (
        0x002b_2550,
        song_instance_get_path_status_field,
        "SongInstance_GetPathStatusField",
    ),
    
    (
        0x002b_2640,
        song_instance_get_time_remaining,
        "SongInstance_GetTimeRemaining",
    ),
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    (0x003d_0cc8, path_track_get_status, "PATH_TrackGetStatus"),
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    (0x003d_32b8, path_track_get_beat_pos, "PATH_TrackGetBeatPos"),
    
    (0x003d_4050, path_post_node_events, "PATH_PostNodeEvents"),
    (0x003d_4900, path_track_get_beat, "PATH_TrackGetBeat"),
    
    (
        0x003d_53b8,
        path_find_playing_track_id,
        "PATH_FindPlayingTrackId",
    ),
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    (0x003d_11b8, path_status_port, "PATH_status"),
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
];

/// Same-shard direct callees used above.
pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    pub(crate) use crate::game::ai::ai::callee::SPCH_FIND_BANK_TYPE;

    pub(crate) use crate::game::dirtysock::tagsunk::callee::UI_OBJECT_LOAD;

    pub(crate) use crate::game::fe::feasyncfile::callee::SND_BANK_LOAD as SND_BANK_LOAD_2;

    pub(crate) use crate::game::fe::feasyncfile::callee::SONG_INSTANCE_PICK_RANDOM_LOOP;

    pub(crate) use crate::game::fe::feasyncfile::callee::SPRINTF_6 as SPRINTF_4;

    pub(crate) use crate::game::render::bezierman::callee::SND_LOCK;
    pub(crate) use crate::game::render::bezierman::callee::SND_STATUS;
    pub(crate) use crate::game::render::bezierman::callee::SND_STREAM_INFO;
    pub(crate) use crate::game::render::bezierman::callee::SND_STREAM_POSITION;
    pub(crate) use crate::game::render::bezierman::callee::SND_SUB_STATE;
    pub(crate) use crate::game::render::bezierman::callee::SND_SUB_STATUS;
    pub(crate) use crate::game::render::bezierman::callee::SND_SUB_TIME;
    pub(crate) use crate::game::render::bezierman::callee::SND_UNLOCK;

    pub(crate) use crate::game::worldpainter::quadtree::callee::SNDSTRM_GET_REQUEST_STATUS;

    pub(crate) use crate::game::worldpainter::quadtree::callee::SONG_GET_STREAM_STATUS;

    pub const GAME_STATE_GOTO_NEXT_2: Callee = Callee {
        addr: 0x0023_3aa0,
        f: ee::s06::f_00233aa0,
    };

    pub const LOBBY_LIST_GET_AT: Callee = Callee {
        addr: 0x003e_e560,
        f: ee::s14::f_003ee560,
    };

    pub const BUDDY_MAN_CONNECT: Callee = Callee {
        addr: 0x0026_1248,
        f: ee::s06::f_00261248,
    };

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

    pub const PATH_DATA_READ_VEC3: Callee = Callee {
        addr: 0x0026_ba48,
        f: ee::s07::f_0026ba48,
    };

    pub const PATH_DATA_READ_FLOAT_2: Callee = Callee {
        addr: 0x0026_ba88,
        f: ee::s07::f_0026ba88,
    };

    pub const SCRIPT_ENGINE_GET_INSTANCE: Callee = Callee {
        addr: 0x0027_d2e8,
        f: ee::s07::f_0027d2e8,
    };



    pub const SONG_INSTANCE_GET_REQUEST_STATUS: Callee = Callee {
        addr: 0x002b_25c8,
        f: ee::s08::f_002b25c8,
    };

    pub const USTR_TO_ASCII: Callee = Callee {
        addr: 0x002c_2580,
        f: ee::s08::f_002c2580,
    };

    pub const CROWD_MAN3D_GROUP_CREATE_MESHES: Callee = Callee {
        addr: 0x0034_43a8,
        f: ee::s11::f_003443a8,
    };

    pub const TEX_MAN_FREE_TEXTURE: Callee = Callee {
        addr: 0x0036_7bc0,
        f: ee::s12::f_00367bc0,
    };

    pub const UI_LIST_COUNT: Callee = Callee {
        addr: 0x0039_79c0,
        f: ee::s13::f_003979c0,
    };

    pub const UI_MENU_SET_NAV_BUTTONS: Callee = Callee {
        addr: 0x0039_ab00,
        f: ee::s13::f_0039ab00,
    };

    pub const SECTION_ALLOCATOR_DTOR: Callee = Callee {
        addr: 0x003a_77d0,
        f: ee::s13::f_003a77d0,
    };

    pub const STREAM_FILE_RELEASE_CHUNK: Callee = Callee {
        addr: 0x003e_13e8,
        f: ee::s14::f_003e13e8,
    };

    pub const BUILTIN_DELETE_4: Callee = Callee {
        addr: 0x0031_7e50,
        f: ee::s10::f_00317e50,
    };

    pub const BE_GET_EVENT_RECORD_INDEX: Callee = Callee {
        addr: 0x0014_ab68,
        f: ee::s01::f_0014ab68,
    };

    pub const BOLTS_FREE_DB: Callee = Callee {
        addr: 0x0014_d240,
        f: ee::s01::f_0014d240,
    };
}

/// The monitor slots `PATH_PlatRefreshStatus` walks (`D_004D3E98`, 24
/// pointers) and the fields of one slot (`sMonSlot`) and its sub-streams.
pub(crate) mod monitor {

    pub const SLOTS: u64 = 24;

    pub const H: u32 = 0x0;

    pub const SUB: u32 = 0x4;

    pub const STATUS: u32 = 0xc;

    pub const F48: u32 = 0x48;

    pub const F4C: u32 = 0x4c;

    pub const F50: u32 = 0x50;

    pub const F54: u32 = 0x54;

    pub const BUSY: u32 = 0x58;

    pub const F5C: u32 = 0x5c;

    pub const F60: u32 = 0x60;

    pub const IS_MEM: u32 = 0x64;

    pub const DIRTY: u32 = 0x65;

    pub const COUNT: u32 = 0x66;

    pub const SUBS: u32 = 0x6c;

    /// `sMonSub`: size (+0x0), id, pos.
    pub const SUB_ID: u32 = 0x4;

    pub const SUB_POS: u32 = 0x8;

    pub const SUB_STRIDE: u32 = 0xc;

    /// `sStrmState` on the stack: state, a, b, c.
    pub const ST_STATE: u32 = 0x10;

    pub const ST_A: u32 = 0x14;

    pub const ST_B: u32 = 0x18;

    pub const ST_C: u32 = 0x1c;

    /// `sStrmHdr.rate` and `sStrmPos.samples` within the stack block.
    pub const HDR_RATE: u32 = 0x20;

    pub const POS_SAMPLES: u32 = 0xa0;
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

/// `void PATH_PlatRefreshStatus(int reset)` (0x2aefa8): the per-frame refresh
/// of the 24 sound-bank monitor slots: a `reset` marks every slot for
/// restart; otherwise each slot with a stream (`h >= 0`) updates its
/// in-memory or streaming state and its `f48`/`f4C`/`f60`/`dirty` fields.
pub fn path_plat_refresh_status(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 18;
        let frame = Frame::open(c, 0x170);
        let frame_sp = sp(c);
        frame.save(c, S1, 0x150);
        frame.save(c, S7, 0xf0);
        c.g[S1][0] = 0;
        frame.save(c, FP, 0xe0);
        c.g[S7][0] = u64::MAX; // -1
        frame.save(c, S0, 0x160);
        c.g[FP][0] = 1;
        frame.save(c, S2, 0x140);
        frame.save(c, S3, 0x130);
        frame.save(c, S4, 0x120);
        frame.save(c, S5, 0x110);
        frame.save(c, S6, 0x100);
        frame.save_ra(c, 0xd0);
        c.g[RA][0] = sx(0x002a_efe8);
        c.sw(frame_sp.wrapping_add(0xc0), c.g[A0][0]); // reset
        call_ptr(c, callee::SND_LOCK, 0x002a_efe8)?;
        c.g[V0][0] = 0x4d_0000;
        loop {
            // m = D_004D3E98[i]
            c.cycles += 6;
            c.g[V1][0] = sx(r32(c, V0).wrapping_add(0x3e98));
            c.g[V0][0] = sx(r32(c, S1) << 2);
            c.g[V0][0] = sx(r32(c, V0).wrapping_add(r32(c, V1)));
            c.g[S0][0] = c.lw(r32(c, V0));
            let null = c.g[S0][0] == 0;
            c.g[S6][0] = sx(r32(c, S1).wrapping_add(1));
            if !null {
                c.cycles += 3;
                c.g[V1][0] = c.lw(frame_sp.wrapping_add(0xc0));
                let restart = c.g[V1][0] != 0;
                c.g[V0][0] = 1;
                if restart {
                    c.cycles += 3;
                    let m = r32(c, S0);
                    c.sw(m.wrapping_add(monitor::F60), 0);
                    c.sb(m.wrapping_add(monitor::DIRTY), c.g[V0][0]);
                } else {
                    let m = r32(c, S0);
                    // The negative-sub path stores `f48` itself and leaves by
                    // `b_2af29c`, skipping the shared tail's store and cycle.
                    let mut stored48 = false;
                    'body: {
                        // The slot's working values: f60, f48, f4C.
                        c.cycles += 6;
                        c.g[A0][0] = c.lw(m.wrapping_add(monitor::H));
                        c.g[S5][0] = sx(0xffff_fff8); // -8
                        c.g[S4][0] = 0;
                        c.g[S2][0] = 0;
                        let no_stream = (c.g[A0][0] as i64) < 0;
                        c.sw(m.wrapping_add(monitor::BUSY), c.g[FP][0]);
                        if no_stream {
                            break 'body;
                        }
                        c.cycles += 3;
                        c.g[V0][0] = Addr(m.wrapping_add(monitor::IS_MEM)).lb(c);
                        let in_memory = c.g[V0][0] != 0;
                        if !in_memory {
                            // Streaming state machine: stream info, then each
                            // sub-stream's state, then the slot status.
                            c.cycles += 9;
                            c.g[RA][0] = sx(0x002a_f134);
                            c.g[A1][0] = c.g[SP][0];
                            call_ptr(c, callee::SND_STREAM_INFO, 0x002a_f134)?;
                            c.sw(m.wrapping_add(monitor::F50), 0);
                            c.g[S5][0] = c.g[V0][0]; // f60
                            c.g[V1][0] = Addr(m.wrapping_add(monitor::COUNT)).lb(c);
                            c.g[V0][0] = c.lw(frame_sp);
                            c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[V1][0] as i64)) as u64;
                            if c.g[V0][0] == 0 {
                                c.sw(m.wrapping_add(monitor::BUSY), 0);
                            }
                            c.cycles += 3;
                            c.g[V0][0] = Addr(m.wrapping_add(monitor::COUNT)).lb(c);
                            let none = (c.g[V0][0] as i64) <= 0;
                            c.g[S3][0] = 0; // j
                            if !none {
                                c.cycles += 1;
                                c.g[S1][0] = 0; // j * 0xc
                                loop {
                                    'sub: {
                                        c.cycles += 8;
                                        c.g[V0][0] = c.lw(m.wrapping_add(monitor::SUBS));
                                        c.g[V0][0] = sx(r32(c, S1).wrapping_add(r32(c, V0)));
                                        c.sw(r32(c, V0).wrapping_add(monitor::SUB_POS), 0);
                                        c.g[V1][0] = c.lw(m.wrapping_add(monitor::SUBS));
                                        c.g[V1][0] = sx(r32(c, S1).wrapping_add(r32(c, V1)));
                                        c.g[A0][0] = c.lw(r32(c, V1).wrapping_add(monitor::SUB_ID));
                                        if (c.g[A0][0] as i64) < 0 {
                                            c.g[V0][0] = Addr(m.wrapping_add(monitor::COUNT)).lb(c);
                                            break 'sub;
                                        }
                                        c.cycles += 5;
                                        c.g[RA][0] = sx(0x002a_f188);
                                        c.g[A1][0] = sx(frame_sp.wrapping_add(monitor::ST_STATE));
                                        call_ptr(c, callee::SND_SUB_STATE, 0x002a_f188)?;
                                        let state = c.lw(frame_sp.wrapping_add(monitor::ST_STATE));
                                        c.g[V1][0] = state;
                                        // `switch (state)`: 1 plays the
                                        // sub-stream to its end, 0 and 2
                                        // advance it by st.a/st.b, anything
                                        // else drops it.
                                        let mut store = false;
                                        if state == 1 {
                                            c.cycles += 18;
                                            c.g[V0][0] = c.lw(m.wrapping_add(monitor::SUBS));
                                            c.g[V0][0] = sx(r32(c, S1).wrapping_add(r32(c, V0)));
                                            c.g[V1][0] = c.lw(r32(c, V0));
                                            c.sw(
                                                r32(c, V0).wrapping_add(monitor::SUB_POS),
                                                c.g[V1][0],
                                            );
                                            c.g[A1][0] = c.lw(m.wrapping_add(monitor::SUBS));
                                            c.g[V1][0] = c.lw(m.wrapping_add(monitor::F54));
                                            c.g[A1][0] = sx(r32(c, S1).wrapping_add(r32(c, A1)));
                                            c.g[A0][0] = c.lw(m.wrapping_add(monitor::F50));
                                            c.g[V0][0] = c.lw(r32(c, A1));
                                            c.g[V1][0] = sx(r32(c, V1).wrapping_add(r32(c, V0)));
                                            c.sw(m.wrapping_add(monitor::F54), c.g[V1][0]);
                                            c.g[V0][0] = c.lw(frame_sp.wrapping_add(monitor::ST_C));
                                            c.sw(m.wrapping_add(monitor::BUSY), 0);
                                            c.g[A0][0] = sx(r32(c, A0).wrapping_add(r32(c, V0)));
                                            c.sw(m.wrapping_add(monitor::F50), c.g[A0][0]);
                                            c.g[V0][0] =
                                                c.lw(r32(c, A1).wrapping_add(monitor::SUB_ID));
                                            c.sw(m.wrapping_add(monitor::F5C), c.g[V0][0]);
                                        } else {
                                            c.cycles += 2;
                                            if state == 0 || state == 2 {
                                                c.cycles += 2;
                                                c.g[S4][0] =
                                                    c.lw(frame_sp.wrapping_add(monitor::ST_A));
                                                store = true;
                                            } else {
                                                // b_2af1ac's exit, the else,
                                                // then the default block.
                                                c.cycles += 2;
                                                c.cycles += 2;
                                                c.g[V0][0] = c.lw(m.wrapping_add(monitor::SUBS));
                                                c.cycles += 2;
                                                c.g[V0][0] =
                                                    sx(r32(c, S1).wrapping_add(r32(c, V0)));
                                                c.sw(
                                                    r32(c, V0).wrapping_add(monitor::SUB_ID),
                                                    c.g[S7][0],
                                                );
                                            }
                                        }
                                        if store {
                                            // st.b, falling back to the
                                            // sub-stream's size when both
                                            // are zero.
                                            c.cycles += 2;
                                            c.g[S2][0] = c.lw(frame_sp.wrapping_add(monitor::ST_B));
                                            if c.g[S4][0] != 0 {
                                                c.cycles += 1;
                                                c.g[V0][0] = c.lw(m.wrapping_add(monitor::SUBS));
                                            } else {
                                                c.cycles += 2;
                                                c.g[V0][0] = c.lw(m.wrapping_add(monitor::SUBS));
                                                if c.g[S2][0] == 0 {
                                                    c.cycles += 3;
                                                    c.g[S4][0] = c.g[S2][0];
                                                    c.g[V0][0] =
                                                        sx(r32(c, S1).wrapping_add(r32(c, V0)));
                                                    c.g[S2][0] = c.lw(r32(c, V0));
                                                    c.cycles += 1;
                                                    c.g[V0][0] =
                                                        c.lw(m.wrapping_add(monitor::SUBS));
                                                }
                                            }
                                            c.cycles += 14;
                                            c.g[V0][0] = sx(r32(c, S1).wrapping_add(r32(c, V0)));
                                            c.sw(
                                                r32(c, V0).wrapping_add(monitor::SUB_POS),
                                                c.g[S2][0],
                                            );
                                            c.g[V1][0] = c.lw(m.wrapping_add(monitor::F54));
                                            c.g[A0][0] = c.lw(m.wrapping_add(monitor::F50));
                                            c.g[V1][0] = sx(r32(c, V1).wrapping_add(r32(c, S2)));
                                            c.sw(m.wrapping_add(monitor::F54), c.g[V1][0]);
                                            c.g[V0][0] = c.lw(frame_sp.wrapping_add(monitor::ST_C));
                                            c.g[A0][0] = sx(r32(c, A0).wrapping_add(r32(c, V0)));
                                            c.sw(m.wrapping_add(monitor::F50), c.g[A0][0]);
                                            c.g[V0][0] = c.lw(frame_sp.wrapping_add(monitor::ST_C));
                                            c.g[V1][0] = c.lw(frame_sp.wrapping_add(monitor::ST_B));
                                            c.g[V0][0] =
                                                ((c.g[V0][0] as i64) < (c.g[V1][0] as i64)) as u64;
                                            if c.g[V0][0] != 0 {
                                                c.sw(m.wrapping_add(monitor::BUSY), 0);
                                            }
                                            c.cycles += 5;
                                            c.g[V0][0] = c.lw(m.wrapping_add(monitor::SUBS));
                                            c.g[V0][0] = sx(r32(c, S1).wrapping_add(r32(c, V0)));
                                            c.g[V1][0] =
                                                c.lw(r32(c, V0).wrapping_add(monitor::SUB_ID));
                                            c.sw(m.wrapping_add(monitor::F5C), c.g[V1][0]);
                                        }
                                        // Every path but the dropped
                                        // sub-stream reloads the sub count
                                        // here (the switch's exit).
                                        c.cycles += 1;
                                        c.g[V0][0] = Addr(m.wrapping_add(monitor::COUNT)).lb(c);
                                    }
                                    // The sub-stream loop's tail.
                                    c.cycles += 4;
                                    c.g[S3][0] = sx(r32(c, S3).wrapping_add(1));
                                    c.g[V0][0] = ((c.g[S3][0] as i64) < (c.g[V0][0] as i64)) as u64;
                                    let more = c.g[V0][0] != 0;
                                    c.g[S1][0] = sx(r32(c, S1).wrapping_add(monitor::SUB_STRIDE));
                                    if !more {
                                        break;
                                    }
                                    if event_due(c) {
                                        deliver_event_here(c, 0x002a_f160);
                                    }
                                }
                            }
                            c.cycles += 3;
                            c.g[RA][0] = sx(0x002a_f294);
                            c.g[A0][0] = c.lw(m);
                            call_ptr(c, callee::SND_STATUS, 0x002a_f294)?;
                            c.sw(m.wrapping_add(monitor::STATUS), c.g[V0][0]);
                            break 'body;
                        }

                        // In-memory stream: skip a negative sub or a sub
                        // stream that is gone.
                        c.cycles += 3;
                        c.g[A1][0] = c.lw(m.wrapping_add(monitor::SUB));
                        if (c.g[A1][0] as i64) < 0 {
                            c.sw(m.wrapping_add(monitor::F48), c.g[S4][0]);
                            stored48 = true;
                            break 'body;
                        }
                        c.cycles += 4;
                        c.g[V0][0] = c.lw(m.wrapping_add(monitor::SUBS));
                        c.g[V1][0] = c.lw(r32(c, V0).wrapping_add(monitor::SUB_ID));
                        let gone = (c.g[V1][0] as i64) < 0;
                        c.g[A2][0] = sx(frame_sp.wrapping_add(0x20)); // header
                        if gone {
                            break 'body;
                        }
                        c.cycles += 6;
                        c.g[A3][0] = sx(frame_sp.wrapping_add(0x30)); // buffer
                        c.g[RA][0] = sx(0x002a_f06c);
                        c.g[T0][0] = sx(frame_sp.wrapping_add(monitor::POS_SAMPLES));
                        call_ptr(c, callee::SND_STREAM_POSITION, 0x002a_f06c)?;
                        c.g[S5][0] = c.g[V0][0];
                        let failed = (c.g[S5][0] as i64) < 0;
                        c.g[V0][0] = c.lw(m.wrapping_add(monitor::SUBS));
                        if !failed {
                            c.cycles += 5;
                            c.g[RA][0] = sx(0x002a_f080);
                            c.g[A0][0] = c.lw(r32(c, V0).wrapping_add(monitor::SUB_ID));
                            call_ptr(c, callee::SND_SUB_TIME, 0x002a_f080)?;
                            c.g[S2][0] = c.g[V0][0];
                            let ok = (c.g[S2][0] as i64) >= 0;
                            c.g[V0][0] = 0xa;
                            if !ok {
                                c.cycles += 4;
                                c.g[V0][0] = c.lw(m.wrapping_add(monitor::SUBS));
                                c.g[S2][0] = 0;
                                c.sw(r32(c, V0).wrapping_add(monitor::SUB_ID), c.g[S7][0]);
                                break 'body;
                            }
                            // f4C = time * 10; f48 = ms(samples / rate) - f4C.
                            c.cycles += 3;
                            c.g[A0][0] = c.lw(frame_sp.wrapping_add(monitor::POS_SAMPLES));
                            let negative = (c.g[A0][0] as i64) < 0;
                            c.mult(0, S2, S2, V0);
                            if negative {
                                c.cycles += 7;
                                c.g[V1][0] = sx(r32(c, A0) >> 1);
                                c.g[V0][0] = c.g[A0][0] & 0x1;
                                c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                                c.mtc1(2, 2);
                                c.cvt_s_w(2, 2);
                                c.add_s(2, 2, 2);
                            } else {
                                c.cycles += 4;
                                c.mtc1(4, 2);
                                c.cvt_s_w(2, 2);
                            }
                            c.g[V0][0] = Addr(frame_sp.wrapping_add(monitor::HDR_RATE)).lhu(c);
                            c.cycles += 10;
                            c.g[AT][0] = 0x447a_0000;
                            c.mtc1(1, 1); // f1 = 1000.0
                            c.mtc1(2, 0); // f0 = the rate
                            c.cvt_s_w(0, 0);
                            c.div_s(0, 2, 0);
                            c.mul_s(0, 0, 1);
                            c.cvt_w_s(1, 0);
                            c.mfc1(2, 1);
                            c.g[S4][0] = sx(r32(c, V0).wrapping_sub(r32(c, S2)));
                            c.g[V0][0] = c.lw(m.wrapping_add(monitor::SUBS));
                        }
                        // The sub-stream's position, size, status and id.
                        c.cycles += 12;
                        c.g[S6][0] = sx(r32(c, S1).wrapping_add(1));
                        c.sw(r32(c, V0).wrapping_add(monitor::SUB_POS), c.g[S2][0]);
                        c.g[V1][0] = c.lw(m.wrapping_add(monitor::SUBS));
                        c.g[V0][0] = c.lw(r32(c, V1));
                        c.sw(m.wrapping_add(monitor::F50), c.g[V0][0]);
                        c.g[RA][0] = sx(0x002a_f118);
                        c.g[A0][0] = c.lw(r32(c, V1).wrapping_add(monitor::SUB_ID));
                        call_ptr(c, callee::SND_SUB_STATUS, 0x002a_f118)?;
                        c.sw(m.wrapping_add(monitor::STATUS), c.g[V0][0]);
                        c.g[V0][0] = c.lw(m.wrapping_add(monitor::SUBS));
                        c.g[V1][0] = c.lw(r32(c, V0).wrapping_add(monitor::SUB_ID));
                        c.sw(m.wrapping_add(monitor::F5C), c.g[V1][0]);
                        break 'body;
                    }
                    // done: the slot's working values and its dirty flag.
                    if !stored48 {
                        c.cycles += 1;
                        c.sw(m.wrapping_add(monitor::F48), c.g[S4][0]);
                    }
                    c.cycles += 3;
                    c.sw(m.wrapping_add(monitor::F4C), c.g[S2][0]);
                    c.sw(m.wrapping_add(monitor::F60), c.g[S5][0]);
                    c.sb(m.wrapping_add(monitor::DIRTY), 0);
                }
            }
            // The next slot.
            c.cycles += 4;
            c.g[S1][0] = c.g[S6][0];
            c.g[V0][0] = ((c.g[S1][0] as i64) < monitor::SLOTS as i64) as u64;
            let more = c.g[V0][0] != 0;
            c.g[V0][0] = 0x4d_0000;
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x002a_eff0);
            }
        }
        c.cycles += 14;
        c.g[RA][0] = sx(0x002a_f2c0);
        call_ptr(c, callee::SND_UNLOCK, 0x002a_f2c0)?;
        frame.restore(c, S0, 0x160);
        frame.restore(c, S1, 0x150);
        frame.restore(c, S2, 0x140);
        frame.restore(c, S3, 0x130);
        frame.restore(c, S4, 0x120);
        frame.restore(c, S5, 0x110);
        frame.restore(c, S6, 0x100);
        frame.restore(c, S7, 0xf0);
        frame.restore(c, FP, 0xe0);
        frame.restore_ra(c, 0xd0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Music player.

// ---------------------------------------------------------------------------
// Track slots.

/// `void* SongInstance_GetRequestStatus(SongInstance* s, sRequestStatus* v)`
/// (0x2b25c8): fill in the song's stream status, then ask the stream driver
/// for its request status.
pub fn song_instance_get_request_status(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 13;
        let frame = Frame::open(c, 0x30);
        frame.save(c, S0, 0x20);
        let v = c.g[A1][0];
        c.g[S0][0] = v;
        frame.save_ra(c, 0x10);
        c.g[A1][0] = sx(frame.at(c, 0));
        callee::SONG_GET_STREAM_STATUS.call(c, 0x002b_25e0)?;
        c.g[A0][0] = Addr(frame.at(c, 4)).lw(c);
        c.g[A1][0] = c.g[S0][0];
        call_ptr(c, callee::SNDSTRM_GET_REQUEST_STATUS, 0x002b_25ec)?;
        frame.restore(c, S0, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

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

/// `float SongInstance_GetPositionMs(SongInstance* self)` (0x2b2600): the
/// playback position when the request status is the "playing" kind (2),
/// else 0.
pub fn song_instance_get_position_ms(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 8;
        let frame = Frame::open(c, 0x20);
        frame.save_ra(c, 0x10);
        c.g[A1][0] = c.g[SP][0];
        callee::SONG_INSTANCE_GET_REQUEST_STATUS.call(c, 0x002b_2610)?;
        c.g[V1][0] = Addr(sp(c)).lw(c);
        c.g[V0][0] = 2;
        let playing = c.g[V1][0] == c.g[V0][0];
        frame.restore_ra(c, 0x10);
        if playing {
            c.cycles += 3;
            c.g[V0][0] = Addr(sp(c)).off(4).lw(c);
            c.mtc1(2, 0);
            c.cvt_s_w(0, 0);
        } else {
            c.cycles += 3;
            c.mtc1(0, 0);
        }
        c.cycles += 2;
        leave(c, 0x20);
        Ok(())
    })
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
// PATH_TrackSubmitQueue (0x3d41a8)
// ---------------------------------------------------------------------------

/// `PathSystem* g_pathSystem` (`*0x44f420`): `+0` the index of the master
/// (beat) track or -1, `+0x58` the track table, `+0x34` the node array,
/// `+0x38` the node index table (`short`s), `+0x50` the sample table
/// (8-byte entries: `{ s5 value, length }`).
pub(crate) const PTS_PATH_SYS: u32 = 0x0044_f420;

/// `int g_pathTime` (`0x44f438`), the music clock.
pub(crate) const PTS_TIME: u32 = 0x0044_f438;

/// `int g_pathLastSyncQueue` (`0x44f79c`): when a synced track last queued.
#[cfg(test)]
pub(crate) const PTS_LAST_SYNC: u32 = 0x0044_f79c;

/// `double` volume scale at `0x495b98`.
pub(crate) const PTS_VOLUME_SCALE: u32 = 0x0049_5b98;

/// Track fields.
pub(crate) const PTS_VOLUME: u32 = 0x04;

pub(crate) const PTS_FLAGS: u32 = 0x20;

pub(crate) const PTS_LOOPING: u32 = 0x2f;

pub(crate) const PTS_NEXT_NODE: u32 = 0x30;

pub(crate) const PTS_GAIN: u32 = 0x34;

pub(crate) const PTS_NODE: u32 = 0x36;

pub(crate) const PTS_LENGTH: u32 = 0x40;

pub(crate) const PTS_BEAT_LENGTH: u32 = 0x44;

pub(crate) const PTS_START: u32 = 0x48;

pub(crate) const PTS_IDLE_SINCE: u32 = 0x4c;

pub(crate) const PTS_PLAT_TRACK: u32 = 0x54;

pub(crate) const PTS_HANDLE: u32 = 0x58;

pub(crate) const PTS_QUEUE_STATE: u32 = 0x5c;

pub(crate) const PTS_HISTORY: u32 = 0xfc;

pub(crate) const PTS_RESYNC: u32 = 0x10c;

/// `PATH_PlatGetQueuedEntryValue(track, i)` (through the table).
pub(crate) const PTS_GET_QUEUED: u32 = 0x002a_eaa8;

/// `PATH_PlatGetTrackVolume(track)`.
pub(crate) const PTS_GET_VOLUME: u32 = 0x002a_f428;

/// `PATH_PlatQueue(track, ...)`.
pub(crate) const PTS_PLAT_QUEUE: u32 = 0x002a_e7a8;

pub(crate) const PTS_FLOATSIDF: u32 = 0x0041_2550;

pub(crate) const PTS_MULDF3: u32 = 0x0041_1fd8;

pub(crate) const PTS_FIXDFSI: u32 = 0x0041_2608;

pub(crate) const PTS_CALC_REPEAT: Callee = Callee {
    addr: 0x003d_3658,
    f: ee::s14::PATH_CalcNodeRepeatCount,
};

pub(crate) const PTS_GET_BEAT_POS: Callee = Callee {
    addr: 0x003d_32b8,
    f: ee::s14::PATH_TrackGetBeatPos,
};

#[inline(always)]
pub(crate) fn pts_srl(v: u64, n: u32) -> u64 {
    sx((v as u32) >> n)
}

#[inline(always)]
pub(crate) fn pts_sra(v: u64, n: u32) -> u64 {
    sx(((v as u32) as i32 >> n) as u32)
}

#[inline(always)]
pub(crate) fn pts_sll(v: u64, n: u32) -> u64 {
    sx((v as u32) << n)
}

#[inline(always)]
pub(crate) fn pts_addu(a: u64, b: u64) -> u64 {
    sx((a as u32).wrapping_add(b as u32))
}

#[inline(always)]
pub(crate) fn pts_at(c: &Cpu, r: usize, off: u32) -> u32 {
    r32(c, r).wrapping_add(off)
}

/// The argument setup shared by the three `PATH_PlatQueue` calls (`t2`
/// already holds the track flags): `(plat track, s7 mode, &queue state,
/// s5 sample value, length, (s8)volume, repeat count, 0)`.
pub(crate) fn pts_queue_args(c: &mut Cpu, load_length: bool) {
    c.g[T1][0] = pts_sll(c.g[S2][0], 24);
    c.g[A1][0] = c.g[S7][0];
    c.g[T2][0] = pts_sll(c.g[T2][0], 23);
    c.g[A0][0] = c.lw(pts_at(c, S1, PTS_PLAT_TRACK));
    if load_length {
        c.g[T0][0] = c.lw(pts_at(c, S1, PTS_LENGTH));
    }
    c.g[A3][0] = c.g[S5][0];
    c.g[T1][0] = pts_sra(c.g[T1][0], 24);
    c.g[T2][0] = pts_sra(c.g[T2][0], 27);
    c.g[A2][0] = pts_addu(c.g[S1][0], PTS_QUEUE_STATE as u64);
    c.g[T3][0] = 0;
}

/// How the synced part of [`path_track_submit_queue`] ended.
pub(crate) enum PtsSynced {
    /// The next node does not sync: queue at once (`t2` = flags).
    Unsynced,
    /// Return `v0` (-9999: wait) now.
    Return,
    /// Too early to queue (idle time cleared).
    Wait,
    /// Queued on the voice.
    Queued,
}

/// `PATH_TrackGetBeatPos` failed: no beat (`pos.beat = 0`, `pos.next = -1`).
pub(crate) fn pts_no_beat(c: &mut Cpu) {
    c.g[V0][0] = 0xffff_ffff_ffff_0000;
    c.sw(sp(c).wrapping_add(0x24), 0);
    c.g[V0][0] |= 0xffff;
    c.sw(pts_at(c, S0, 0x10), c.g[V0][0]);
}

/// A looping track that follows the master track `s4` (`a0` = 0x100): if
/// the next node syncs (mode 0x100/0x200/0x300 in its `+8`), split the
/// lengths by the node's beats and bars, line the start (`+0x48`) up with
/// the master's beat position, and queue once half a length has passed
/// since the last synced queue.
pub(crate) fn pts_synced(c: &mut Cpu) -> Result<PtsSynced, Unwound> {
    c.cycles += 5;
    c.g[V0][0] = c.lw(pts_at(c, S1, PTS_NEXT_NODE));
    c.g[V1][0] = c.lw(pts_at(c, V0, 0x8));
    c.g[V1][0] &= 0x300;
    let mut synced = c.g[V1][0] == c.g[A0][0];
    c.g[V0][0] = 0x200;
    if !synced {
        c.cycles += 2;
        synced = c.g[V1][0] == c.g[V0][0];
        c.g[V0][0] = 0x300;
        if !synced {
            c.cycles += 2;
            if c.g[V1][0] != c.g[V0][0] {
                c.g[T2][0] = c.lw(pts_at(c, S1, PTS_FLAGS));
                return Ok(PtsSynced::Unsynced);
            }
        }
    }

    // Beat length /= beats (node +4 bits 20..23); length /= beats * bars.
    c.cycles += 5;
    c.g[V1][0] = c.lw(pts_at(c, S3, 0x4));
    c.g[V0][0] = 0xf00000;
    c.g[V0][0] &= c.g[V1][0];
    let no_beats = c.g[V0][0] == 0;
    c.g[V0][0] = pts_srl(c.g[V1][0], 20);
    if !no_beats {
        c.cycles += 4;
        c.g[V1][0] = c.lw(pts_at(c, S1, PTS_BEAT_LENGTH));
        c.g[V0][0] &= 0xf;
        c.cycles += 4;
        c.divu(0, V1, V0);
        c.g[V1][0] = c.lo[0];
        c.sw(pts_at(c, S1, PTS_BEAT_LENGTH), c.g[V1][0]);
        c.g[V1][0] = c.lw(pts_at(c, S3, 0x4));
    }
    c.cycles += 4;
    c.g[V0][0] = 0xf000000;
    c.g[V0][0] &= c.g[V1][0];
    let no_bars = c.g[V0][0] == 0;
    c.g[A0][0] = pts_srl(c.g[V1][0], 20);
    if !no_bars {
        c.cycles += 8;
        c.g[V0][0] = pts_srl(c.g[V1][0], 24) & 0xf;
        c.g[A0][0] &= 0xf;
        c.mult(0, V0, V0, A0);
        c.g[V1][0] = c.lw(pts_at(c, S1, PTS_LENGTH));
        c.divu(0, V1, V0);
        c.cycles += 2;
        c.g[V1][0] = c.lo[0];
        c.sw(pts_at(c, S1, PTS_LENGTH), c.g[V1][0]);
    }

    'queue_check: {
        'set_start: {
            'repeated: {
                c.cycles += 2;
                if c.g[FP][0] != 0 {
                    c.g[V0][0] = c.lw(pts_at(c, S1, PTS_NEXT_NODE));
                    break 'repeated;
                }
                'fresh: {
                    c.cycles += 3;
                    c.g[A0][0] = c.lw(pts_at(c, S1, PTS_RESYNC));
                    c.g[V1][0] = 0x450000;
                    if c.g[A0][0] == 0 {
                        break 'fresh;
                    }
                    // A pending resync: wait until it is due.
                    c.cycles += 5;
                    c.g[V0][0] = c.lw(PTS_TIME);
                    c.g[V0][0] = pts_addu(c.g[V0][0], 5);
                    c.g[V0][0] = (c.g[A0][0] < c.g[V0][0]) as u64;
                    c.g[FP][0] = c.g[V1][0];
                    if c.g[V0][0] == 0 {
                        c.cycles += 2;
                        c.g[V0][0] = 0xffff_ffff_ffff_d8f1;
                        return Ok(PtsSynced::Return);
                    }
                    c.cycles += 7;
                    c.g[S0][0] = pts_addu(c.g[SP][0], 0x20);
                    c.sw(pts_at(c, S1, PTS_RESYNC), 0);
                    c.g[A0][0] = c.g[S4][0];
                    c.g[A1][0] = c.g[S0][0];
                    PTS_GET_BEAT_POS.call(c, 0x003d_4510)?;
                    let found = (c.g[V0][0] as i64) >= 0;
                    c.g[V0][0] = c.lw(sp(c).wrapping_add(0x24));
                    if !found {
                        c.cycles += 5;
                        pts_no_beat(c);
                        c.g[V0][0] = c.lw(sp(c).wrapping_add(0x24));
                    }
                    // Next beat, or the one after if past half a beat.
                    c.cycles += 11;
                    c.g[A1][0] = c.lw(sp(c).wrapping_add(0x30));
                    c.g[V1][0] = pts_srl(c.g[V0][0], 31);
                    c.g[A0][0] = c.lw(r32(c, FP).wrapping_sub(0xbc8));
                    c.g[V1][0] = pts_addu(c.g[V0][0], c.g[V1][0]);
                    c.g[V1][0] = pts_sra(c.g[V1][0], 1);
                    c.g[V0][0] = pts_addu(c.g[A1][0], c.g[V0][0]);
                    c.g[V1][0] = ((c.g[V1][0] as i64) < (c.g[A1][0] as i64)) as u64;
                    if c.g[V1][0] == 0 {
                        c.g[A1][0] = c.g[V0][0];
                    }
                    c.g[A0][0] = pts_addu(c.g[A1][0], c.g[A0][0]);
                    c.sw(pts_at(c, S1, PTS_START), c.g[A0][0]);
                    break 'queue_check;
                }
                c.cycles += 6;
                c.g[S0][0] = pts_addu(c.g[SP][0], 0x20);
                c.g[A0][0] = c.g[S4][0];
                c.g[A1][0] = c.g[S0][0];
                PTS_GET_BEAT_POS.call(c, 0x003d_4568)?;
                if (c.g[V0][0] as i64) < 0 {
                    c.cycles += 5;
                    pts_no_beat(c);
                }
                c.g[V0][0] = c.lw(pts_at(c, S1, PTS_LENGTH));
                c.cycles += 7;
                c.g[A1][0] = c.lw(sp(c).wrapping_add(0x30));
                c.g[V1][0] = pts_srl(c.g[V0][0], 31);
                c.g[V0][0] = pts_addu(c.g[V0][0], c.g[V1][0]);
                c.g[V0][0] = pts_sra(c.g[V0][0], 1);
                c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[A1][0] as i64)) as u64;
                let late = c.g[V0][0] != 0;
                c.g[A0][0] = c.lw(sp(c).wrapping_add(0x24));
                if !late {
                    c.cycles += 2;
                    c.g[A1][0] = pts_addu(c.g[A1][0], c.g[A0][0]);
                }
                break 'set_start;
            }
            // Repeated node (v0 = next node): by its sync mode.
            'mode_200: {
                'free: {
                    c.cycles += 5;
                    c.g[A0][0] = 0x100;
                    c.g[V1][0] = c.lw(pts_at(c, V0, 0x8));
                    c.g[V1][0] &= 0x300;
                    let m100 = c.g[V1][0] == c.g[A0][0];
                    c.g[V0][0] = 0x300;
                    if m100 {
                        break 'free;
                    }
                    c.cycles += 2;
                    let not300 = c.g[V1][0] != c.g[V0][0];
                    c.g[V0][0] = 0x200;
                    if not300 {
                        break 'mode_200;
                    }
                }
                // Resync later: at the repeat's end, rounded down to 10.
                c.cycles += 11;
                c.g[V0][0] = 0x450000;
                c.g[A1][0] = c.lw(sp(c).wrapping_add(0x10));
                c.g[V1][0] = c.lw(PTS_TIME);
                c.g[A0][0] = 0xa;
                c.sw(pts_at(c, S1, PTS_START), 0);
                c.g[V0][0] = 0xffff_ffff_ffff_d8f1;
                c.g[V1][0] = pts_addu(c.g[A1][0], c.g[V1][0]);
                c.divu(0, V1, A0);
                c.sw(pts_at(c, S1, PTS_RESYNC), c.g[V1][0]);
                c.cycles += 4;
                c.g[A1][0] = c.hi[0];
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(c.g[A1][0] as u32));
                c.sw(pts_at(c, S1, PTS_RESYNC), c.g[V1][0]);
                return Ok(PtsSynced::Return);
            }
            c.cycles += 2;
            let not200 = c.g[V1][0] != c.g[V0][0];
            c.g[FP][0] = 0x450000;
            if not200 {
                break 'queue_check;
            }
            c.cycles += 2;
            let ahead = (c.g[S6][0] as i64) >= 0;
            c.g[A1][0] = c.lw(sp(c).wrapping_add(0x10));
            if !ahead {
                c.cycles += 5;
                c.g[V0][0] = c.lw(sp(c).wrapping_add(0x4));
                c.g[S6][0] = sx(0u32.wrapping_sub(c.g[S6][0] as u32));
                c.g[V1][0] = c.lw(sp(c).wrapping_add(0x10));
                c.mult(0, V0, S6, V0);
                c.g[A1][0] = pts_addu(c.g[V1][0], c.g[V0][0]);
            }
        }
        // start = now + a1
        c.cycles += 5;
        c.g[V1][0] = 0x450000;
        c.g[V0][0] = c.lw(PTS_TIME);
        c.g[FP][0] = c.g[V1][0];
        c.g[V0][0] = pts_addu(c.g[V0][0], c.g[A1][0]);
        c.sw(pts_at(c, S1, PTS_START), c.g[V0][0]);
    }

    // Queue once half a length has passed since the last synced queue.
    c.cycles += 9;
    c.g[S0][0] = 0x450000;
    c.g[V0][0] = c.lw(r32(c, FP).wrapping_sub(0xbc8));
    c.g[A0][0] = c.lw(r32(c, S0).wrapping_sub(0x864));
    c.g[T0][0] = c.lw(pts_at(c, S1, PTS_LENGTH));
    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[A0][0] as u32));
    c.g[V1][0] = pts_srl(c.g[T0][0], 1);
    c.g[V0][0] = (c.g[V0][0] < c.g[V1][0]) as u64;
    if c.g[V0][0] != 0 {
        c.sw(pts_at(c, S1, PTS_IDLE_SINCE), 0);
        return Ok(PtsSynced::Wait);
    }
    c.cycles += 17;
    c.g[T2][0] = c.lw(pts_at(c, S1, PTS_FLAGS));
    c.g[V0][0] = 1;
    pts_queue_args(c, false);
    c.sw(sp(c).wrapping_add(0x44), c.g[V0][0]);
    call_ptr(c, PTS_PLAT_QUEUE, 0x003d_4690)?;
    c.g[V1][0] = c.lw(r32(c, FP).wrapping_sub(0xbc8));
    c.sw(pts_at(c, S1, PTS_HANDLE), c.g[V0][0]);
    c.sw(r32(c, S0).wrapping_sub(0x864), c.g[V1][0]);
    Ok(PtsSynced::Queued)
}

/// `int PATH_TrackSubmitQueue(PathTrack* track)` (0x3d41a8): queues the
/// track's current node on its platform voice. A track with no node is
/// reset (`-1` handle, `0` returned). Otherwise it sums the voice's queued
/// entries, works out the repeat count of the node (looping tracks), the
/// volume (`track->volume * scale * track->gain`, or the voice's own when
/// negative), the node's length and sample, and either queues at once or,
/// for a looping track synced to the master track, lines the start up with
/// the master's beat (returning -9999 when it must wait). A queued entry is
/// recorded in the track's 16-entry history ring. Returns the voice handle.
pub fn path_track_submit_queue(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 21;
        let frame = Frame::open(c, 0xf0);
        c.g[V0][0] = 0x450000;
        frame.save(c, S1, 0xd0);
        frame.save(c, S4, 0xa0);
        c.g[S1][0] = c.g[A0][0];
        frame.save(c, S6, 0x80);
        c.g[S4][0] = 0;
        frame.save(c, S7, 0x70);
        c.g[S6][0] = 0;
        frame.save(c, FP, 0x60);
        c.g[S7][0] = 0;
        frame.save(c, S0, 0xe0);
        c.g[FP][0] = 0;
        frame.save(c, S2, 0xc0);
        frame.save(c, S3, 0xb0);
        frame.save(c, S5, 0x90);
        frame.save_ra(c, 0x50);
        // The master track (if any).
        c.g[V1][0] = c.lw(PTS_PATH_SYS);
        c.g[V0][0] = c.lw(r32(c, V1));
        c.sw(sp(c).wrapping_add(0x44), 0);
        if (c.g[V0][0] as i64) >= 0 {
            c.cycles += 3;
            c.g[V0][0] = pts_sll(c.g[V0][0], 2);
            c.g[V0][0] = pts_addu(c.g[V1][0], c.g[V0][0]);
            c.g[S4][0] = c.lw(pts_at(c, V0, 0x58));
        }

        'ret: {
            'tail: {
                c.cycles += 3;
                c.g[V0][0] = c.lh(pts_at(c, S1, PTS_NODE));
                c.g[S2][0] = 0;
                if (c.g[V0][0] as i64) < 0 {
                    // No node: reset the track.
                    c.cycles += 10;
                    c.g[V0][0] = c.lw(pts_at(c, S1, PTS_FLAGS));
                    c.g[V1][0] = 0xffff_ffff_ffff_fe0f;
                    c.g[A0][0] = u64::MAX;
                    c.sw(pts_at(c, S1, PTS_NEXT_NODE), 0);
                    c.g[V0][0] &= c.g[V1][0];
                    c.sh(pts_at(c, S1, PTS_NODE), c.g[A0][0]);
                    c.sw(pts_at(c, S1, PTS_FLAGS), c.g[V0][0]);
                    c.g[V0][0] = 0;
                    c.sw(pts_at(c, S1, PTS_HANDLE), c.g[A0][0]);
                    break 'ret;
                }

                // Sum the voice's queued entries.
                c.cycles += 5;
                c.g[V0][0] = c.lw(pts_at(c, S1, PTS_FLAGS));
                c.g[V0][0] = pts_srl(c.g[V0][0], 14) & 0x1f;
                c.g[S0][0] = 0;
                if c.g[V0][0] != 0 {
                    loop {
                        c.cycles += 12;
                        c.g[A0][0] = c.lw(pts_at(c, S1, PTS_PLAT_TRACK));
                        c.g[A1][0] = c.g[S0][0];
                        c.g[S0][0] = pts_addu(c.g[S0][0], 1);
                        call_ptr(c, PTS_GET_QUEUED, 0x003d_4238)?;
                        c.g[V1][0] = c.lw(pts_at(c, S1, PTS_FLAGS));
                        c.g[A0][0] = ((c.g[V0][0] as i64) < 0) as u64;
                        c.g[V0][0] = pts_addu(c.g[S2][0], c.g[V0][0]);
                        c.g[V1][0] = pts_srl(c.g[V1][0], 14) & 0x1f;
                        c.g[V1][0] = (c.g[S0][0] < c.g[V1][0]) as u64;
                        if c.g[A0][0] == 0 {
                            c.g[S2][0] = c.g[V0][0];
                        }
                        if c.g[V1][0] == 0 {
                            break;
                        }
                        if event_due(c) {
                            deliver_event_here(c, 0x003d_4228);
                        }
                    }
                }

                // The current node (s3) and its repeat count.
                'reload_done: {
                    'reload: {
                        'store: {
                            c.cycles += 12;
                            c.g[V1][0] = 0x450000;
                            c.g[A1][0] = c.lbu(pts_at(c, S1, PTS_LOOPING));
                            c.g[V0][0] = c.lw(PTS_PATH_SYS);
                            c.g[V1][0] = c.lh(pts_at(c, S1, PTS_NODE));
                            c.g[A0][0] = c.lw(pts_at(c, V0, 0x38));
                            c.g[V1][0] = pts_sll(c.g[V1][0], 1);
                            c.g[A2][0] = c.lw(pts_at(c, V0, 0x34));
                            c.g[V1][0] = pts_addu(c.g[V1][0], c.g[A0][0]);
                            c.g[V0][0] = c.lh(r32(c, V1));
                            c.g[V0][0] = pts_sll(c.g[V0][0], 2);
                            c.g[S3][0] = pts_addu(c.g[A2][0], c.g[V0][0]);
                            if c.g[A1][0] == 0 {
                                // One-shot: nothing queued means idle since now.
                                c.cycles += 2;
                                if (c.g[S2][0] as i64) > 0 {
                                    c.g[V0][0] = c.lw(pts_at(c, S1, PTS_FLAGS));
                                } else {
                                    c.cycles += 3;
                                    c.g[V0][0] = c.lw(pts_at(c, S1, PTS_IDLE_SINCE));
                                    c.g[S7][0] = u64::MAX;
                                    if c.g[V0][0] == 0 {
                                        c.cycles += 3;
                                        c.g[V0][0] = 0x450000;
                                        c.g[V1][0] = c.lw(PTS_TIME);
                                        c.sw(pts_at(c, S1, PTS_IDLE_SINCE), c.g[V1][0]);
                                    }
                                    c.cycles += 1;
                                    c.g[V0][0] = c.lw(pts_at(c, S1, PTS_FLAGS));
                                }
                                c.cycles += 2;
                                c.g[V0][0] |= 0x1f0;
                                break 'store;
                            }
                            c.cycles += 5;
                            c.g[V0][0] = c.lw(pts_at(c, S1, PTS_FLAGS));
                            c.g[V0][0] = pts_sra(pts_sll(c.g[V0][0], 23), 27);
                            if (c.g[V0][0] as i64) > 0 {
                                c.g[V0][0] = c.lw(pts_at(c, S1, PTS_FLAGS));
                                break 'reload_done;
                            }
                            c.cycles += 17;
                            c.g[A0][0] = c.g[S3][0];
                            c.g[A1][0] = c.g[S4][0];
                            c.g[A2][0] = c.g[SP][0];
                            c.g[FP][0] = 1;
                            PTS_CALC_REPEAT.call(c, 0x003d_42dc)?;
                            c.g[A0][0] = c.lw(pts_at(c, S1, PTS_FLAGS));
                            c.g[V1][0] = c.g[V0][0] & 0x1f;
                            c.g[A1][0] = 0xffff_ffff_ffff_fe0f;
                            c.g[V0][0] = pts_sll(c.g[V0][0], 27);
                            c.g[V1][0] = pts_sll(c.g[V1][0], 4);
                            c.g[A0][0] &= c.g[A1][0];
                            c.g[A0][0] |= c.g[V1][0];
                            c.g[S6][0] = pts_sra(c.g[V0][0], 27);
                            c.g[V0][0] = pts_sra(pts_sll(c.g[A0][0], 23), 27);
                            c.sw(pts_at(c, S1, PTS_FLAGS), c.g[A0][0]);
                            if (c.g[V0][0] as i64) > 0 {
                                break 'reload;
                            }
                            c.cycles += 2;
                            c.g[V0][0] = (c.g[A0][0] & c.g[A1][0]) | 0x10;
                        }
                        c.cycles += 1;
                        c.sw(pts_at(c, S1, PTS_FLAGS), c.g[V0][0]);
                    }
                    c.cycles += 1;
                    c.g[V0][0] = c.lw(pts_at(c, S1, PTS_FLAGS));
                }

                // Volume: (int)(volume * scale * gain), else the voice's.
                c.cycles += 20;
                c.g[A0][0] = c.lb(pts_at(c, S1, PTS_VOLUME));
                c.g[V0][0] = pts_sra(pts_sll(c.g[V0][0], 23), 27);
                c.sw(sp(c).wrapping_add(0x40), c.g[V0][0]);
                call_ptr(c, PTS_FLOATSIDF, 0x003d_4330)?;
                c.g[AT][0] = 0x490000;
                c.g[A1][0] = c.ld(PTS_VOLUME_SCALE);
                c.g[A0][0] = c.g[V0][0];
                call_ptr(c, PTS_MULDF3, 0x003d_4340)?;
                c.g[A0][0] = c.lb(pts_at(c, S1, PTS_GAIN));
                c.g[S0][0] = c.g[V0][0];
                call_ptr(c, PTS_FLOATSIDF, 0x003d_434c)?;
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = c.g[V0][0];
                call_ptr(c, PTS_MULDF3, 0x003d_4358)?;
                c.g[A0][0] = c.g[V0][0];
                call_ptr(c, PTS_FIXDFSI, 0x003d_4360)?;
                c.g[S2][0] = c.g[V0][0];
                c.g[V0][0] = 0x450000;
                if (c.g[S2][0] as i64) < 0 {
                    c.cycles += 4;
                    c.g[A0][0] = c.lw(pts_at(c, S1, PTS_PLAT_TRACK));
                    call_ptr(c, PTS_GET_VOLUME, 0x003d_4374)?;
                    c.g[S2][0] = c.g[V0][0];
                    c.g[V0][0] = 0x450000;
                }

                // Next node, length and the sample value (s5).
                c.cycles += 21;
                c.g[V1][0] = c.lw(pts_at(c, S3, 0x8));
                c.g[A2][0] = c.lw(PTS_PATH_SYS);
                c.g[A3][0] = 0;
                c.g[V1][0] = pts_srl(c.g[V1][0], 20);
                c.g[T0][0] = c.lh(pts_at(c, S1, PTS_NODE));
                c.g[A1][0] = c.lw(pts_at(c, A2, 0x38));
                c.g[V1][0] = pts_sll(c.g[V1][0], 1);
                c.g[A0][0] = c.lw(pts_at(c, A2, 0x34));
                c.g[V1][0] = pts_addu(c.g[V1][0], c.g[A1][0]);
                c.g[V0][0] = c.lh(r32(c, V1));
                c.g[V0][0] = pts_sll(c.g[V0][0], 2);
                c.g[A0][0] = pts_addu(c.g[A0][0], c.g[V0][0]);
                c.sw(pts_at(c, S1, PTS_NEXT_NODE), c.g[A0][0]);
                c.g[V0][0] = c.lh(r32(c, S3));
                c.g[A0][0] = c.lw(pts_at(c, A2, 0x50));
                c.g[V0][0] = pts_sll(c.g[V0][0], 3);
                c.g[V0][0] = pts_addu(c.g[V0][0], c.g[A0][0]);
                c.g[V1][0] = c.lw(r32(c, V0).wrapping_sub(4));
                c.sw(pts_at(c, S1, PTS_LENGTH), c.g[V1][0]);
                c.sw(pts_at(c, S1, PTS_BEAT_LENGTH), c.g[V1][0]);
                let mut in_range = false;
                if (c.g[T0][0] as i64) >= 0 {
                    c.cycles += 5;
                    c.g[A1][0] = c.lw(pts_at(c, A2, 0x34));
                    c.g[V0][0] = c.lhu(pts_at(c, A1, 0x12));
                    c.g[V0][0] = ((c.g[T0][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    if c.g[V0][0] != 0 {
                        c.g[V0][0] = c.lw(pts_at(c, A2, 0x38));
                        in_range = true;
                    }
                }
                if in_range {
                    c.cycles += 8;
                    c.g[V1][0] = pts_sll(c.g[T0][0], 1);
                    c.g[V1][0] = pts_addu(c.g[V1][0], c.g[V0][0]);
                    c.g[A0][0] = c.lh(r32(c, V1));
                    c.g[A0][0] = pts_sll(c.g[A0][0], 2);
                    c.g[A0][0] = pts_addu(c.g[A1][0], c.g[A0][0]);
                    c.g[V0][0] = c.lh(r32(c, A0));
                    let sample = c.g[V0][0] as i64;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(1));
                    if sample > 0 {
                        c.cycles += 4;
                        c.g[V1][0] = c.lw(pts_at(c, A2, 0x50));
                        c.g[V0][0] = pts_sll(c.g[V0][0], 3);
                        c.g[V0][0] = pts_addu(c.g[V0][0], c.g[V1][0]);
                        c.g[A3][0] = c.lw(r32(c, V0));
                    }
                    c.cycles += 1;
                    c.g[S5][0] = c.g[A3][0];
                } else {
                    c.cycles += 2;
                    c.g[S5][0] = 0;
                }

                // Queue (t0: the handle to record, or < 0).
                'have_handle: {
                    'reload_handle: {
                        'plain: {
                            c.cycles += 3;
                            c.g[V0][0] = c.lbu(pts_at(c, S1, PTS_LOOPING));
                            if c.g[V0][0] == 0 {
                                c.g[T2][0] = c.lw(pts_at(c, S1, PTS_FLAGS));
                                break 'plain;
                            }
                            'counted: {
                                'clear_idle: {
                                    'unsynced: {
                                        c.cycles += 2;
                                        if c.g[S4][0] == 0 {
                                            c.g[T2][0] = c.lw(pts_at(c, S1, PTS_FLAGS));
                                            break 'unsynced;
                                        }
                                        'is_master: {
                                            c.cycles += 2;
                                            let master = c.g[S4][0] == c.g[S1][0];
                                            c.g[A0][0] = 0x100;
                                            if master {
                                                break 'is_master;
                                            }
                                            match pts_synced(c)? {
                                                PtsSynced::Unsynced => break 'unsynced,
                                                PtsSynced::Return => break 'ret,
                                                PtsSynced::Wait => break 'counted,
                                                PtsSynced::Queued => break 'clear_idle,
                                            }
                                        }
                                        c.cycles += 1;
                                        c.g[T2][0] = c.lw(pts_at(c, S1, PTS_FLAGS));
                                    }
                                    // Queue now, start time 0.
                                    c.cycles += 13;
                                    c.sw(pts_at(c, S1, PTS_START), 0);
                                    pts_queue_args(c, true);
                                    call_ptr(c, PTS_PLAT_QUEUE, 0x003d_46d4)?;
                                    c.sw(pts_at(c, S1, PTS_HANDLE), c.g[V0][0]);
                                }
                                c.cycles += 1;
                                c.sw(pts_at(c, S1, PTS_IDLE_SINCE), 0);
                            }
                            // Advance the repeat counter if this queued.
                            c.cycles += 3;
                            c.g[V1][0] = c.lw(sp(c).wrapping_add(0x44));
                            c.g[A2][0] = 0xffff_ffff_ffff_fe0f;
                            if c.g[V1][0] == 0 {
                                break 'reload_handle;
                            }
                            c.cycles += 18;
                            c.g[V0][0] = c.lw(pts_at(c, S1, PTS_FLAGS));
                            c.g[A0][0] = pts_sll(c.g[V0][0], 23);
                            c.g[A1][0] = c.g[V0][0] & c.g[A2][0];
                            c.g[A0][0] = pts_sra(c.g[A0][0], 27);
                            c.g[V0][0] = pts_addu(c.g[A0][0], 1) & 0x1f;
                            c.g[V0][0] = pts_sll(c.g[V0][0], 4);
                            c.g[A1][0] |= c.g[V0][0];
                            c.sw(pts_at(c, S1, PTS_FLAGS), c.g[A1][0]);
                            c.g[V0][0] = c.lw(pts_at(c, S3, 0x4));
                            c.g[V1][0] = pts_srl(c.g[V0][0], 20);
                            c.g[V0][0] = pts_srl(c.g[V0][0], 24);
                            c.g[V1][0] &= 0xf;
                            c.g[V0][0] &= 0xf;
                            c.mult(0, V0, V0, V1);
                            c.g[A0][0] = ((c.g[A0][0] as i64) < (c.g[V0][0] as i64)) as u64;
                            let done = c.g[A0][0] == 0;
                            c.g[V0][0] = c.g[A1][0] & c.g[A2][0];
                            if !done {
                                c.cycles += 4;
                                c.g[V0][0] = c.lw(pts_at(c, S3, 0xc));
                                c.g[V0][0] &= 2;
                                if c.g[V0][0] != 0 {
                                    c.g[T0][0] = c.lw(pts_at(c, S1, PTS_HANDLE));
                                    break 'have_handle;
                                }
                                c.cycles += 1;
                                c.g[V0][0] = c.g[A1][0] & c.g[A2][0];
                            }
                            c.cycles += 2;
                            c.sw(pts_at(c, S1, PTS_FLAGS), c.g[V0][0]);
                            break 'reload_handle;
                        }
                        // One-shot: queue now.
                        c.cycles += 12;
                        pts_queue_args(c, true);
                        call_ptr(c, PTS_PLAT_QUEUE, 0x003d_4778)?;
                        c.sw(pts_at(c, S1, PTS_HANDLE), c.g[V0][0]);
                    }
                    c.cycles += 1;
                    c.g[T0][0] = c.lw(pts_at(c, S1, PTS_HANDLE));
                }

                // Record the queued node in the history ring.
                c.cycles += 2;
                c.g[V0][0] = 0x450000;
                if (c.g[T0][0] as i64) < 0 {
                    break 'tail;
                }
                c.cycles += 42;
                c.g[A0][0] = c.lw(pts_at(c, S1, PTS_FLAGS));
                c.g[A2][0] = c.lw(PTS_PATH_SYS);
                c.g[A3][0] = 0xffff_ffff_ff07_0000;
                c.g[V1][0] = c.lh(pts_at(c, S1, PTS_NODE));
                c.g[A0][0] = pts_srl(c.g[A0][0], 15);
                c.g[V0][0] = c.lw(pts_at(c, A2, 0x38));
                c.g[A0][0] &= 0x1f0;
                c.g[A1][0] = c.lw(pts_at(c, S1, PTS_HISTORY));
                c.g[V1][0] = pts_sll(c.g[V1][0], 1);
                c.g[V1][0] = pts_addu(c.g[V1][0], c.g[V0][0]);
                c.g[A3][0] |= 0xffff;
                c.g[A1][0] = pts_addu(c.g[A1][0], c.g[A0][0]);
                c.g[V0][0] = c.lh(r32(c, V1));
                c.g[A0][0] = c.lw(pts_at(c, A2, 0x34));
                c.sw(pts_at(c, A1, 0xc), c.g[T0][0]);
                c.g[V0][0] = pts_sll(c.g[V0][0], 2);
                c.g[S3][0] = pts_addu(c.g[A0][0], c.g[V0][0]);
                c.g[V1][0] = c.lh(pts_at(c, S1, PTS_NODE));
                c.sw(r32(c, A1), c.g[V1][0]);
                c.g[V0][0] = c.lh(r32(c, S3));
                c.g[V1][0] = c.lw(pts_at(c, A2, 0x50));
                c.g[V0][0] = pts_sll(c.g[V0][0], 3);
                c.g[V0][0] = pts_addu(c.g[V0][0], c.g[V1][0]);
                c.g[A0][0] = c.lw(r32(c, V0).wrapping_sub(4));
                c.g[V1][0] = c.lw(sp(c).wrapping_add(0x40));
                c.sw(pts_at(c, A1, 0x4), c.g[A0][0]);
                c.sw(pts_at(c, A1, 0x8), c.g[V1][0]);
                c.g[V1][0] = c.lw(pts_at(c, S1, PTS_FLAGS));
                c.g[V0][0] = pts_srl(c.g[V1][0], 19);
                c.g[A0][0] = c.g[V1][0] & c.g[A3][0];
                c.g[V0][0] &= 0x1f;
                c.g[V0][0] = pts_addu(c.g[V0][0], 1) & 0x1f;
                c.g[V0][0] = pts_sll(c.g[V0][0], 19);
                c.g[A0][0] |= c.g[V0][0];
                c.g[V1][0] = pts_srl(c.g[A0][0], 19) & 0x1f;
                c.g[V0][0] = pts_srl(c.g[A0][0], 14) & 0x1f;
                c.g[V1][0] = (c.g[V1][0] < c.g[V0][0]) as u64;
                c.sw(pts_at(c, S1, PTS_FLAGS), c.g[A0][0]);
                if c.g[V1][0] == 0 {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[A0][0] & c.g[A3][0];
                    c.sw(pts_at(c, S1, PTS_FLAGS), c.g[V0][0]);
                }
            }
            c.cycles += 1;
            c.g[V0][0] = c.lw(pts_at(c, S1, PTS_HANDLE));
        }

        c.cycles += 12;
        frame.restore(c, S0, 0xe0);
        frame.restore(c, S1, 0xd0);
        frame.restore(c, S2, 0xc0);
        frame.restore(c, S3, 0xb0);
        frame.restore(c, S4, 0xa0);
        frame.restore(c, S5, 0x90);
        frame.restore(c, S6, 0x80);
        frame.restore(c, S7, 0x70);
        frame.restore(c, FP, 0x60);
        frame.restore_ra(c, 0x50);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// PATH_TrackQueueNode (0x3d3900, EA path/music-track library)

/// The path library's state pointer (`0x450000 - 0xbe0`).
pub(crate) const PATH_STATE_PTR: u32 = 0x0044_f420;

/// Per-node callback `void (*)(arg, int node)` and its first argument.
pub(crate) const PATH_NODE_CALLBACK: u32 = 0x0044_f424;

pub(crate) const PATH_NODE_CALLBACK_ARG: u32 = 0x0044_f430;

/// The current track time (divided by 23 into a 7-bit "velocity").
pub(crate) const PATH_TRACK_TIME: u32 = 0x0044_f438;

/// Path state fields: node pool base, node index table (shorts, in words
/// from the pool), branch-target index table, event table, voice pointers.
pub(crate) const PATH_NODES: u32 = 0x34;

pub(crate) const PATH_NODE_INDEX: u32 = 0x38;

pub(crate) const PATH_BRANCH_INDEX: u32 = 0x40;

pub(crate) const PATH_EVENT_TABLE: u32 = 0x54;

pub(crate) const PATH_VOICES: u32 = 0x58;

/// Voice fields: flags word, current node index (short), current node.
pub(crate) const PATH_VOICE_FLAGS: u32 = 0x20;

pub(crate) const PATH_VOICE_NODE: u32 = 0x2c;

pub(crate) const PATH_VOICE_CUR: u32 = 0x30;

pub(crate) const PTQN_REMAP_NODE: Callee = Callee {
    addr: 0x003d_3c90,
    f: ee::s14::PATH_RemapNode,
};

pub(crate) const PTQN_SELECT_BRANCH: Callee = Callee {
    addr: 0x003d_37a0,
    f: ee::s14::PATH_SelectBranch,
};

pub(crate) const PTQN_QUEUE_APPEND: Callee = Callee {
    addr: 0x003d_0b18,
    f: ee::s14::PATH_QueueAppend,
};

pub(crate) const PTQN_COPY_EVENT: Callee = Callee {
    addr: 0x003d_2068,
    f: ee::s14::PATHI_copyevent,
};

pub(crate) const PTQN_ADD_EVENT_TO_MAPS: Callee = Callee {
    addr: 0x003d_1f80,
    f: ee::s14::PATH_AddEventToMaps,
};

/// `memset` (through the function table).
pub(crate) const PTQN_MEMSET: u32 = 0x0041_6210;

/// `PATH_EventMaps` base (0x517610); its +0x30 is the event map handle.
pub(crate) const PTQN_EVENT_MAPS: u32 = 0x0051_7610;

/// `k = (short)RemapNode(...)` (v0 on return), then the node `e` of index `k`
/// into s0, the raw first halfword (its type) into a1 and the loaded type in
/// v1 / v0 as the loop-end reload does.
pub(crate) fn ptqn_reload_node(c: &mut Cpu) {
    c.g[A1][0] = c.lw(PATH_STATE_PTR);
    c.g[V0][0] = sx(r32(c, V0) << 16);
    c.g[S1][0] = sx((r32(c, V0) as i32 >> 16) as u32);
    c.g[A0][0] = c.lw(r32(c, A1).wrapping_add(PATH_NODE_INDEX));
    c.g[V1][0] = sx(r32(c, S1) << 1);
    c.g[A2][0] = c.lw(r32(c, A1).wrapping_add(PATH_NODES));
    c.g[V1][0] = sx(r32(c, V1).wrapping_add(r32(c, A0)));
    c.g[V0][0] = c.lh(r32(c, V1));
    c.g[V0][0] = sx(r32(c, V0) << 2);
    c.g[S0][0] = sx(r32(c, A2).wrapping_add(r32(c, V0)));
    c.g[V1][0] = c.lh(r32(c, S0));
}

/// `vel = (track time / 23) & 0x7f` into s3 (with the trap-check cycles).
pub(crate) fn ptqn_vel_from_time(c: &mut Cpu) {
    c.cycles += 3;
    c.g[V0][0] = c.lw(PATH_TRACK_TIME);
    c.cycles += 4;
    c.divu(0, V0, S4);
    c.g[V0][0] = c.lo[0];
    c.g[S3][0] = c.g[V0][0] & 0x7f;
}

/// Type-0 node with an event (`w8 & 0x7c00`): builds a 16-byte event and a
/// queue on the stack, appends, copies it and adds it to the event maps.
pub(crate) fn ptqn_queue_node_event(c: &mut Cpu) -> crate::call::Flow {
    c.cycles += 17;
    c.g[A1][0] = 0;
    c.g[A2][0] = 0x10;
    call_ptr(c, PTQN_MEMSET, 0x003d_39c8)?; // memset(&q, 0, 16)
    c.g[A0][0] = c.g[SP][0];
    c.g[A1][0] = 0;
    c.g[A2][0] = 0x10;
    call_ptr(c, PTQN_MEMSET, 0x003d_39d8)?; // memset(&ev, 0, 16)
    let stk = sp(c);
    c.g[V1][0] = c.lw(PATH_STATE_PTR);
    c.g[V0][0] = c.lw(r32(c, S0).wrapping_add(8));
    c.g[A0][0] = c.lw(r32(c, V1).wrapping_add(PATH_EVENT_TABLE));
    c.g[V0][0] = sx(r32(c, V0) >> 8);
    c.g[V0][0] &= 0x7c;
    c.g[V0][0] = sx(r32(c, V0).wrapping_add(r32(c, A0)));
    // t = event table[((w8 >> 10) & 0x1f) - 1]
    c.g[A0][0] = c.lw(r32(c, V0).wrapping_sub(4));
    c.g[V1][0] = c.g[A0][0] & 0x80;
    c.g[S5][0] = sx(stk.wrapping_add(0x10));
    if c.g[V1][0] != 0 {
        c.cycles += 3;
        c.g[V0][0] = 0x64;
        c.sb(stk.wrapping_add(0xc), 0x64); // ev.bC = 100
    } else {
        c.cycles += 1;
        c.sb(stk.wrapping_add(0xc), 0);
    }
    c.cycles += 62;
    c.g[V1][0] = sx(r32(c, A0) >> 7);
    c.g[V0][0] = 0xffff_7fff_ffff_ffff; // clears ev.f1 (bit 47)
    c.g[A0][0] = c.ld(stk.wrapping_add(8));
    c.g[V1][0] &= 1;
    c.g[V1][0] <<= 47;
    c.g[A2][0] = 6;
    c.g[A0][0] &= c.g[V0][0];
    c.g[T0][0] = 0xffff_80ff_ffff_ffff; // clears ev.f7 (bits 40..46)
    c.g[A0][0] |= c.g[V1][0];
    c.g[V0][0] = 0x25a0;
    c.sd(stk.wrapping_add(8), c.g[A0][0]);
    c.g[A1][0] = 0x1f00_0001;
    c.sh(stk.wrapping_add(0xe), c.g[V0][0]); // ev.hE = 0x25a0
    c.sb(stk.wrapping_add(9), c.g[A2][0]); // ev.b9 = 6
    c.g[A0][0] = 0xffff_0fff_ffff_ffff; // clears q.b (bits 44..47)
    c.g[A2][0] = c.ld(stk.wrapping_add(0x18));
    c.g[V0][0] = c.lw(r32(c, S0).wrapping_add(8));
    c.g[V1][0] = c.ld(stk.wrapping_add(8));
    c.g[A2][0] &= c.g[A0][0];
    c.g[V0][0] = sx(r32(c, V0) >> 10);
    c.g[A3][0] = c.lw(PATH_TRACK_TIME);
    c.g[V0][0] &= 0x1f;
    c.g[V1][0] &= c.g[T0][0];
    c.g[V0][0] = sx(r32(c, V0).wrapping_sub(1));
    c.g[T0][0] = u64::MAX;
    c.g[V0][0] &= 0x7f;
    c.sw(stk, c.g[A1][0]); // ev.w0 = 0x1f000001
    c.g[V0][0] <<= 40;
    c.g[A1][0] = c.g[SP][0];
    c.g[V1][0] |= c.g[V0][0];
    c.sd(stk.wrapping_add(0x18), c.g[A2][0]);
    c.sd(stk.wrapping_add(8), c.g[V1][0]);
    c.g[A0][0] = c.g[S5][0];
    c.sb(stk.wrapping_add(8), c.g[T0][0]); // ev.b8 = -1
    c.g[V0][0] = c.lhu(stk.wrapping_add(0xe));
    c.g[V1][0] = c.g[V0][0];
    c.g[A3][0] = sx(r32(c, A3).wrapping_add(r32(c, V0)));
    c.sw(stk.wrapping_add(0x14), c.g[V1][0]); // q.p1 = ev.hE
    c.sw(stk.wrapping_add(4), c.g[A3][0]); // ev.w4 = time + ev.hE
    PTQN_QUEUE_APPEND.call(c, 0x003d_3aec)?;
    c.g[A0][0] = c.g[S5][0];
    PTQN_COPY_EVENT.call(c, 0x003d_3af4)?;
    c.g[V1][0] = sx(PTQN_EVENT_MAPS);
    c.g[A1][0] = c.g[V0][0];
    c.g[A0][0] = c.lw(PTQN_EVENT_MAPS.wrapping_add(0x30));
    PTQN_ADD_EVENT_TO_MAPS.call(c, 0x003d_3b08)?;
    Ok(())
}

/// `short PATH_TrackQueueNode(int track, int node, int vel)` (0x3d3900):
/// walks the track's node graph from `node` (remapped through the track),
/// handling the control nodes (type <= 0) on the way: type 0 makes the
/// node current on its voice, queues its event (if any) and calls the node
/// callback; -1 sets the voice's repeat count once per node; -2 and type-0
/// nodes with the time flag take the velocity from the track time; -3 adds
/// a branch event to the event maps. Each step picks the next node with
/// `PATH_SelectBranch`. Returns the first playable node (type > 0),
/// remapped.
pub fn path_track_queue_node(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 35;
        let frame = Frame::open(c, 0xd0);
        frame.save(c, S3, 0x90);
        frame.save(c, S6, 0x60);
        c.g[S3][0] = c.g[A2][0]; // vel
        c.g[S6][0] = c.g[A0][0]; // track
        frame.save(c, S0, 0xc0);
        frame.save(c, S1, 0xb0);
        frame.save(c, S2, 0xa0);
        frame.save(c, FP, 0x40);
        frame.save(c, S4, 0x80);
        frame.save(c, S5, 0x70);
        frame.save(c, S7, 0x50);
        frame.save_ra(c, 0x30);
        let saved_vel = frame.at(c, 0x20);
        c.sw(saved_vel, c.g[S3][0]);
        PTQN_REMAP_NODE.call(c, 0x003d_393c)?;

        // k = (short)remap; e = node k; v = voices[e->h2 & 0x1f]
        c.g[V1][0] = 0x450000;
        c.g[V0][0] = sx(r32(c, V0) << 16);
        c.g[A0][0] = c.lw(PATH_STATE_PTR);
        c.g[S1][0] = sx((r32(c, V0) as i32 >> 16) as u32);
        c.g[FP][0] = c.g[V1][0];
        c.g[A1][0] = c.lw(r32(c, A0).wrapping_add(PATH_NODE_INDEX));
        c.g[V1][0] = sx(r32(c, S1) << 1);
        c.g[A2][0] = c.lw(r32(c, A0).wrapping_add(PATH_NODES));
        c.g[V1][0] = sx(r32(c, V1).wrapping_add(r32(c, A1)));
        c.g[V0][0] = c.lh(r32(c, V1));
        c.g[V0][0] = sx(r32(c, V0) << 2);
        c.g[S0][0] = sx(r32(c, A2).wrapping_add(r32(c, V0)));
        c.g[V1][0] = c.lhu(r32(c, S0).wrapping_add(2));
        c.g[V0][0] = c.lh(r32(c, S0));
        c.g[V1][0] &= 0x1f;
        c.g[A1][0] = c.lhu(r32(c, S0));
        c.g[V1][0] = sx(r32(c, V1) << 2);
        c.g[A0][0] = sx(r32(c, A0).wrapping_add(r32(c, V1)));
        let playable = (c.g[V0][0] as i64) > 0;
        c.g[S2][0] = c.lw(r32(c, A0).wrapping_add(PATH_VOICES));

        if !playable {
            c.cycles += 3;
            c.g[S7][0] = 0x450000;
            c.g[S4][0] = 23;
            loop {
                c.cycles += 4;
                c.g[V0][0] = sx(r32(c, A1) << 16);
                c.g[V1][0] = sx((r32(c, V0) as i32 >> 16) as u32);
                let ty = c.g[V1][0];
                c.g[V0][0] = u64::MAX;
                // true: the paths through 0x3d3bfc (one more cycle).
                let via_bfc;
                if ty == 0 {
                    c.cycles += 5;
                    let cur = r32(c, S2).wrapping_add(PATH_VOICE_CUR);
                    c.sw(cur, c.g[S0][0]); // v->cur = e
                    c.g[V0][0] = c.lw(r32(c, S0).wrapping_add(8)) & 0x7c00;
                    c.g[A0][0] = sx(sp(c).wrapping_add(0x10));
                    if c.g[V0][0] != 0 {
                        ptqn_queue_node_event(c)?;
                    }
                    c.cycles += 6;
                    c.g[V0][0] = c.lw(r32(c, S0).wrapping_add(4));
                    c.g[V1][0] = 0xe0000;
                    c.g[A0][0] = 0x20000;
                    c.g[V0][0] &= c.g[V1][0];
                    let timed = c.g[V0][0] == c.g[A0][0];
                    c.g[V0][0] = 0x450000;
                    if timed {
                        ptqn_vel_from_time(c);
                        c.g[V0][0] = 0x450000;
                    }
                    c.cycles += 3;
                    c.g[V1][0] = c.lw(PATH_NODE_CALLBACK);
                    let callback = c.g[V1][0];
                    c.g[V0][0] = 0x450000;
                    if callback == 0 {
                        via_bfc = true;
                    } else {
                        c.cycles += 5;
                        c.g[A1][0] = c.g[S1][0];
                        c.g[A0][0] = c.lw(PATH_NODE_CALLBACK_ARG);
                        call_ptr(c, callback as u32, 0x003d_3b54)?;
                        c.g[A0][0] = c.g[S1][0];
                        via_bfc = false;
                    }
                } else {
                    c.cycles += 2;
                    let is_repeat = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = (-2i64) as u64;
                    if is_repeat {
                        // -1: repeat count in the top nibble of the node word.
                        c.cycles += 5;
                        c.g[A0][0] = c.lw(r32(c, S0));
                        c.g[V0][0] = 0xffff_ffff_f000_0000;
                        c.g[V0][0] &= c.g[A0][0];
                        if c.g[V0][0] == 0 {
                            c.g[A0][0] = c.g[S1][0];
                            via_bfc = false;
                        } else {
                            c.cycles += 3;
                            c.g[V0][0] = c.lh(r32(c, S2).wrapping_add(PATH_VOICE_NODE));
                            let same = c.g[S1][0] == c.g[V0][0];
                            c.g[V1][0] = 0xffff_ffff_ffff_fff0;
                            if !same {
                                c.cycles += 7;
                                let flags = r32(c, S2).wrapping_add(PATH_VOICE_FLAGS);
                                c.g[V0][0] = c.lw(flags);
                                c.g[A0][0] = sx(r32(c, A0) >> 28);
                                let node = r32(c, S2).wrapping_add(PATH_VOICE_NODE);
                                c.sh(node, c.g[S1][0]);
                                c.g[V0][0] &= c.g[V1][0];
                                c.g[V0][0] |= c.g[A0][0];
                                c.sw(flags, c.g[V0][0]);
                            }
                            via_bfc = true;
                        }
                    } else {
                        c.cycles += 2;
                        let is_timed = c.g[V1][0] == c.g[V0][0];
                        c.g[V0][0] = (-3i64) as u64;
                        if is_timed {
                            ptqn_vel_from_time(c);
                            via_bfc = true;
                        } else {
                            c.cycles += 2;
                            let is_branch_event = c.g[V1][0] == c.g[V0][0];
                            c.g[A0][0] = c.g[S1][0];
                            if !is_branch_event {
                                via_bfc = false;
                            } else {
                                // -3: AddEventToMaps(state->x30, node b[(wC >> 2) & 0xfff])
                                c.cycles += 12;
                                c.g[V1][0] = c.lw(PATH_STATE_PTR);
                                c.g[V0][0] = c.lw(r32(c, S0).wrapping_add(0xc));
                                c.g[A0][0] = c.lw(r32(c, V1).wrapping_add(PATH_BRANCH_INDEX));
                                c.g[V0][0] = sx(r32(c, V0) >> 1);
                                c.g[A2][0] = c.lw(r32(c, V1).wrapping_add(PATH_NODES));
                                c.g[V0][0] &= 0x1ffe;
                                c.g[V0][0] = sx(r32(c, V0).wrapping_add(r32(c, A0)));
                                c.g[A1][0] = c.lh(r32(c, V0));
                                c.g[A0][0] = c.lw(r32(c, V1).wrapping_add(0x30));
                                c.g[A1][0] = sx(r32(c, A1) << 2);
                                c.g[A1][0] = sx(r32(c, A2).wrapping_add(r32(c, A1)));
                                PTQN_ADD_EVENT_TO_MAPS.call(c, 0x003d_3bfc)?;
                                via_bfc = true;
                            }
                        }
                    }
                }
                if via_bfc {
                    c.cycles += 1;
                    c.g[A0][0] = c.g[S1][0];
                }
                // next = RemapNode(track, SelectBranch(k, vel)); vel = saved
                c.cycles += 19;
                c.g[A1][0] = c.g[S3][0];
                PTQN_SELECT_BRANCH.call(c, 0x003d_3c08)?;
                c.g[A1][0] = c.g[V0][0];
                c.g[A0][0] = c.g[S6][0];
                let saved_vel = sp(c).wrapping_add(0x20);
                c.g[S3][0] = c.lw(saved_vel);
                PTQN_REMAP_NODE.call(c, 0x003d_3c18)?;
                ptqn_reload_node(c);
                let more = (c.g[V1][0] as i64) <= 0;
                c.g[A1][0] = c.lhu(r32(c, S0));
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x003d_3998);
                }
            }
        }

        c.cycles += 17;
        c.g[A0][0] = c.g[S6][0];
        c.g[A1][0] = c.g[S1][0];
        PTQN_REMAP_NODE.call(c, 0x003d_3c58)?;
        c.g[V0][0] = sx(r32(c, V0) << 16);
        frame.restore(c, S0, 0xc0);
        frame.restore(c, S1, 0xb0);
        c.g[V0][0] = sx((r32(c, V0) as i32 >> 16) as u32);
        frame.restore(c, S2, 0xa0);
        frame.restore(c, S3, 0x90);
        frame.restore(c, S4, 0x80);
        frame.restore(c, S5, 0x70);
        frame.restore(c, S6, 0x60);
        frame.restore(c, S7, 0x50);
        frame.restore(c, FP, 0x40);
        frame.restore_ra(c, 0x30);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Shared: gcc's inline 32-byte block copy

/// gcc's inline struct copy loop: 32-byte blocks from register `src` into
/// register `dst` until `src` reaches the value in register `end`, through
/// the temporaries `tmp` (`ldl/ldr` + `sdl/sdr`, 19 cycles a block, when
/// `unaligned`; `ld`/`sd`, 11 cycles, through `tmp_aligned` otherwise).
/// Back edges check events at `head` / `head_aligned`.
pub(crate) fn oc374_block_copy(
    c: &mut Cpu,
    src: usize,
    dst: usize,
    end: usize,
    unaligned: bool,
    tmp: [usize; 4],
    head: u32,
    tmp_aligned: [usize; 4],
    head_aligned: u32,
) {
    loop {
        let s = r32(c, src);
        let d = r32(c, dst);
        if unaligned {
            c.cycles += 19;
            for (i, &t) in tmp.iter().enumerate() {
                let o = 8 * i as u32;
                c.ldl(t, s.wrapping_add(o + 7));
                c.ldr(t, s.wrapping_add(o));
            }
            for (i, &t) in tmp.iter().enumerate() {
                let o = 8 * i as u32;
                c.sdl(t, d.wrapping_add(o + 7));
                c.sdr(t, d.wrapping_add(o));
            }
        } else {
            c.cycles += 11;
            for (i, &t) in tmp_aligned.iter().enumerate() {
                c.g[t][0] = c.ld(s.wrapping_add(8 * i as u32));
            }
            for (i, &t) in tmp_aligned.iter().enumerate() {
                c.sd(d.wrapping_add(8 * i as u32), c.g[t][0]);
            }
        }
        c.g[src][0] = sx(s.wrapping_add(0x20));
        let more = c.g[src][0] != c.g[end][0];
        c.g[dst][0] = sx(d.wrapping_add(0x20));
        if !more {
            if unaligned {
                c.cycles += 2;
            }
            return;
        }
        if event_due(c) {
            deliver_event_here(c, if unaligned { head } else { head_aligned });
        }
    }
}

// ---------------------------------------------------------------------------
// PATH_TrackAdvance (0x3d3d20)

/// Path state: the queued-event write pointer (restored on a failed submit).
pub(crate) const PATH_EVENT_WRITE: u32 = 0x91c;

/// Voice fields: velocity byte, "chord" flag byte, current node (short);
/// the voice struct is 0x110 bytes.
pub(crate) const PATH_VOICE_VEL: u32 = 0x1;

pub(crate) const PATH_VOICE_CHORD: u32 = 0x2f;

pub(crate) const PATH_VOICE_CUR_NODE: u32 = 0x36;

pub(crate) const PTA_SELECT_BRANCH: Callee = Callee {
    addr: 0x003d_37a0,
    f: ee::s14::PATH_SelectBranch,
};

pub(crate) const PTA_TRACK_QUEUE_NODE: Callee = Callee {
    addr: 0x003d_3900,
    f: ee::s14::PATH_TrackQueueNode,
};

pub(crate) const PTA_POST_NODE_EVENTS: Callee = Callee {
    addr: 0x003d_4050,
    f: ee::s14::PATH_PostNodeEvents,
};

pub(crate) const PTA_TRACK_SUBMIT_QUEUE: Callee = Callee {
    addr: 0x003d_41a8,
    f: ee::s14::PATH_TrackSubmitQueue,
};

/// `void PATH_TrackAdvance(int voice)` (0x3d3d20): advances a voice to its
/// next node. Saves the voice (0x110 bytes on the stack) and the event
/// write pointer; repeats the current node while its repeat count allows
/// (`wC & 2`, count <= rows * columns of w4), else selects the branch for
/// the voice's velocity and queues the path to the next playable node. A
/// node owned by another voice only posts its events (the voice stops:
/// node -1); otherwise the voice moves there and submits its queue, and a
/// failed submit (negative, not -9999) restores the saved voice and
/// pointer.
pub fn path_track_advance(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 18;
        let frame = Frame::open(c, 0x160);
        c.g[V1][0] = 0x450000;
        frame.save(c, S2, 0x130);
        c.g[A0][0] = sx(r32(c, A0) << 2);
        c.g[V0][0] = c.lw(PATH_STATE_PTR);
        c.g[S2][0] = c.g[V1][0];
        frame.save(c, S0, 0x150);
        c.g[T0][0] = u64::MAX; // sel = -1
        frame.save(c, S1, 0x140);
        c.g[A1][0] = c.g[SP][0];
        frame.save_ra(c, 0x110);
        frame.save(c, S3, 0x120);
        c.g[S3][0] = c.lw(r32(c, V0).wrapping_add(PATH_EVENT_WRITE)); // old
        c.g[V0][0] = sx(r32(c, V0).wrapping_add(r32(c, A0)));
        c.g[S0][0] = c.lw(r32(c, V0).wrapping_add(PATH_VOICES)); // v
        c.g[V0][0] = c.g[S0][0] & 7;
        let unaligned = c.g[V0][0] != 0;
        c.g[V1][0] = c.g[S0][0];
        // save = *v
        c.cycles += 1;
        c.g[V0][0] = sx(r32(c, S0).wrapping_add(0x100));
        oc374_block_copy(
            c,
            V1,
            A1,
            V0,
            unaligned,
            [A0, A2, A3, T1],
            0x003d_3d6c,
            [A0, A2, A3, T1],
            0x003d_3dc4,
        );
        c.cycles += 25;
        let (src, dst) = (r32(c, V1), r32(c, A1));
        c.ldl(V0, src.wrapping_add(7));
        c.ldr(V0, src);
        c.ldl(A0, src.wrapping_add(0xf));
        c.ldr(A0, src.wrapping_add(8));
        c.sdl(V0, dst.wrapping_add(7));
        c.sdr(V0, dst);
        c.sdl(A0, dst.wrapping_add(0xf));
        c.g[S1][0] = u64::MAX; // ch = -1
        c.sdr(A0, dst.wrapping_add(8));

        // k = v->h36; e = node k; n = v->ch; ch = v->b2F ? 1 : -1
        let voice = r32(c, S0);
        c.g[A1][0] = c.lw(PATH_STATE_PTR);
        c.g[A3][0] = 1;
        c.g[T1][0] = c.lh(voice.wrapping_add(PATH_VOICE_CUR_NODE));
        c.g[V1][0] = c.lw(r32(c, A1).wrapping_add(PATH_NODE_INDEX));
        c.g[V0][0] = sx(r32(c, T1) << 1);
        c.g[A0][0] = c.lw(voice.wrapping_add(PATH_VOICE_FLAGS));
        c.g[V0][0] = sx(r32(c, V0).wrapping_add(r32(c, V1)));
        c.g[A2][0] = c.lw(r32(c, A1).wrapping_add(PATH_NODES));
        c.g[V1][0] = c.lh(r32(c, V0));
        c.g[A0][0] = sx(r32(c, A0) << 23);
        c.g[V0][0] = c.lbu(voice.wrapping_add(PATH_VOICE_CHORD));
        c.g[A0][0] = sx((r32(c, A0) as i32 >> 27) as u32); // n
        c.g[V1][0] = sx(r32(c, V1) << 2);
        c.g[A2][0] = sx(r32(c, A2).wrapping_add(r32(c, V1)));
        let no_count = (c.g[A0][0] as i64) <= 0;
        if c.g[V0][0] != 0 {
            c.g[S1][0] = c.g[A3][0];
        }
        // The current node repeats (sel = k, ch = n).
        let mut repeat = false;
        if no_count {
            c.cycles += 1;
        } else {
            c.cycles += 4;
            c.g[V0][0] = c.lw(r32(c, A2).wrapping_add(0xc)) & 2;
            if c.g[V0][0] != 0 {
                c.cycles += 9;
                c.g[V0][0] = c.lw(r32(c, A2).wrapping_add(4));
                c.g[V1][0] = sx(r32(c, V0) >> 20);
                c.g[V0][0] = sx(r32(c, V0) >> 24);
                c.g[V1][0] &= 0xf;
                c.g[V0][0] &= 0xf;
                c.mult(0, V0, V0, V1);
                c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[A0][0] as i64)) as u64;
                if c.g[V0][0] == 0 {
                    c.cycles += 3;
                    c.g[T0][0] = c.g[T1][0];
                    c.g[S1][0] = c.g[A0][0];
                    repeat = true;
                }
            }
        }
        if !repeat {
            c.g[A0][0] = c.lh(r32(c, S0).wrapping_add(PATH_VOICE_CUR_NODE));
            c.cycles += 2;
            if (c.g[A0][0] as i64) >= 0 {
                c.cycles += 3;
                c.g[A1][0] = c.lbu(r32(c, S0).wrapping_add(PATH_VOICE_VEL));
                PTA_SELECT_BRANCH.call(c, 0x003d_3ea8)?;
                c.g[T0][0] = c.g[V0][0];
            }
        }
        c.cycles += 2;
        c.g[A1][0] = c.g[T0][0];
        if (c.g[T0][0] as i64) >= 0 {
            c.cycles += 4;
            c.g[A0][0] = c.lh(r32(c, S0).wrapping_add(PATH_VOICE_CUR_NODE));
            c.g[A2][0] = c.lbu(r32(c, S0).wrapping_add(PATH_VOICE_VEL));
            PTA_TRACK_QUEUE_NODE.call(c, 0x003d_3ec0)?;
            c.g[T0][0] = c.g[V0][0];
        }

        // w = voices[node sel ->h2 & 0x1f]
        c.cycles += 15;
        c.g[A0][0] = c.lw(PATH_STATE_PTR);
        c.g[V1][0] = sx(r32(c, T0) << 1);
        c.g[A1][0] = c.lw(r32(c, A0).wrapping_add(PATH_NODE_INDEX));
        c.g[A2][0] = c.lw(r32(c, A0).wrapping_add(PATH_NODES));
        c.g[V1][0] = sx(r32(c, V1).wrapping_add(r32(c, A1)));
        c.g[V0][0] = c.lh(r32(c, V1));
        c.g[V0][0] = sx(r32(c, V0) << 2);
        c.g[A2][0] = sx(r32(c, A2).wrapping_add(r32(c, V0)));
        c.g[V1][0] = c.lhu(r32(c, A2).wrapping_add(2)) & 0x1f;
        c.g[V1][0] = sx(r32(c, V1) << 2);
        c.g[A0][0] = sx(r32(c, A0).wrapping_add(r32(c, V1)));
        c.g[A2][0] = c.lw(r32(c, A0).wrapping_add(PATH_VOICES));
        let voice = r32(c, S0);
        if c.g[A2][0] != 0 {
            c.cycles += 2;
            let own = c.g[A2][0] == c.g[S0][0];
            c.g[A0][0] = 0xffff_ffff_ffff_fe0f;
            if !own {
                // Another voice's node: post its events, stop this voice.
                c.cycles += 12;
                c.g[V1][0] = c.lw(voice.wrapping_add(PATH_VOICE_FLAGS));
                c.g[V0][0] = c.g[S1][0] & 0x1f;
                c.g[A1][0] = u64::MAX;
                c.g[V1][0] &= c.g[A0][0];
                c.g[V0][0] = sx(r32(c, V0) << 4);
                c.g[V1][0] |= c.g[V0][0];
                c.sh(voice.wrapping_add(PATH_VOICE_CUR_NODE), c.g[A1][0]);
                c.sw(voice.wrapping_add(PATH_VOICE_FLAGS), c.g[V1][0]);
                c.g[A0][0] = c.g[T0][0];
                PTA_POST_NODE_EVENTS.call(c, 0x003d_3f30)?;
                frame.restore(c, S0, 0x150);
                return pta_epilogue(c, frame);
            }
            c.cycles += 1;
        }
        c.g[V0][0] = c.lw(voice.wrapping_add(PATH_VOICE_FLAGS));
        // v->h36 = sel; v->ch = ch; r = SubmitQueue(v)
        c.cycles += 12;
        c.g[A0][0] = 0xffff_ffff_ffff_fe0f;
        c.g[V1][0] = c.g[S1][0] & 0x1f;
        c.sh(voice.wrapping_add(PATH_VOICE_CUR_NODE), c.g[T0][0]);
        c.g[V1][0] = sx(r32(c, V1) << 4);
        c.g[V0][0] &= c.g[A0][0];
        c.g[V0][0] |= c.g[V1][0];
        c.g[A0][0] = c.g[S0][0];
        c.sw(voice.wrapping_add(PATH_VOICE_FLAGS), c.g[V0][0]);
        PTA_TRACK_SUBMIT_QUEUE.call(c, 0x003d_3f60)?;
        c.g[V1][0] = c.g[V0][0];
        if (c.g[V1][0] as i64) >= 0 {
            frame.restore(c, S0, 0x150);
            return pta_epilogue(c, frame);
        }
        c.cycles += 3;
        c.g[V0][0] = (-9999i64) as u64;
        let busy = c.g[V1][0] == c.g[V0][0];
        c.g[V1][0] = c.lw(PATH_STATE_PTR);
        if !busy {
            // Failed: restore the event write pointer and the voice.
            c.cycles += 5;
            c.g[A0][0] = c.g[S0][0];
            c.g[A1][0] = c.g[SP][0];
            c.g[V0][0] = c.g[A0][0] & 7;
            let unaligned = c.g[V0][0] != 0;
            c.sw(r32(c, V1).wrapping_add(PATH_EVENT_WRITE), c.g[S3][0]);
            c.cycles += 1;
            c.g[V0][0] = sx(sp(c).wrapping_add(0x100));
            oc374_block_copy(
                c,
                A1,
                A0,
                V0,
                unaligned,
                [T0, T1, V1, A2],
                0x003d_3f90,
                [A3, T0, T1, V1],
                0x003d_3fe8,
            );
            c.cycles += 8;
            let (src, dst) = (r32(c, A1), r32(c, A0));
            c.ldl(A2, src.wrapping_add(7));
            c.ldr(A2, src);
            c.ldl(A3, src.wrapping_add(0xf));
            c.ldr(A3, src.wrapping_add(8));
            c.sdl(A2, dst.wrapping_add(7));
            c.sdr(A2, dst);
            c.sdl(A3, dst.wrapping_add(0xf));
            c.sdr(A3, dst.wrapping_add(8));
        }
        c.cycles += 1;
        frame.restore(c, S0, 0x150);
        pta_epilogue(c, frame)
    })
}

/// `PATH_TrackAdvance`'s epilogue (s0 already reloaded).
pub(crate) fn pta_epilogue(c: &mut Cpu, frame: Frame) -> crate::call::Flow {
    c.cycles += 6;
    frame.restore(c, S1, 0x140);
    frame.restore(c, S2, 0x130);
    frame.restore(c, S3, 0x120);
    frame.restore_ra(c, 0x110);
    frame.close(c);
    Ok(())
}

// ---------------------------------------------------------------------------
// SpeechSystem_StreamStartCallback
// ---------------------------------------------------------------------------

/// `SpeechBank_Load` (0x2af960): builds the bank path with sprintf from the
/// format at 0x4a37c0 and `a0`. When `a2` is 0 it loads the file (only if the
/// file exists; otherwise it returns 0). It then allocates and constructs a
/// 0x4c-byte bank object, registers the bank with the sound system, copies the
/// path into the object and stores the file name part (after the last
/// backslash). Returns the object.
pub fn speech_bank_load(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 17;
        let frame = Frame::open(c, 0xb0);
        frame.save(c, S2, 0x80);
        c.g[A1][0] = 0x004a_37c0;
        frame.save(c, S3, 0x70);
        c.g[S2][0] = c.g[A2][0];
        c.g[S3][0] = c.g[A0][0];
        frame.save(c, S4, 0x60);
        frame.save(c, S0, 0xa0);
        c.g[S4][0] = (c.g[S2][0] < 0x1) as u64;
        frame.save(c, S1, 0x90);
        c.g[A0][0] = c.g[SP][0];
        frame.save_ra(c, 0x50);
        c.g[A2][0] = c.g[S3][0];
        call_ptr(c, 0x0041_7828, 0x002a_f99c)?;

        c.g[A1][0] = 0x0048_0000;
        let mut loaded = true;
        if c.g[S2][0] == 0 {
            c.cycles += 4;
            c.g[A0][0] = c.g[SP][0];
            call_ptr(c, 0x0031_7f38, 0x002a_f9ac)?;
            let exists = c.g[V0][0] != 0;
            c.g[A0][0] = c.g[SP][0];
            if exists {
                c.cycles += 4;
                c.g[A1][0] = 0;
                call_ptr(c, 0x003e_18c8, 0x002a_f9c4)?;
                c.g[S2][0] = c.g[V0][0];
                c.g[A1][0] = 0x0048_0000;
            } else {
                c.cycles += 2;
                c.g[V0][0] = 0;
                loaded = false;
            }
        }

        if loaded {
            c.cycles += 22;
            c.g[A2][0] = 0;
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x32b0));
            c.g[A3][0] = 0;
            c.g[A0][0] = 0x4c;
            call_ptr(c, 0x0031_7d70, 0x002a_f9e0)?;
            c.g[A0][0] = c.g[V0][0];
            Callee {
                addr: 0x002a_f8e0,
                f: ee::s08::f_002af8e0,
            }
            .call(c, 0x002a_f9e8)?;
            c.g[S0][0] = c.g[V0][0];
            c.g[A0][0] = c.g[S2][0];
            let s4 = c.g[S4][0];
            Addr((c.g[S0][0] as u32).wrapping_add(0x48)).sw(c, s4);
            c.g[S1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x4));
            let s2 = c.g[S2][0];
            Addr((c.g[S0][0] as u32).wrapping_add(0x44)).sw(c, s2);
            call_ptr(c, 0x003d_69f0, 0x002a_fa00)?;
            c.g[A1][0] = c.g[S3][0];
            c.g[A0][0] = c.g[S1][0];
            let bank = c.g[V0][0];
            Addr(c.g[S0][0] as u32).sw(c, bank);
            call_ptr(c, 0x0041_66f4, 0x002a_fa10)?;
            c.g[A0][0] = c.g[S1][0];
            c.g[A1][0] = 0x5c;
            call_ptr(c, 0x0041_acc0, 0x002a_fa1c)?;
            let found = c.g[V0][0] != 0;
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(1));
            if found {
                c.cycles += 1;
                let name = c.g[V0][0];
                Addr((c.g[S0][0] as u32).wrapping_add(0x40)).sw(c, name);
            } else {
                c.cycles += 2;
                let path = c.g[S1][0];
                Addr((c.g[S0][0] as u32).wrapping_add(0x40)).sw(c, path);
            }
            c.cycles += 1;
            c.g[V0][0] = c.g[S0][0];
        }

        c.cycles += 8;
        frame.restore(c, S0, 0xa0);
        frame.restore(c, S1, 0x90);
        frame.restore(c, S2, 0x80);
        frame.restore(c, S3, 0x70);
        frame.restore(c, S4, 0x60);
        frame.restore_ra(c, 0x50);
        frame.close(c);
        Ok(())
    });
}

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

/// `PATH_ExecuteAction` (0x003cfc30): the normal entry, converted from the generated body
/// (a `match pc` / labelled-block body: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn path_execute_action(c: &mut Cpu) {
    if c.pc != 0x003cfc30 {
        return path_execute_action_resume(c);
    }
    guest(c, |c| {
        let mut pc: u32 = 0x003cfc30;
        loop {
            match pc {
                0x003cfc30 => {
                    c.cycles += 22;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x1e0));
                    c.g[V0][0] = 0x450000;
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x1c0));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x1a0));
                    c.g[S1][0] = c.g[A1][0];
                    c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x160));
                    c.g[S3][0] = 0u64;
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x1d0));
                    c.g[S7][0] = c.g[V0][0];
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x1b0));
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x180));
                    c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x170));
                    c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x150));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x140), c.g[RA][0]);
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x190));
                    c.g[S4][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_sub(0xbe0));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x130), c.g[A0][0]);
                    c.g[V1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x91c));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x138), 0u64);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x134), c.g[V1][0]);
                    c.g[A1][0] = 0x1;
                    pc = 0x003cfc88;
                    continue;
                }
                0x003cfc88 => {
                    c.cycles += 5;
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[A1][0] = sx((c.g[A1][0] as u32) << ((c.g[S3][0] as u32) & 31));
                    c.g[V0][0] = c.g[V1][0] & c.g[A1][0];
                    let t = c.g[V0][0] == 0u64;
                    c.g[S5][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x003d0acc;
                        continue;
                    }
                    pc = 0x003cfc9c;
                    continue;
                }
                0x003cfc9c => {
                    c.cycles += 10;
                    c.g[V0][0] = c.lw((c.g[S7][0] as u32).wrapping_sub(0xbe0));
                    c.g[A0][0] = 0xffffffffff000000;
                    c.g[A0][0] = c.g[A0][0] & c.g[V1][0];
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x30));
                    c.g[A0][0] = c.g[A0][0] & c.g[V1][0];
                    c.g[RA][0] = sx(0x003cfcb8);
                    c.g[A0][0] = c.g[A0][0] | c.g[A1][0];
                    Callee {
                        addr: 0x003d5290,
                        f: ee::s14::PATH_FindTrack,
                    }
                    .call(c, 0x003cfcb8)?;
                    c.g[S2][0] = c.g[V0][0];

                    if c.g[S2][0] == 0u64 {
                        c.g[S3][0] = c.g[S5][0];
                        pc = 0x003d0ad0;
                        continue;
                    }
                    pc = 0x003cfcc4;
                    continue;
                }
                0x003cfcc4 => {
                    c.cycles += 6;
                    c.g[V0][0] = c.lbu((c.g[S1][0] as u32).wrapping_add(0x9));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                    c.g[A0][0] = c.g[V0][0] & 0xff;
                    c.g[V1][0] = (c.g[A0][0] < 0x10u64) as u64;
                    let t = c.g[V1][0] == 0u64;
                    c.g[V0][0] = 0x490000;
                    if t {
                        pc = 0x003d0abc;
                        continue;
                    }
                    pc = 0x003cfcdc;
                    continue;
                }
                0x003cfcdc => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[A0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x5a30));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x003cfcf4 => {
                    c.cycles += 8;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x130));
                    c.g[V0][0] = 0x450000;
                    c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_sub(0xbc8));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(c.g[A0][0] as u32));
                    c.g[V1][0] = (c.g[V1][0] < c.g[S4][0]) as u64;
                    let t = c.g[V1][0] != 0u64;
                    c.g[S5][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x003d0acc;
                        continue;
                    }
                    pc = 0x003cfd14;
                    continue;
                }
                0x003cfd14 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d0ac0;
                        continue;
                    }
                    pc = 0x003cfd1c;
                    continue;
                }
                0x003cfd1c => {
                    c.cycles += 8;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x54));
                    c.g[RA][0] = sx(0x003cfd28);
                    c.g[S5][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    call_ptr(c, 0x002aec28, 0x003cfd28)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x003cfd34);
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x110));
                    Callee {
                        addr: 0x003d32b8,
                        f: ee::s14::PATH_TrackGetBeatPos,
                    }
                    .call(c, 0x003cfd34)?;
                    let t = (c.g[V0][0] as i64) < 0;
                    c.g[V0][0] = 0x2;
                    if t {
                        pc = 0x003d0acc;
                        continue;
                    }
                    pc = 0x003cfd3c;
                    continue;
                }
                0x003cfd3c => {
                    c.cycles += 7;
                    c.g[T0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                    c.sb((c.g[S1][0] as u32).wrapping_add(0x9), c.g[V0][0]);
                    c.g[V1][0] = 0x1;
                    c.g[V0][0] = sx((c.g[T0][0] as u32) >> 4);
                    c.g[A3][0] = c.g[V0][0] & 0xf;

                    if c.g[A3][0] == c.g[V1][0] {
                        c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x124));
                        pc = 0x003cfd84;
                        continue;
                    }
                    pc = 0x003cfd58;
                    continue;
                }
                0x003cfd58 => {
                    c.cycles += 2;
                    let t = c.g[A3][0] == 0u64;
                    c.g[T1][0] = 0x2;
                    if t {
                        pc = 0x003cfd78;
                        continue;
                    }
                    pc = 0x003cfd60;
                    continue;
                }
                0x003cfd60 => {
                    c.cycles += 2;
                    let t = c.g[A3][0] == c.g[T1][0];
                    c.g[V0][0] = 0x3;
                    if t {
                        pc = 0x003cfd8c;
                        continue;
                    }
                    pc = 0x003cfd68;
                    continue;
                }
                0x003cfd68 => {
                    c.cycles += 2;
                    let t = c.g[A3][0] == c.g[V0][0];
                    c.g[S3][0] = c.g[S5][0];
                    if t {
                        pc = 0x003cfd98;
                        continue;
                    }
                    pc = 0x003cfd70;
                    continue;
                }
                0x003cfd70 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = ((c.g[S3][0] as i64) < 24i64) as u64;
                    if t {
                        pc = 0x003d0ad4;
                        continue;
                    }
                    pc = 0x003cfd78;
                    continue;
                }
                0x003cfd78 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x120));
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                    if t {
                        pc = 0x003d0acc;
                        continue;
                    }
                    pc = 0x003cfd84;
                    continue;
                }
                0x003cfd84 => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                    if t {
                        pc = 0x003d0acc;
                        continue;
                    }
                    pc = 0x003cfd8c;
                    continue;
                }
                0x003cfd8c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x128));
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                    if t {
                        pc = 0x003d0acc;
                        continue;
                    }
                    pc = 0x003cfd98;
                    continue;
                }
                0x003cfd98 => {
                    c.cycles += 11;
                    c.g[V0][0] = c.lw((c.g[S7][0] as u32).wrapping_sub(0xbe0));
                    c.g[A2][0] = c.g[T0][0] & 0xf;
                    c.g[V1][0] = c.lh((c.g[S2][0] as u32).wrapping_add(0x36));
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x38));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 1);
                    c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x34));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[V0][0] = c.lh(c.g[V1][0] as u32);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    let t = c.g[A2][0] != 0u64;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    if t {
                        pc = 0x003cfdf0;
                        continue;
                    }
                    pc = 0x003cfdc4;
                    continue;
                }
                0x003cfdc4 => {
                    c.cycles += 11;
                    c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = 0xffffffffff000000;
                    c.g[V1][0] = c.g[V1][0] | 0xfff;
                    c.g[A0][0] = 0xfffffffffffffff0;
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 20);
                    c.g[V1][0] = c.g[T0][0] & c.g[V1][0];
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 12);
                    c.g[V1][0] = c.g[V1][0] | c.g[V0][0];
                    c.g[V1][0] = c.g[V1][0] & c.g[A0][0];
                    c.g[V1][0] = c.g[V1][0] | 0x1;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0xc), c.g[V1][0]);
                    pc = 0x003cfdf0;
                    continue;
                }
                0x003cfdf0 => {
                    c.cycles += 7;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                    c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 12);
                    c.g[V0][0] = c.g[V0][0] & 0xfff;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) >> 20);
                    let t = c.g[V0][0] == c.g[V1][0];
                    c.g[V0][0] = 0x450000;
                    if t {
                        pc = 0x003cfe28;
                        continue;
                    }
                    pc = 0x003cfe0c;
                    continue;
                }
                0x003cfe0c => {
                    c.cycles += 7;
                    c.sb((c.g[S1][0] as u32).wrapping_add(0x9), c.g[T1][0]);
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x128));
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_sub(0xbc8));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0xc), c.g[V1][0]);
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x130));
                    let t = true;
                    c.sw((c.g[A1][0] as u32).wrapping_add(0x8), c.g[A0][0]);
                    if t {
                        pc = 0x003d0acc;
                        continue;
                    }
                    pc = 0x003cfe28;
                    continue;
                }
                0x003cfe28 => {
                    c.cycles += 2;
                    let t = true;
                    c.sb((c.g[S1][0] as u32).wrapping_add(0x9), c.g[A3][0]);
                    if t {
                        pc = 0x003d0acc;
                        continue;
                    }
                    pc = 0x003cfe30;
                    continue;
                }
                0x003cfe30 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[V1][0] = c.g[S2][0];
                    c.g[V0][0] = c.g[S2][0] & 0x7;
                    let t = c.g[V0][0] == 0u64;
                    c.g[FP][0] = c.g[S2][0] | c.g[SP][0];
                    if t {
                        pc = 0x003cfea8;
                        continue;
                    }
                    pc = 0x003cfe44;
                    continue;
                }
                0x003cfe44 => {
                    c.cycles += 4;
                    c.g[S5][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x100));
                    c.g[T0][0] = sx((c.g[S4][0] as u32) << 16);
                    c.g[V0][0] = sx((c.g[S4][0] as u32) << 8);
                    pc = 0x003cfe54;
                    continue;
                }
                0x003cfe54 => {
                    c.cycles += 19;
                    c.ldl(6, (c.g[V1][0] as u32).wrapping_add(0x7));
                    c.ldr(6, c.g[V1][0] as u32);
                    c.ldl(7, (c.g[V1][0] as u32).wrapping_add(0xf));
                    c.ldr(7, (c.g[V1][0] as u32).wrapping_add(0x8));
                    c.ldl(9, (c.g[V1][0] as u32).wrapping_add(0x17));
                    c.ldr(9, (c.g[V1][0] as u32).wrapping_add(0x10));
                    c.ldl(10, (c.g[V1][0] as u32).wrapping_add(0x1f));
                    c.ldr(10, (c.g[V1][0] as u32).wrapping_add(0x18));
                    c.sdl(6, (c.g[A0][0] as u32).wrapping_add(0x7));
                    c.sdr(6, c.g[A0][0] as u32);
                    c.sdl(7, (c.g[A0][0] as u32).wrapping_add(0xf));
                    c.sdr(7, (c.g[A0][0] as u32).wrapping_add(0x8));
                    c.sdl(9, (c.g[A0][0] as u32).wrapping_add(0x17));
                    c.sdr(9, (c.g[A0][0] as u32).wrapping_add(0x10));
                    c.sdl(10, (c.g[A0][0] as u32).wrapping_add(0x1f));
                    c.sdr(10, (c.g[A0][0] as u32).wrapping_add(0x18));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                    let t = c.g[V1][0] != c.g[A1][0];
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x20));
                    if t {
                        if back_edge_unwinds(c, 0x003cfe54) {
                            return Ok(());
                        }
                        pc = 0x003cfe54;
                        continue;
                    }
                    pc = 0x003cfea0;
                    continue;
                }
                0x003cfea0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S0][0] = sx(((c.g[T0][0] as u32) as i32 >> 16) as u32);
                    if t {
                        pc = 0x003cfee8;
                        continue;
                    }
                    pc = 0x003cfea8;
                    continue;
                }
                0x003cfea8 => {
                    c.cycles += 4;
                    c.g[S5][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x100));
                    c.g[T0][0] = sx((c.g[S4][0] as u32) << 16);
                    c.g[V0][0] = sx((c.g[S4][0] as u32) << 8);
                    pc = 0x003cfeb8;
                    continue;
                }
                0x003cfeb8 => {
                    c.cycles += 11;
                    c.g[A2][0] = c.ld(c.g[V1][0] as u32);
                    c.g[A3][0] = c.ld((c.g[V1][0] as u32).wrapping_add(0x8));
                    c.g[T1][0] = c.ld((c.g[V1][0] as u32).wrapping_add(0x10));
                    c.g[T2][0] = c.ld((c.g[V1][0] as u32).wrapping_add(0x18));
                    c.sd(c.g[A0][0] as u32, c.g[A2][0]);
                    c.sd((c.g[A0][0] as u32).wrapping_add(0x8), c.g[A3][0]);
                    c.sd((c.g[A0][0] as u32).wrapping_add(0x10), c.g[T1][0]);
                    c.sd((c.g[A0][0] as u32).wrapping_add(0x18), c.g[T2][0]);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                    let t = c.g[V1][0] != c.g[A1][0];
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x20));
                    if t {
                        if back_edge_unwinds(c, 0x003cfeb8) {
                            return Ok(());
                        }
                        pc = 0x003cfeb8;
                        continue;
                    }
                    pc = 0x003cfee4;
                    continue;
                }
                0x003cfee4 => {
                    c.cycles += 1;
                    c.g[S0][0] = sx(((c.g[T0][0] as u32) as i32 >> 16) as u32);
                    pc = 0x003cfee8;
                    continue;
                }
                0x003cfee8 => {
                    c.cycles += 12;
                    c.g[S3][0] = sx(((c.g[V0][0] as u32) as i32 >> 24) as u32);
                    c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1f));
                    c.ldl(5, (c.g[V1][0] as u32).wrapping_add(0x7));
                    c.ldr(5, c.g[V1][0] as u32);
                    c.ldl(6, (c.g[V1][0] as u32).wrapping_add(0xf));
                    c.ldr(6, (c.g[V1][0] as u32).wrapping_add(0x8));
                    c.sdl(5, (c.g[A0][0] as u32).wrapping_add(0x7));
                    c.sdr(5, c.g[A0][0] as u32);
                    c.sdl(6, (c.g[A0][0] as u32).wrapping_add(0xf));
                    c.g[V0][0] = (c.g[V0][0] < 0x10u64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.sdr(6, (c.g[A0][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003cff30;
                        continue;
                    }
                    pc = 0x003cff18;
                    continue;
                }
                0x003cff18 => {
                    c.cycles += 6;
                    c.g[V0][0] = sx(0u32.wrapping_sub(c.g[S0][0] as u32));
                    c.g[V1][0] = c.lw((c.g[S7][0] as u32).wrapping_sub(0xbe0));
                    c.g[V0][0] = c.g[V0][0] & 0xf;
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 1);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[S0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0xbc));
                    pc = 0x003cff30;
                    continue;
                }
                0x003cff30 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[S3][0] as i64) < -15i64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = ((c.g[S0][0] as i64) < -31i64) as u64;
                    if t {
                        pc = 0x003cff58;
                        continue;
                    }
                    pc = 0x003cff3c;
                    continue;
                }
                0x003cff3c => {
                    c.cycles += 2;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = sx(0u32.wrapping_sub(c.g[S3][0] as u32));
                    if t {
                        pc = 0x003cff58;
                        continue;
                    }
                    pc = 0x003cff44;
                    continue;
                }
                0x003cff44 => {
                    c.cycles += 5;
                    c.g[V1][0] = c.lw((c.g[S7][0] as u32).wrapping_sub(0xbe0));
                    c.g[V0][0] = c.g[V0][0] & 0xf;
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 1);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[S3][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0xbc));
                    pc = 0x003cff58;
                    continue;
                }
                0x003cff58 => {
                    c.cycles += 2;
                    let t = (c.g[S0][0] as i64) < 0;
                    c.g[V1][0] = 0x450000;
                    if t {
                        pc = 0x003cff78;
                        continue;
                    }
                    pc = 0x003cff60;
                    continue;
                }
                0x003cff60 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.lw((c.g[S7][0] as u32).wrapping_sub(0xbe0));
                    c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x34));
                    c.g[V0][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x12));
                    c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[S0][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = 0x450000;
                    if t {
                        pc = 0x003cffa0;
                        continue;
                    }
                    pc = 0x003cff78;
                    continue;
                }
                0x003cff78 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_sub(0xbc4));
                    c.g[V0][0] = c.g[V0][0] & 0x20;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = 0x490000;
                    if t {
                        pc = 0x003cff94;
                        continue;
                    }
                    pc = 0x003cff88;
                    continue;
                }
                0x003cff88 => {
                    c.cycles += 3;
                    c.g[A1][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x003cff94);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x59d0));
                    Callee {
                        addr: 0x003d1658,
                        f: ee::s14::PATH_DebugPrintf,
                    }
                    .call(c, 0x003cff94)?;
                    pc = 0x003cff94;
                    continue;
                }
                0x003cff94 => {
                    c.cycles += 3;
                    c.g[S0][0] = 0xffffffffffffffff;
                    let t = true;
                    c.g[T0][0] = c.lhu((c.g[S2][0] as u32).wrapping_add(0x36));
                    if t {
                        pc = 0x003cffc4;
                        continue;
                    }
                    pc = 0x003cffa0;
                    continue;
                }
                0x003cffa0 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0xffffffffffffffdf;
                    let t = c.g[S0][0] != c.g[V0][0];
                    c.g[V0][0] = 0xffffffffffffffe0;
                    if t {
                        pc = 0x003cffb8;
                        continue;
                    }
                    pc = 0x003cffac;
                    continue;
                }
                0x003cffac => {
                    c.cycles += 3;
                    c.g[S0][0] = c.lh((c.g[S2][0] as u32).wrapping_add(0x36));
                    let t = true;
                    c.g[T0][0] = c.lhu((c.g[S2][0] as u32).wrapping_add(0x36));
                    if t {
                        pc = 0x003cffc4;
                        continue;
                    }
                    pc = 0x003cffb8;
                    continue;
                }
                0x003cffb8 => {
                    c.cycles += 2;
                    let t = c.g[S3][0] != c.g[V0][0];
                    c.g[T0][0] = c.lhu((c.g[S2][0] as u32).wrapping_add(0x36));
                    if t {
                        pc = 0x003cffc4;
                        continue;
                    }
                    pc = 0x003cffc0;
                    continue;
                }
                0x003cffc0 => {
                    c.cycles += 1;
                    c.g[S3][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
                    pc = 0x003cffc4;
                    continue;
                }
                0x003cffc4 => {
                    c.cycles += 2;
                    let t = (c.g[S3][0] as i64) < 0;
                    c.g[A0][0] = c.lw((c.g[S7][0] as u32).wrapping_sub(0xbe0));
                    if t {
                        pc = 0x003d0048;
                        continue;
                    }
                    pc = 0x003cffcc;
                    continue;
                }
                0x003cffcc => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x34));
                    c.g[V1][0] = c.lhu((c.g[V0][0] as u32).wrapping_add(0x12));
                    let t = c.g[V1][0] == 0u64;
                    c.g[A2][0] = 0u64;
                    if t {
                        pc = 0x003d0034;
                        continue;
                    }
                    pc = 0x003cffdc;
                    continue;
                }
                0x003cffdc => {
                    c.cycles += 3;
                    c.g[A0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x38));
                    c.g[T1][0] = c.g[V0][0];
                    c.g[A3][0] = c.g[V1][0];
                    pc = 0x003cffe8;
                    continue;
                }
                0x003cffe8 => {
                    c.cycles += 8;
                    c.g[V1][0] = c.lh(c.g[A0][0] as u32);
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[A1][0] = sx((c.g[T1][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[A1][0] as u32);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 21);
                    c.g[V0][0] = c.g[V0][0] & 0x3f;

                    if c.g[V0][0] != c.g[S3][0] {
                        c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1));
                        pc = 0x003d0024;
                        continue;
                    }
                    pc = 0x003d0008;
                    continue;
                }
                0x003d0008 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lh(c.g[A1][0] as u32);

                    if c.g[V0][0] != 0u64 {
                        c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1));
                        pc = 0x003d0024;
                        continue;
                    }
                    pc = 0x003d0014;
                    continue;
                }
                0x003d0014 => {
                    c.cycles += 3;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x1));

                    if c.g[S0][0] == 0u64 {
                        c.g[S0][0] = c.g[A2][0];
                        pc = 0x003d0030;
                        continue;
                    }
                    pc = 0x003d0020;
                    continue;
                }
                0x003d0020 => {
                    c.cycles += 1;
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1));
                    pc = 0x003d0024;
                    continue;
                }
                0x003d0024 => {
                    c.cycles += 3;
                    c.g[V0][0] = (c.g[A2][0] < c.g[A3][0]) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x2));
                    if t {
                        if back_edge_unwinds(c, 0x003cffe8) {
                            return Ok(());
                        }
                        pc = 0x003cffe8;
                        continue;
                    }
                    pc = 0x003d0030;
                    continue;
                }
                0x003d0030 => {
                    c.cycles += 1;
                    c.g[A0][0] = c.lw((c.g[S7][0] as u32).wrapping_sub(0xbe0));
                    pc = 0x003d0034;
                    continue;
                }
                0x003d0034 => {
                    c.cycles += 5;
                    c.g[A1][0] = 0xffffffffffffffff;
                    c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x34));
                    c.g[V0][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x12));
                    c.g[V0][0] = (c.g[A2][0] < c.g[V0][0]) as u64;
                    if c.g[V0][0] == 0 {
                        c.g[S0][0] = c.g[A1][0];
                    }
                    pc = 0x003d0048;
                    continue;
                }
                0x003d0048 => {
                    c.cycles += 5;
                    c.g[V1][0] = sx((c.g[T0][0] as u32) << 16);
                    c.g[V0][0] = 0x1000000;
                    c.g[V0][0] = c.g[S4][0] & c.g[V0][0];
                    let t = c.g[V0][0] == 0u64;
                    c.g[S6][0] = sx(((c.g[V1][0] as u32) as i32 >> 16) as u32);
                    if t {
                        pc = 0x003d006c;
                        continue;
                    }
                    pc = 0x003d005c;
                    continue;
                }
                0x003d005c => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x003d0064);
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x54));
                    call_ptr(c, 0x002af838, 0x003d0064)?;
                    let t = true;
                    c.g[T2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x138));
                    if t {
                        pc = 0x003d00b0;
                        continue;
                    }
                    pc = 0x003d006c;
                    continue;
                }
                0x003d006c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V0][0] == 0u64;
                    c.g[T2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x138));
                    if t {
                        pc = 0x003d00b0;
                        continue;
                    }
                    pc = 0x003d0078;
                    continue;
                }
                0x003d0078 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lbu((c.g[S2][0] as u32).wrapping_add(0x2f));
                    let t = c.g[V0][0] != 0u64;
                    c.g[S3][0] = 0xffffffffffffd8f1;
                    if t {
                        pc = 0x003d00b4;
                        continue;
                    }
                    pc = 0x003d0084;
                    continue;
                }
                0x003d0084 => {
                    c.cycles += 6;
                    c.g[RA][0] = sx(0x003d008c);
                    c.g[A0][0] = c.g[S2][0];
                    Callee {
                        addr: 0x003d0cc8,
                        f: ee::s14::PATH_TrackGetStatus,
                    }
                    .call(c, 0x003d008c)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x100));
                    c.g[V0][0] = 0x2;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x138));
                    if t {
                        pc = 0x003d00ac;
                        continue;
                    }
                    pc = 0x003d009c;
                    continue;
                }
                0x003d009c => {
                    c.cycles += 4;
                    c.g[V1][0] = c.g[V1][0] ^ 0x5;
                    c.g[V0][0] = 0xffffffffffffd8f1;
                    if c.g[V1][0] != 0 {
                        c.g[T1][0] = c.g[V0][0];
                    }
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x138), c.g[T1][0]);
                    pc = 0x003d00ac;
                    continue;
                }
                0x003d00ac => {
                    c.cycles += 1;
                    c.g[T2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x138));
                    pc = 0x003d00b0;
                    continue;
                }
                0x003d00b0 => {
                    c.cycles += 1;
                    c.g[S3][0] = 0xffffffffffffd8f1;
                    pc = 0x003d00b4;
                    continue;
                }
                0x003d00b4 => {
                    c.cycles += 2;
                    let t = c.g[T2][0] == c.g[S3][0];
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x138));
                    if t {
                        pc = 0x003d00e0;
                        continue;
                    }
                    pc = 0x003d00bc;
                    continue;
                }
                0x003d00bc => {
                    c.cycles += 9;
                    c.g[A2][0] = c.lbu((c.g[S2][0] as u32).wrapping_add(0x1));
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x003d00cc);
                    c.g[A1][0] = c.g[S0][0];
                    Callee {
                        addr: 0x003d3900,
                        f: ee::s14::PATH_TrackQueueNode,
                    }
                    .call(c, 0x003d00cc)?;
                    c.sh((c.g[S2][0] as u32).wrapping_add(0x36), c.g[V0][0]);
                    c.g[RA][0] = sx(0x003d00d8);
                    c.g[A0][0] = c.g[S2][0];
                    Callee {
                        addr: 0x003d41a8,
                        f: ee::s14::PATH_TrackSubmitQueue,
                    }
                    .call(c, 0x003d00d8)?;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x138), c.g[V0][0]);
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x138));
                    pc = 0x003d00e0;
                    continue;
                }
                0x003d00e0 => {
                    c.cycles += 2;

                    if (c.g[V0][0] as i64) >= 0 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d0ac0;
                        continue;
                    }
                    pc = 0x003d00e8;
                    continue;
                }
                0x003d00e8 => {
                    c.cycles += 3;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x138));
                    let t = c.g[V1][0] == c.g[S3][0];
                    c.g[V1][0] = c.lw((c.g[S7][0] as u32).wrapping_sub(0xbe0));
                    if t {
                        pc = 0x003d0acc;
                        continue;
                    }
                    pc = 0x003d00f4;
                    continue;
                }
                0x003d00f4 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x134));
                    c.g[V0][0] = c.g[FP][0] & 0x7;
                    c.g[A1][0] = c.g[SP][0];
                    let t = c.g[V0][0] == 0u64;
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x91c), c.g[A2][0]);
                    if t {
                        pc = 0x003d0164;
                        continue;
                    }
                    pc = 0x003d010c;
                    continue;
                }
                0x003d010c => {
                    c.cycles += 1;
                    c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x100));
                    pc = 0x003d0110;
                    continue;
                }
                0x003d0110 => {
                    c.cycles += 19;
                    c.ldl(7, (c.g[A1][0] as u32).wrapping_add(0x7));
                    c.ldr(7, c.g[A1][0] as u32);
                    c.ldl(8, (c.g[A1][0] as u32).wrapping_add(0xf));
                    c.ldr(8, (c.g[A1][0] as u32).wrapping_add(0x8));
                    c.ldl(9, (c.g[A1][0] as u32).wrapping_add(0x17));
                    c.ldr(9, (c.g[A1][0] as u32).wrapping_add(0x10));
                    c.ldl(10, (c.g[A1][0] as u32).wrapping_add(0x1f));
                    c.ldr(10, (c.g[A1][0] as u32).wrapping_add(0x18));
                    c.sdl(7, (c.g[A0][0] as u32).wrapping_add(0x7));
                    c.sdr(7, c.g[A0][0] as u32);
                    c.sdl(8, (c.g[A0][0] as u32).wrapping_add(0xf));
                    c.sdr(8, (c.g[A0][0] as u32).wrapping_add(0x8));
                    c.sdl(9, (c.g[A0][0] as u32).wrapping_add(0x17));
                    c.sdr(9, (c.g[A0][0] as u32).wrapping_add(0x10));
                    c.sdl(10, (c.g[A0][0] as u32).wrapping_add(0x1f));
                    c.sdr(10, (c.g[A0][0] as u32).wrapping_add(0x18));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x20));
                    let t = c.g[A1][0] != c.g[V0][0];
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x20));
                    if t {
                        if back_edge_unwinds(c, 0x003d0110) {
                            return Ok(());
                        }
                        pc = 0x003d0110;
                        continue;
                    }
                    pc = 0x003d015c;
                    continue;
                }
                0x003d015c => {
                    c.cycles += 2;
                    let t = true;

                    if t {
                        pc = 0x003d0194;
                        continue;
                    }
                    pc = 0x003d0164;
                    continue;
                }
                0x003d0164 => {
                    c.cycles += 1;
                    c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x100));
                    pc = 0x003d0168;
                    continue;
                }
                0x003d0168 => {
                    c.cycles += 11;
                    c.g[V1][0] = c.ld(c.g[A1][0] as u32);
                    c.g[A2][0] = c.ld((c.g[A1][0] as u32).wrapping_add(0x8));
                    c.g[A3][0] = c.ld((c.g[A1][0] as u32).wrapping_add(0x10));
                    c.g[T0][0] = c.ld((c.g[A1][0] as u32).wrapping_add(0x18));
                    c.sd(c.g[A0][0] as u32, c.g[V1][0]);
                    c.sd((c.g[A0][0] as u32).wrapping_add(0x8), c.g[A2][0]);
                    c.sd((c.g[A0][0] as u32).wrapping_add(0x10), c.g[A3][0]);
                    c.sd((c.g[A0][0] as u32).wrapping_add(0x18), c.g[T0][0]);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x20));
                    let t = c.g[A1][0] != c.g[V0][0];
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x20));
                    if t {
                        if back_edge_unwinds(c, 0x003d0168) {
                            return Ok(());
                        }
                        pc = 0x003d0168;
                        continue;
                    }
                    pc = 0x003d0194;
                    continue;
                }
                0x003d0194 => {
                    c.cycles += 9;
                    c.ldl(9, (c.g[A1][0] as u32).wrapping_add(0x7));
                    c.ldr(9, c.g[A1][0] as u32);
                    c.ldl(10, (c.g[A1][0] as u32).wrapping_add(0xf));
                    c.ldr(10, (c.g[A1][0] as u32).wrapping_add(0x8));
                    c.sdl(9, (c.g[A0][0] as u32).wrapping_add(0x7));
                    c.sdr(9, c.g[A0][0] as u32);
                    c.sdl(10, (c.g[A0][0] as u32).wrapping_add(0xf));
                    let t = true;
                    c.sdr(10, (c.g[A0][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d0acc;
                        continue;
                    }
                    pc = 0x003d01b8;
                    continue;
                }
                0x003d01b8 => {
                    c.cycles += 9;
                    c.g[S0][0] = c.g[S4][0] & 0x1;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x54));
                    c.g[A1][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x003d01cc);
                    c.g[S5][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    call_ptr(c, 0x002af7a0, 0x003d01cc)?;
                    c.sb((c.g[S2][0] as u32).wrapping_add(0x3), c.g[S0][0]);
                    c.g[V1][0] = 0x4000000;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d0ac4;
                        continue;
                    }
                    pc = 0x003d01dc;
                    continue;
                }
                0x003d01dc => {
                    c.cycles += 13;
                    c.g[A3][0] = c.lw((c.g[S7][0] as u32).wrapping_sub(0xbe0));
                    c.g[V1][0] = sx((c.g[S4][0] as u32) << 17);
                    c.g[V1][0] = sx(((c.g[V1][0] as u32) as i32 >> 25) as u32);
                    c.g[V0][0] = sx((c.g[S4][0] as u32) >> 16);
                    c.g[A1][0] = sx((c.g[S4][0] as u32) << 24);
                    c.sw((c.g[A3][0] as u32).wrapping_add(0x14), c.g[V0][0]);
                    c.g[A2][0] = c.g[V1][0];
                    c.sw((c.g[A3][0] as u32).wrapping_add(0x18), c.g[V1][0]);
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x003d0208);
                    c.g[A1][0] = sx(((c.g[A1][0] as u32) as i32 >> 24) as u32);
                    Callee {
                        addr: 0x003d6378,
                        f: ee::s14::PATH_TrackStartVolumeFade,
                    }
                    .call(c, 0x003d0208)?;
                    let t = true;
                    c.g[S5][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x003d0abc;
                        continue;
                    }
                    pc = 0x003d0210;
                    continue;
                }
                0x003d0210 => {
                    c.cycles += 13;
                    c.g[A3][0] = c.lw((c.g[S7][0] as u32).wrapping_sub(0xbe0));
                    c.g[V1][0] = sx((c.g[S4][0] as u32) << 17);
                    c.g[V1][0] = sx(((c.g[V1][0] as u32) as i32 >> 25) as u32);
                    c.g[V0][0] = sx((c.g[S4][0] as u32) >> 16);
                    c.g[A1][0] = sx((c.g[S4][0] as u32) << 24);
                    c.sw((c.g[A3][0] as u32).wrapping_add(0x1c), c.g[V0][0]);
                    c.g[A2][0] = c.g[V1][0];
                    c.sw((c.g[A3][0] as u32).wrapping_add(0x20), c.g[V1][0]);
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x003d023c);
                    c.g[A1][0] = sx(((c.g[A1][0] as u32) as i32 >> 24) as u32);
                    Callee {
                        addr: 0x003d63f8,
                        f: ee::s14::PATH_TrackStartAuxSendFade,
                    }
                    .call(c, 0x003d023c)?;
                    let t = true;
                    c.g[S5][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x003d0abc;
                        continue;
                    }
                    pc = 0x003d0244;
                    continue;
                }
                0x003d0244 => {
                    c.cycles += 13;
                    c.g[A3][0] = c.lw((c.g[S7][0] as u32).wrapping_sub(0xbe0));
                    c.g[V1][0] = sx((c.g[S4][0] as u32) << 17);
                    c.g[V1][0] = sx(((c.g[V1][0] as u32) as i32 >> 25) as u32);
                    c.g[V0][0] = sx((c.g[S4][0] as u32) >> 16);
                    c.g[A1][0] = sx((c.g[S4][0] as u32) << 24);
                    c.sw((c.g[A3][0] as u32).wrapping_add(0x24), c.g[V0][0]);
                    c.g[A2][0] = c.g[V1][0];
                    c.sw((c.g[A3][0] as u32).wrapping_add(0x28), c.g[V1][0]);
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x003d0270);
                    c.g[A1][0] = sx(((c.g[A1][0] as u32) as i32 >> 24) as u32);
                    Callee {
                        addr: 0x003d6448,
                        f: ee::s14::PATH_TrackStartFade3,
                    }
                    .call(c, 0x003d0270)?;
                    let t = true;
                    c.g[S5][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x003d0abc;
                        continue;
                    }
                    pc = 0x003d0278;
                    continue;
                }
                0x003d0278 => {
                    c.cycles += 9;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x54));
                    c.g[A1][0] = sx((c.g[S4][0] as u32) << 24);
                    c.g[A2][0] = sx((c.g[S4][0] as u32) << 16);
                    c.g[A1][0] = sx(((c.g[A1][0] as u32) as i32 >> 24) as u32);
                    c.g[A2][0] = sx(((c.g[A2][0] as u32) as i32 >> 24) as u32);
                    c.g[RA][0] = sx(0x003d0294);
                    c.g[S5][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    call_ptr(c, 0x002af4e0, 0x003d0294)?;
                    let t = true;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d02f8;
                        continue;
                    }
                    pc = 0x003d029c;
                    continue;
                }
                0x003d029c => {
                    c.cycles += 7;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x54));
                    c.g[A1][0] = sx((c.g[S4][0] as u32) << 24);
                    c.g[A1][0] = sx(((c.g[A1][0] as u32) as i32 >> 24) as u32);
                    c.g[RA][0] = sx(0x003d02b0);
                    c.g[S5][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    call_ptr(c, 0x002af580, 0x003d02b0)?;
                    let t = true;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d02f8;
                        continue;
                    }
                    pc = 0x003d02b8;
                    continue;
                }
                0x003d02b8 => {
                    c.cycles += 16;
                    c.g[A0][0] = c.lw((c.g[S7][0] as u32).wrapping_sub(0xbe0));
                    c.g[V0][0] = sx((c.g[S4][0] as u32) << 24);
                    c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 23) as u32);
                    c.g[S5][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x40));
                    c.g[A1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x34));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[A0][0] = c.lh(c.g[V0][0] as u32);
                    c.g[A0][0] = sx((c.g[A0][0] as u32) << 2);
                    c.g[RA][0] = sx(0x003d02e4);
                    c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    Callee {
                        addr: 0x003d2068,
                        f: ee::s14::PATHI_copyevent,
                    }
                    .call(c, 0x003d02e4)?;
                    c.g[V1][0] = c.lw((c.g[S7][0] as u32).wrapping_sub(0xbe0));
                    c.g[A1][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x003d02f4);
                    c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x30));
                    Callee {
                        addr: 0x003d1f80,
                        f: ee::s14::PATH_AddEventToMaps,
                    }
                    .call(c, 0x003d02f4)?;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    pc = 0x003d02f8;
                    continue;
                }
                0x003d02f8 => {
                    c.cycles += 4;
                    c.g[V0][0] = 0x4000000;
                    c.g[V1][0] = c.g[V1][0] | c.g[V0][0];
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V1][0]);
                    if t {
                        pc = 0x003d0acc;
                        continue;
                    }
                    pc = 0x003d0308;
                    continue;
                }
                0x003d0308 => {
                    c.cycles += 5;
                    c.g[V0][0] = sx((c.g[S4][0] as u32) << 24);
                    c.g[V1][0] = 0xffffffffffffffff;
                    c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 24) as u32);
                    let t = c.g[V0][0] != c.g[V1][0];
                    c.g[A0][0] = c.lw((c.g[S7][0] as u32).wrapping_sub(0xbe0));
                    if t {
                        pc = 0x003d032c;
                        continue;
                    }
                    pc = 0x003d031c;
                    continue;
                }
                0x003d031c => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x003d0324);
                    Callee {
                        addr: 0x003d2218,
                        f: ee::s14::PATH_ClearEventMarkBits,
                    }
                    .call(c, 0x003d0324)?;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d0358;
                        continue;
                    }
                    pc = 0x003d032c;
                    continue;
                }
                0x003d032c => {
                    c.cycles += 11;
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 1);
                    c.g[A1][0] = sx((c.g[S4][0] as u32) << 16);
                    c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x40));
                    c.g[A1][0] = sx(((c.g[A1][0] as u32) as i32 >> 24) as u32);
                    c.g[A2][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x34));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[A0][0] = c.lh(c.g[V0][0] as u32);
                    c.g[A0][0] = sx((c.g[A0][0] as u32) << 2);
                    c.g[RA][0] = sx(0x003d0354);
                    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    Callee {
                        addr: 0x003d21c0,
                        f: ee::s14::PATH_SetEventMarkBit,
                    }
                    .call(c, 0x003d0354)?;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    pc = 0x003d0358;
                    continue;
                }
                0x003d0358 => {
                    c.cycles += 3;
                    c.g[V1][0] = 0x4000000;
                    let t = true;
                    c.g[S5][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x003d0ac4;
                        continue;
                    }
                    pc = 0x003d0364;
                    continue;
                }
                0x003d0364 => {
                    c.cycles += 7;
                    c.sb((c.g[S2][0] as u32).wrapping_add(0x34), c.g[S4][0]);
                    c.g[A0][0] = c.g[S2][0];
                    c.g[S5][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    c.g[RA][0] = sx(0x003d0378);
                    c.g[A1][0] = c.lb((c.g[A0][0] as u32).wrapping_add(0x4));
                    Callee {
                        addr: 0x003d62c8,
                        f: ee::s14::PATH_TrackSetVolume,
                    }
                    .call(c, 0x003d0378)?;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d0ac0;
                        continue;
                    }
                    pc = 0x003d0380;
                    continue;
                }
                0x003d0380 => {
                    c.cycles += 5;
                    c.g[V0][0] = sx((c.g[S4][0] as u32) << 8);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 24);
                    c.g[V0][0] = (c.g[V0][0] < 0x10u64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = sx((c.g[S4][0] as u32) << 16);
                    if t {
                        pc = 0x003d03ec;
                        continue;
                    }
                    pc = 0x003d0394;
                    continue;
                }
                0x003d0394 => {
                    c.cycles += 4;
                    c.g[V1][0] = 0xffffffffffffffdf;
                    c.g[A0][0] = sx(((c.g[V0][0] as u32) as i32 >> 16) as u32);
                    let t = c.g[A0][0] != c.g[V1][0];
                    c.g[V0][0] = 0xffffffffffffffe0;
                    if t {
                        pc = 0x003d03b8;
                        continue;
                    }
                    pc = 0x003d03a4;
                    continue;
                }
                0x003d03a4 => {
                    c.cycles += 5;
                    c.g[V1][0] = c.lhu((c.g[S2][0] as u32).wrapping_add(0x36));
                    c.g[V0][0] = 0xffffffffffff0000;
                    c.g[S4][0] = c.g[S4][0] & c.g[V0][0];
                    let t = true;
                    c.g[S4][0] = c.g[S4][0] | c.g[V1][0];
                    if t {
                        pc = 0x003d03d4;
                        continue;
                    }
                    pc = 0x003d03b8;
                    continue;
                }
                0x003d03b8 => {
                    c.cycles += 2;
                    let t = c.g[A0][0] != c.g[V0][0];
                    c.g[V0][0] = sx((c.g[S4][0] as u32) << 8);
                    if t {
                        pc = 0x003d03d8;
                        continue;
                    }
                    pc = 0x003d03c0;
                    continue;
                }
                0x003d03c0 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[S7][0] as u32).wrapping_sub(0xbe0));
                    c.g[V1][0] = 0xffffffffffff0000;
                    c.g[S4][0] = c.g[S4][0] & c.g[V1][0];
                    c.g[A0][0] = c.lhu((c.g[V0][0] as u32).wrapping_add(0x8));
                    c.g[S4][0] = c.g[S4][0] | c.g[A0][0];
                    pc = 0x003d03d4;
                    continue;
                }
                0x003d03d4 => {
                    c.cycles += 1;
                    c.g[V0][0] = sx((c.g[S4][0] as u32) << 8);
                    pc = 0x003d03d8;
                    continue;
                }
                0x003d03d8 => {
                    c.cycles += 5;
                    c.g[V1][0] = c.lw((c.g[S7][0] as u32).wrapping_sub(0xbe0));
                    c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 24) as u32);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 1);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.sh((c.g[V1][0] as u32).wrapping_add(0xbc), c.g[S4][0]);
                    pc = 0x003d03ec;
                    continue;
                }
                0x003d03ec => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = 0x4000000;
                    let t = true;
                    c.g[S5][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x003d0ac4;
                        continue;
                    }
                    pc = 0x003d03fc;
                    continue;
                }
                0x003d03fc => {
                    c.cycles += 7;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[A2][0] = c.g[V0][0];
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 16);
                    c.g[A0][0] = c.g[V0][0] & 0xf;
                    c.g[V1][0] = (c.g[A0][0] < 0x6u64) as u64;
                    let t = c.g[V1][0] == 0u64;
                    c.g[V0][0] = 0x490000;
                    if t {
                        pc = 0x003d09f8;
                        continue;
                    }
                    pc = 0x003d0418;
                    continue;
                }
                0x003d0418 => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[A0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x5a70));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x003d0430 => {
                    c.cycles += 6;
                    c.g[RA][0] = sx(0x003d0438);
                    c.g[A0][0] = c.g[S2][0];
                    Callee {
                        addr: 0x003d0cc8,
                        f: ee::s14::PATH_TrackGetStatus,
                    }
                    .call(c, 0x003d0438)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[V0][0] = 0x5;
                    let t = c.g[S4][0] == c.g[V0][0];
                    c.g[V0][0] = 0x6;
                    if t {
                        pc = 0x003d0488;
                        continue;
                    }
                    pc = 0x003d0448;
                    continue;
                }
                0x003d0448 => {
                    c.cycles += 2;
                    let t = c.g[S4][0] != c.g[V0][0];
                    c.g[A1][0] = 0x400000;
                    if t {
                        pc = 0x003d04a0;
                        continue;
                    }
                    pc = 0x003d0450;
                    continue;
                }
                0x003d0450 => {
                    c.cycles += 14;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = 0xfffffffffff00000;
                    c.g[V1][0] = c.g[V1][0] | 0xffff;
                    c.g[A0][0] = 0x20000;
                    c.g[V0][0] = c.g[V0][0] & c.g[V1][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[A0][0];
                    c.g[V1][0] = 0x4000000;
                    c.g[V0][0] = c.g[V0][0] | c.g[A1][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    c.g[V1][0] = c.lh((c.g[S2][0] as u32).wrapping_add(0x36));
                    c.sh((c.g[S1][0] as u32).wrapping_add(0xe), 0u64);
                    let t = true;
                    c.sh((c.g[S1][0] as u32).wrapping_add(0xc), c.g[V1][0]);
                    if t {
                        pc = 0x003d09f8;
                        continue;
                    }
                    pc = 0x003d0488;
                    continue;
                }
                0x003d0488 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x2;
                    let t = c.g[A0][0] != c.g[V0][0];
                    c.g[V1][0] = 0x4000000;
                    if t {
                        pc = 0x003d04a0;
                        continue;
                    }
                    pc = 0x003d0494;
                    continue;
                }
                0x003d0494 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    pc = 0x003d04a0;
                    continue;
                }
                0x003d04a0 => {
                    c.cycles += 2;
                    let t = c.g[S4][0] != c.g[A0][0];
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d04a8;
                    continue;
                }
                0x003d04a8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V1][0] = 0x4000000;
                    if t {
                        pc = 0x003d09f0;
                        continue;
                    }
                    pc = 0x003d04b0;
                    continue;
                }
                0x003d04b0 => {
                    c.cycles += 14;
                    c.g[A0][0] = c.lw((c.g[S7][0] as u32).wrapping_sub(0xbe0));
                    c.g[V0][0] = sx((c.g[A2][0] as u32) >> 23);
                    c.g[A1][0] = sx((c.g[S4][0] as u32) << 16);
                    c.g[T1][0] = c.g[V0][0] & 0x7;
                    c.g[A2][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x38));
                    c.g[V1][0] = sx(((c.g[A1][0] as u32) as i32 >> 15) as u32);
                    c.g[A3][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x34));
                    c.g[T0][0] = c.g[A1][0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A2][0] as u32));
                    c.g[A0][0] = (c.g[T1][0] < 0x7u64) as u64;
                    c.g[V0][0] = c.lh(c.g[V1][0] as u32);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    let t = c.g[A0][0] == 0u64;
                    c.g[A1][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    if t {
                        pc = 0x003d09f8;
                        continue;
                    }
                    pc = 0x003d04e8;
                    continue;
                }
                0x003d04e8 => {
                    c.cycles += 7;
                    c.g[V0][0] = 0x490000;
                    c.g[V1][0] = sx((c.g[T1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x5a90));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x003d0504 => {
                    c.cycles += 4;
                    c.g[V1][0] = sx(((c.g[S4][0] as u32) as i32 >> 16) as u32);
                    c.g[V0][0] = 0x1;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = ((c.g[V1][0] as i64) < 2i64) as u64;
                    if t {
                        pc = 0x003d0550;
                        continue;
                    }
                    pc = 0x003d0514;
                    continue;
                }
                0x003d0514 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x2;
                    if t {
                        pc = 0x003d052c;
                        continue;
                    }
                    pc = 0x003d051c;
                    continue;
                }
                0x003d051c => {
                    c.cycles += 2;

                    if c.g[V1][0] == 0u64 {
                        c.g[V1][0] = c.lh((c.g[S2][0] as u32).wrapping_add(0x36));
                        pc = 0x003d053c;
                        continue;
                    }
                    pc = 0x003d0524;
                    continue;
                }
                0x003d0524 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d052c;
                    continue;
                }
                0x003d052c => {
                    c.cycles += 2;

                    if c.g[V1][0] == c.g[V0][0] {
                        c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x30));
                        pc = 0x003d0594;
                        continue;
                    }
                    pc = 0x003d0534;
                    continue;
                }
                0x003d0534 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d053c;
                    continue;
                }
                0x003d053c => {
                    c.cycles += 3;
                    c.g[V0][0] = sx(((c.g[T0][0] as u32) as i32 >> 16) as u32);
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0548;
                    continue;
                }
                0x003d0548 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V1][0] = 0x4000000;
                    if t {
                        pc = 0x003d09f0;
                        continue;
                    }
                    pc = 0x003d0550;
                    continue;
                }
                0x003d0550 => {
                    c.cycles += 2;

                    if c.g[A1][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0558;
                    continue;
                }
                0x003d0558 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lh(c.g[A1][0] as u32);

                    if c.g[V0][0] != 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0564;
                    continue;
                }
                0x003d0564 => {
                    c.cycles += 3;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x30));

                    if c.g[V1][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0570;
                    continue;
                }
                0x003d0570 => {
                    c.cycles += 7;
                    c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = 0xfffffffffff00000;
                    c.g[V1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.g[V0][0] & c.g[A0][0];
                    c.g[V1][0] = c.g[V1][0] & c.g[A0][0];
                    let t = c.g[V0][0] != c.g[V1][0];
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d058c;
                    continue;
                }
                0x003d058c => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V1][0] = 0x4000000;
                    if t {
                        pc = 0x003d09f0;
                        continue;
                    }
                    pc = 0x003d0594;
                    continue;
                }
                0x003d0594 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = sx(((c.g[T0][0] as u32) as i32 >> 16) as u32);
                    if t {
                        pc = 0x003d09f8;
                        continue;
                    }
                    pc = 0x003d059c;
                    continue;
                }
                0x003d059c => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw(c.g[V0][0] as u32);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 21);
                    c.g[V0][0] = c.g[V0][0] & 0x3f;
                    let t = c.g[V0][0] != c.g[V1][0];
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d05b0;
                    continue;
                }
                0x003d05b0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V1][0] = 0x4000000;
                    if t {
                        pc = 0x003d09f0;
                        continue;
                    }
                    pc = 0x003d05b8;
                    continue;
                }
                0x003d05b8 => {
                    c.cycles += 4;
                    c.g[V1][0] = sx(((c.g[S4][0] as u32) as i32 >> 16) as u32);
                    c.g[V0][0] = 0x1;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = ((c.g[V1][0] as i64) < 2i64) as u64;
                    if t {
                        pc = 0x003d0604;
                        continue;
                    }
                    pc = 0x003d05c8;
                    continue;
                }
                0x003d05c8 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x2;
                    if t {
                        pc = 0x003d05e0;
                        continue;
                    }
                    pc = 0x003d05d0;
                    continue;
                }
                0x003d05d0 => {
                    c.cycles += 2;

                    if c.g[V1][0] == 0u64 {
                        c.g[V1][0] = c.lh((c.g[S2][0] as u32).wrapping_add(0x36));
                        pc = 0x003d05f0;
                        continue;
                    }
                    pc = 0x003d05d8;
                    continue;
                }
                0x003d05d8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d05e0;
                    continue;
                }
                0x003d05e0 => {
                    c.cycles += 2;

                    if c.g[V1][0] == c.g[V0][0] {
                        c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x30));
                        pc = 0x003d0648;
                        continue;
                    }
                    pc = 0x003d05e8;
                    continue;
                }
                0x003d05e8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d05f0;
                    continue;
                }
                0x003d05f0 => {
                    c.cycles += 3;
                    c.g[V0][0] = sx(((c.g[T0][0] as u32) as i32 >> 16) as u32);
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d05fc;
                    continue;
                }
                0x003d05fc => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V1][0] = 0x4000000;
                    if t {
                        pc = 0x003d09f0;
                        continue;
                    }
                    pc = 0x003d0604;
                    continue;
                }
                0x003d0604 => {
                    c.cycles += 3;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x30));

                    if c.g[V1][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0610;
                    continue;
                }
                0x003d0610 => {
                    c.cycles += 2;

                    if c.g[A1][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0618;
                    continue;
                }
                0x003d0618 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lh(c.g[A1][0] as u32);

                    if c.g[V0][0] != 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0624;
                    continue;
                }
                0x003d0624 => {
                    c.cycles += 7;
                    c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = 0xfffffffffff00000;
                    c.g[V1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.g[V0][0] & c.g[A0][0];
                    c.g[V1][0] = c.g[V1][0] & c.g[A0][0];
                    let t = c.g[V0][0] == c.g[V1][0];
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0640;
                    continue;
                }
                0x003d0640 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V1][0] = 0x4000000;
                    if t {
                        pc = 0x003d09f0;
                        continue;
                    }
                    pc = 0x003d0648;
                    continue;
                }
                0x003d0648 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = sx(((c.g[T0][0] as u32) as i32 >> 16) as u32);
                    if t {
                        pc = 0x003d09f8;
                        continue;
                    }
                    pc = 0x003d0650;
                    continue;
                }
                0x003d0650 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw(c.g[V0][0] as u32);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 21);
                    c.g[V0][0] = c.g[V0][0] & 0x3f;
                    let t = c.g[V0][0] == c.g[V1][0];
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0664;
                    continue;
                }
                0x003d0664 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V1][0] = 0x4000000;
                    if t {
                        pc = 0x003d09f0;
                        continue;
                    }
                    pc = 0x003d066c;
                    continue;
                }
                0x003d066c => {
                    c.cycles += 4;
                    c.g[V1][0] = sx(((c.g[S4][0] as u32) as i32 >> 16) as u32);
                    c.g[V0][0] = 0x1;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = ((c.g[V1][0] as i64) < 2i64) as u64;
                    if t {
                        pc = 0x003d06bc;
                        continue;
                    }
                    pc = 0x003d067c;
                    continue;
                }
                0x003d067c => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x2;
                    if t {
                        pc = 0x003d0694;
                        continue;
                    }
                    pc = 0x003d0684;
                    continue;
                }
                0x003d0684 => {
                    c.cycles += 2;

                    if c.g[V1][0] == 0u64 {
                        c.g[V1][0] = c.lh((c.g[S2][0] as u32).wrapping_add(0x36));
                        pc = 0x003d06a4;
                        continue;
                    }
                    pc = 0x003d068c;
                    continue;
                }
                0x003d068c => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0694;
                    continue;
                }
                0x003d0694 => {
                    c.cycles += 2;

                    if c.g[V1][0] == c.g[V0][0] {
                        c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x30));
                        pc = 0x003d0700;
                        continue;
                    }
                    pc = 0x003d069c;
                    continue;
                }
                0x003d069c => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d06a4;
                    continue;
                }
                0x003d06a4 => {
                    c.cycles += 1;
                    c.g[V0][0] = sx(((c.g[T0][0] as u32) as i32 >> 16) as u32);
                    pc = 0x003d06a8;
                    continue;
                }
                0x003d06a8 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[V1][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d06b4;
                    continue;
                }
                0x003d06b4 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V1][0] = 0x4000000;
                    if t {
                        pc = 0x003d09f0;
                        continue;
                    }
                    pc = 0x003d06bc;
                    continue;
                }
                0x003d06bc => {
                    c.cycles += 3;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x30));

                    if c.g[A0][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d06c8;
                    continue;
                }
                0x003d06c8 => {
                    c.cycles += 2;

                    if c.g[A1][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d06d0;
                    continue;
                }
                0x003d06d0 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lh(c.g[A1][0] as u32);

                    if c.g[V0][0] != 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d06dc;
                    continue;
                }
                0x003d06dc => {
                    c.cycles += 4;
                    c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) >> 20);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 20);
                    pc = 0x003d06ec;
                    continue;
                }
                0x003d06ec => {
                    c.cycles += 3;
                    c.g[V1][0] = (c.g[V1][0] < c.g[V0][0]) as u64;
                    let t = c.g[V1][0] == 0u64;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d06f8;
                    continue;
                }
                0x003d06f8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V1][0] = 0x4000000;
                    if t {
                        pc = 0x003d09f0;
                        continue;
                    }
                    pc = 0x003d0700;
                    continue;
                }
                0x003d0700 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = sx(((c.g[T0][0] as u32) as i32 >> 16) as u32);
                    if t {
                        pc = 0x003d09f8;
                        continue;
                    }
                    pc = 0x003d0708;
                    continue;
                }
                0x003d0708 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw(c.g[V0][0] as u32);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 21);
                    let t = true;
                    c.g[V0][0] = c.g[V0][0] & 0x3f;
                    if t {
                        if back_edge_unwinds(c, 0x003d06ec) {
                            return Ok(());
                        }
                        pc = 0x003d06ec;
                        continue;
                    }
                    pc = 0x003d0718;
                    continue;
                }
                0x003d0718 => {
                    c.cycles += 4;
                    c.g[V1][0] = sx(((c.g[S4][0] as u32) as i32 >> 16) as u32);
                    c.g[V0][0] = 0x1;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = ((c.g[V1][0] as i64) < 2i64) as u64;
                    if t {
                        pc = 0x003d0758;
                        continue;
                    }
                    pc = 0x003d0728;
                    continue;
                }
                0x003d0728 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x2;
                    if t {
                        pc = 0x003d0740;
                        continue;
                    }
                    pc = 0x003d0730;
                    continue;
                }
                0x003d0730 => {
                    c.cycles += 2;

                    if c.g[V1][0] == 0u64 {
                        c.g[V0][0] = c.lh((c.g[S2][0] as u32).wrapping_add(0x36));
                        pc = 0x003d0750;
                        continue;
                    }
                    pc = 0x003d0738;
                    continue;
                }
                0x003d0738 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0740;
                    continue;
                }
                0x003d0740 => {
                    c.cycles += 2;

                    if c.g[V1][0] == c.g[V0][0] {
                        c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x30));
                        pc = 0x003d079c;
                        continue;
                    }
                    pc = 0x003d0748;
                    continue;
                }
                0x003d0748 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0750;
                    continue;
                }
                0x003d0750 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V1][0] = sx(((c.g[T0][0] as u32) as i32 >> 16) as u32);
                    if t {
                        if back_edge_unwinds(c, 0x003d06a8) {
                            return Ok(());
                        }
                        pc = 0x003d06a8;
                        continue;
                    }
                    pc = 0x003d0758;
                    continue;
                }
                0x003d0758 => {
                    c.cycles += 3;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x30));

                    if c.g[A0][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0764;
                    continue;
                }
                0x003d0764 => {
                    c.cycles += 2;

                    if c.g[A1][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d076c;
                    continue;
                }
                0x003d076c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lh(c.g[A1][0] as u32);

                    if c.g[V0][0] != 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0778;
                    continue;
                }
                0x003d0778 => {
                    c.cycles += 4;
                    c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) >> 20);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 20);
                    pc = 0x003d0788;
                    continue;
                }
                0x003d0788 => {
                    c.cycles += 3;
                    c.g[V0][0] = (c.g[V0][0] < c.g[V1][0]) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0794;
                    continue;
                }
                0x003d0794 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V1][0] = 0x4000000;
                    if t {
                        pc = 0x003d09f0;
                        continue;
                    }
                    pc = 0x003d079c;
                    continue;
                }
                0x003d079c => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = sx(((c.g[T0][0] as u32) as i32 >> 16) as u32);
                    if t {
                        pc = 0x003d09f8;
                        continue;
                    }
                    pc = 0x003d07a4;
                    continue;
                }
                0x003d07a4 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw(c.g[V0][0] as u32);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 21);
                    let t = true;
                    c.g[V0][0] = c.g[V0][0] & 0x3f;
                    if t {
                        if back_edge_unwinds(c, 0x003d0788) {
                            return Ok(());
                        }
                        pc = 0x003d0788;
                        continue;
                    }
                    pc = 0x003d07b4;
                    continue;
                }
                0x003d07b4 => {
                    c.cycles += 4;
                    c.g[V1][0] = sx(((c.g[S4][0] as u32) as i32 >> 16) as u32);
                    c.g[V0][0] = 0x1;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = ((c.g[V1][0] as i64) < 2i64) as u64;
                    if t {
                        pc = 0x003d07f8;
                        continue;
                    }
                    pc = 0x003d07c4;
                    continue;
                }
                0x003d07c4 => {
                    c.cycles += 2;

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = 0x2;
                        pc = 0x003d07dc;
                        continue;
                    }
                    pc = 0x003d07cc;
                    continue;
                }
                0x003d07cc => {
                    c.cycles += 2;

                    if c.g[V1][0] == 0u64 {
                        c.g[V0][0] = c.lh((c.g[S2][0] as u32).wrapping_add(0x36));
                        pc = 0x003d07ec;
                        continue;
                    }
                    pc = 0x003d07d4;
                    continue;
                }
                0x003d07d4 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d07dc;
                    continue;
                }
                0x003d07dc => {
                    c.cycles += 2;

                    if c.g[V1][0] == c.g[V0][0] {
                        c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x30));
                        pc = 0x003d0830;
                        continue;
                    }
                    pc = 0x003d07e4;
                    continue;
                }
                0x003d07e4 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d07ec;
                    continue;
                }
                0x003d07ec => {
                    c.cycles += 1;
                    c.g[V1][0] = sx(((c.g[T0][0] as u32) as i32 >> 16) as u32);
                    pc = 0x003d07f0;
                    continue;
                }
                0x003d07f0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[V1][0] as i64)) as u64;
                    if t {
                        pc = 0x003d09e0;
                        continue;
                    }
                    pc = 0x003d07f8;
                    continue;
                }
                0x003d07f8 => {
                    c.cycles += 2;

                    if c.g[A1][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0800;
                    continue;
                }
                0x003d0800 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lh(c.g[A1][0] as u32);

                    if c.g[V0][0] != 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d080c;
                    continue;
                }
                0x003d080c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x30));

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0818;
                    continue;
                }
                0x003d0818 => {
                    c.cycles += 4;
                    c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) >> 20);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 20);
                    pc = 0x003d0828;
                    continue;
                }
                0x003d0828 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = (c.g[V0][0] < c.g[V1][0]) as u64;
                    if t {
                        pc = 0x003d09e0;
                        continue;
                    }
                    pc = 0x003d0830;
                    continue;
                }
                0x003d0830 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = sx(((c.g[T0][0] as u32) as i32 >> 16) as u32);
                    if t {
                        pc = 0x003d09f8;
                        continue;
                    }
                    pc = 0x003d0838;
                    continue;
                }
                0x003d0838 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw(c.g[V0][0] as u32);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 21);
                    let t = true;
                    c.g[V0][0] = c.g[V0][0] & 0x3f;
                    if t {
                        if back_edge_unwinds(c, 0x003d0828) {
                            return Ok(());
                        }
                        pc = 0x003d0828;
                        continue;
                    }
                    pc = 0x003d0848;
                    continue;
                }
                0x003d0848 => {
                    c.cycles += 4;
                    c.g[V1][0] = sx(((c.g[S4][0] as u32) as i32 >> 16) as u32);
                    c.g[V0][0] = 0x1;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = ((c.g[V1][0] as i64) < 2i64) as u64;
                    if t {
                        pc = 0x003d0888;
                        continue;
                    }
                    pc = 0x003d0858;
                    continue;
                }
                0x003d0858 => {
                    c.cycles += 2;

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = 0x2;
                        pc = 0x003d0870;
                        continue;
                    }
                    pc = 0x003d0860;
                    continue;
                }
                0x003d0860 => {
                    c.cycles += 2;

                    if c.g[V1][0] == 0u64 {
                        c.g[V1][0] = c.lh((c.g[S2][0] as u32).wrapping_add(0x36));
                        pc = 0x003d0880;
                        continue;
                    }
                    pc = 0x003d0868;
                    continue;
                }
                0x003d0868 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0870;
                    continue;
                }
                0x003d0870 => {
                    c.cycles += 2;

                    if c.g[V1][0] == c.g[V0][0] {
                        c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x30));
                        pc = 0x003d08cc;
                        continue;
                    }
                    pc = 0x003d0878;
                    continue;
                }
                0x003d0878 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0880;
                    continue;
                }
                0x003d0880 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = sx(((c.g[T0][0] as u32) as i32 >> 16) as u32);
                    if t {
                        if back_edge_unwinds(c, 0x003d07f0) {
                            return Ok(());
                        }
                        pc = 0x003d07f0;
                        continue;
                    }
                    pc = 0x003d0888;
                    continue;
                }
                0x003d0888 => {
                    c.cycles += 2;

                    if c.g[A1][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0890;
                    continue;
                }
                0x003d0890 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lh(c.g[A1][0] as u32);

                    if c.g[V0][0] != 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d089c;
                    continue;
                }
                0x003d089c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x30));

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d08a8;
                    continue;
                }
                0x003d08a8 => {
                    c.cycles += 4;
                    c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) >> 20);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 20);
                    pc = 0x003d08b8;
                    continue;
                }
                0x003d08b8 => {
                    c.cycles += 3;
                    c.g[V1][0] = (c.g[V1][0] < c.g[V0][0]) as u64;
                    let t = c.g[V1][0] != 0u64;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d08c4;
                    continue;
                }
                0x003d08c4 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V1][0] = 0x4000000;
                    if t {
                        pc = 0x003d09f0;
                        continue;
                    }
                    pc = 0x003d08cc;
                    continue;
                }
                0x003d08cc => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = sx(((c.g[T0][0] as u32) as i32 >> 16) as u32);
                    if t {
                        pc = 0x003d09f8;
                        continue;
                    }
                    pc = 0x003d08d4;
                    continue;
                }
                0x003d08d4 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw(c.g[V0][0] as u32);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 21);
                    let t = true;
                    c.g[V0][0] = c.g[V0][0] & 0x3f;
                    if t {
                        if back_edge_unwinds(c, 0x003d08b8) {
                            return Ok(());
                        }
                        pc = 0x003d08b8;
                        continue;
                    }
                    pc = 0x003d08e4;
                    continue;
                }
                0x003d08e4 => {
                    c.cycles += 5;
                    c.g[V1][0] = sx((c.g[A2][0] as u32) >> 23);
                    c.g[V1][0] = c.g[V1][0] & 0x7;
                    c.g[V0][0] = (c.g[V1][0] < 0x7u64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = c.lb((c.g[S2][0] as u32).wrapping_add(0x34));
                    if t {
                        pc = 0x003d09f8;
                        continue;
                    }
                    pc = 0x003d08f8;
                    continue;
                }
                0x003d08f8 => {
                    c.cycles += 7;
                    c.g[V0][0] = 0x490000;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x5ab0));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x003d0914 => {
                    c.cycles += 2;
                    let t = c.g[S4][0] != c.g[A1][0];
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d091c;
                    continue;
                }
                0x003d091c => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V1][0] = 0x4000000;
                    if t {
                        pc = 0x003d09f0;
                        continue;
                    }
                    pc = 0x003d0924;
                    continue;
                }
                0x003d0924 => {
                    c.cycles += 2;
                    let t = c.g[S4][0] == c.g[A1][0];
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d092c;
                    continue;
                }
                0x003d092c => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V1][0] = 0x4000000;
                    if t {
                        pc = 0x003d09f0;
                        continue;
                    }
                    pc = 0x003d0934;
                    continue;
                }
                0x003d0934 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[S4][0] as i64) < (c.g[A1][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0940;
                    continue;
                }
                0x003d0940 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V1][0] = 0x4000000;
                    if t {
                        pc = 0x003d09f0;
                        continue;
                    }
                    pc = 0x003d0948;
                    continue;
                }
                0x003d0948 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[A1][0] as i64) < (c.g[S4][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0954;
                    continue;
                }
                0x003d0954 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V1][0] = 0x4000000;
                    if t {
                        pc = 0x003d09f0;
                        continue;
                    }
                    pc = 0x003d095c;
                    continue;
                }
                0x003d095c => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = ((c.g[A1][0] as i64) < (c.g[S4][0] as i64)) as u64;
                    if t {
                        pc = 0x003d09e0;
                        continue;
                    }
                    pc = 0x003d0964;
                    continue;
                }
                0x003d0964 => {
                    c.cycles += 9;
                    c.g[RA][0] = sx(0x003d096c);
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x54));
                    call_ptr(c, 0x002af480, 0x003d096c)?;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[A1][0] = c.g[V0][0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32) >> 23);
                    c.g[V1][0] = c.g[V1][0] & 0x7;
                    c.g[V0][0] = (c.g[V1][0] < 0x7u64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x490000;
                    if t {
                        pc = 0x003d09f8;
                        continue;
                    }
                    pc = 0x003d0988;
                    continue;
                }
                0x003d0988 => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x5ad0));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x003d09a0 => {
                    c.cycles += 9;
                    c.g[RA][0] = sx(0x003d09a8);
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x54));
                    call_ptr(c, 0x002af4b0, 0x003d09a8)?;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[A1][0] = c.g[V0][0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32) >> 23);
                    c.g[V1][0] = c.g[V1][0] & 0x7;
                    c.g[V0][0] = (c.g[V1][0] < 0x7u64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x490000;
                    if t {
                        pc = 0x003d09f8;
                        continue;
                    }
                    pc = 0x003d09c4;
                    continue;
                }
                0x003d09c4 => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x5af0));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x003d09dc => {
                    c.cycles += 1;
                    c.g[V0][0] = ((c.g[S4][0] as i64) < (c.g[A1][0] as i64)) as u64;
                    pc = 0x003d09e0;
                    continue;
                }
                0x003d09e0 => {
                    c.cycles += 2;

                    if c.g[V0][0] != 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d09e8;
                    continue;
                }
                0x003d09e8 => {
                    c.cycles += 2;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = 0x4000000;
                    pc = 0x003d09f0;
                    continue;
                }
                0x003d09f0 => {
                    c.cycles += 2;
                    c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    pc = 0x003d09f8;
                    continue;
                }
                0x003d09f8 => {
                    c.cycles += 1;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    pc = 0x003d09fc;
                    continue;
                }
                0x003d09fc => {
                    c.cycles += 4;
                    c.g[S0][0] = 0x4000000;
                    c.g[V0][0] = c.g[V0][0] & c.g[S0][0];

                    if c.g[V0][0] != 0u64 {
                        c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d0a30;
                        continue;
                    }
                    pc = 0x003d0a0c;
                    continue;
                }
                0x003d0a0c => {
                    c.cycles += 9;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x130));
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x130));
                    c.g[A1][0] = c.lhu((c.g[A0][0] as u32).wrapping_add(0xe));
                    c.g[A0][0] = c.g[S1][0];
                    c.g[A1][0] = c.g[A1][0] & 0x3f;
                    c.g[A1][0] = sx((c.g[A1][0] as u32) << 4);
                    c.g[RA][0] = sx(0x003d0a2c);
                    c.g[A1][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A1][0] as u32));
                    Callee {
                        addr: 0x003d0c20,
                        f: ee::s14::PATH_SkipRemainingActions,
                    }
                    .call(c, 0x003d0a2c)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    pc = 0x003d0a30;
                    continue;
                }
                0x003d0a30 => {
                    c.cycles += 4;
                    c.g[V0][0] = 0x400000;
                    c.g[V0][0] = c.g[A0][0] & c.g[V0][0];
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = sx(((c.g[A0][0] as u32) as i32 >> 26) as u32);
                    if t {
                        pc = 0x003d0a60;
                        continue;
                    }
                    pc = 0x003d0a40;
                    continue;
                }
                0x003d0a40 => {
                    c.cycles += 8;
                    c.g[V1][0] = 0xfffffffffbff0000;
                    c.g[V0][0] = c.g[V0][0] ^ 0x1;
                    c.g[V1][0] = c.g[V1][0] | 0xffff;
                    c.g[V0][0] = c.g[V0][0] & 0x1;
                    c.g[V1][0] = c.g[A0][0] & c.g[V1][0];
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 26);
                    c.g[V1][0] = c.g[V1][0] | c.g[V0][0];
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V1][0]);
                    pc = 0x003d0a60;
                    continue;
                }
                0x003d0a60 => {
                    c.cycles += 6;
                    c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = 0x300000;
                    c.g[V1][0] = 0x100000;
                    c.g[A0][0] = c.g[A1][0] & c.g[V0][0];
                    let t = c.g[A0][0] == c.g[V1][0];
                    c.g[V0][0] = 0x200000;
                    if t {
                        pc = 0x003d0a80;
                        continue;
                    }
                    pc = 0x003d0a78;
                    continue;
                }
                0x003d0a78 => {
                    c.cycles += 2;
                    let t = c.g[A0][0] != c.g[V0][0];
                    c.g[S5][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x003d0acc;
                        continue;
                    }
                    pc = 0x003d0a80;
                    continue;
                }
                0x003d0a80 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[A1][0] & c.g[S0][0];
                    let t = c.g[V0][0] == 0u64;
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x130));
                    if t {
                        pc = 0x003d0aac;
                        continue;
                    }
                    pc = 0x003d0a8c;
                    continue;
                }
                0x003d0a8c => {
                    c.cycles += 8;
                    c.g[A1][0] = sx((c.g[A1][0] as u32) >> 26);
                    c.g[A1][0] = c.g[A1][0] & 0x1;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[A2][0] = c.lhu((c.g[A3][0] as u32).wrapping_add(0xe));
                    c.g[A2][0] = c.g[A2][0] & 0x3f;
                    c.g[A2][0] = sx((c.g[A2][0] as u32) << 4);
                    c.g[RA][0] = sx(0x003d0aac);
                    c.g[A2][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[A2][0] as u32));
                    Callee {
                        addr: 0x003d0b78,
                        f: ee::s14::PATH_SkipCondBlock,
                    }
                    .call(c, 0x003d0aac)?;
                    pc = 0x003d0aac;
                    continue;
                }
                0x003d0aac => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[S5][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    let t = true;
                    c.g[V0][0] = c.g[V0][0] | c.g[S0][0];
                    if t {
                        pc = 0x003d0ac8;
                        continue;
                    }
                    pc = 0x003d0abc;
                    continue;
                }
                0x003d0abc => {
                    c.cycles += 1;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    pc = 0x003d0ac0;
                    continue;
                }
                0x003d0ac0 => {
                    c.cycles += 1;
                    c.g[V1][0] = 0x4000000;
                    pc = 0x003d0ac4;
                    continue;
                }
                0x003d0ac4 => {
                    c.cycles += 1;
                    c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                    pc = 0x003d0ac8;
                    continue;
                }
                0x003d0ac8 => {
                    c.cycles += 1;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    pc = 0x003d0acc;
                    continue;
                }
                0x003d0acc => {
                    c.cycles += 1;
                    c.g[S3][0] = c.g[S5][0];
                    pc = 0x003d0ad0;
                    continue;
                }
                0x003d0ad0 => {
                    c.cycles += 1;
                    c.g[V0][0] = ((c.g[S3][0] as i64) < 24i64) as u64;
                    pc = 0x003d0ad4;
                    continue;
                }
                0x003d0ad4 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A1][0] = 0x1;
                    if t {
                        if back_edge_unwinds(c, 0x003cfc88) {
                            return Ok(());
                        }
                        pc = 0x003cfc88;
                        continue;
                    }
                    pc = 0x003d0adc;
                    continue;
                }
                0x003d0adc => {
                    c.cycles += 15;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x1d0));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 26);
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x1c0));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x1b0));
                    c.g[V0][0] = c.g[V0][0] & 0x1;
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x1a0));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x190));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x180));
                    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x170));
                    c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x160));
                    c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x150));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x140));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x1e0));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x003cfc30, 0x003d0b18);
                    return Ok(());
                }
            }
        }
    });
}

/// Native resume of `path_execute_action` (converted from the `generated` body): any entry
/// other than 0x003cfc30, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn path_execute_action_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x003cfc30 => {
                    c.cycles += 22;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x1e0));
                    c.g[V0][0] = 0x450000;
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x1c0));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x1a0));
                    c.g[S1][0] = c.g[A1][0];
                    c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x160));
                    c.g[S3][0] = 0u64;
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x1d0));
                    c.g[S7][0] = c.g[V0][0];
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x1b0));
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x180));
                    c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x170));
                    c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x150));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x140), c.g[RA][0]);
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x190));
                    c.g[S4][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_sub(0xbe0));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x130), c.g[A0][0]);
                    c.g[V1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x91c));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x138), 0u64);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x134), c.g[V1][0]);
                    c.g[A1][0] = 0x1;
                    pc = 0x003cfc88;
                    continue;
                }
                0x003cfc88 => {
                    c.cycles += 5;
                    c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[A1][0] = sx((c.g[A1][0] as u32) << ((c.g[S3][0] as u32) & 31));
                    c.g[V0][0] = c.g[V1][0] & c.g[A1][0];
                    let t = c.g[V0][0] == 0u64;
                    c.g[S5][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x003d0acc;
                        continue;
                    }
                    pc = 0x003cfc9c;
                    continue;
                }
                0x003cfc9c => {
                    c.cycles += 10;
                    c.g[V0][0] = c.lw((c.g[S7][0] as u32).wrapping_sub(0xbe0));
                    c.g[A0][0] = 0xffffffffff000000;
                    c.g[A0][0] = c.g[A0][0] & c.g[V1][0];
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x30));
                    c.g[A0][0] = c.g[A0][0] & c.g[V1][0];
                    c.g[RA][0] = sx(0x003cfcb8);
                    c.g[A0][0] = c.g[A0][0] | c.g[A1][0];
                    Callee {
                        addr: 0x003d5290,
                        f: ee::s14::PATH_FindTrack,
                    }
                    .call(c, 0x003cfcb8)?;
                    c.g[S2][0] = c.g[V0][0];

                    if c.g[S2][0] == 0u64 {
                        c.g[S3][0] = c.g[S5][0];
                        pc = 0x003d0ad0;
                        continue;
                    }
                    pc = 0x003cfcc4;
                    continue;
                }
                0x003cfcc4 => {
                    c.cycles += 6;
                    c.g[V0][0] = c.lbu((c.g[S1][0] as u32).wrapping_add(0x9));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                    c.g[A0][0] = c.g[V0][0] & 0xff;
                    c.g[V1][0] = (c.g[A0][0] < 0x10u64) as u64;
                    let t = c.g[V1][0] == 0u64;
                    c.g[V0][0] = 0x490000;
                    if t {
                        pc = 0x003d0abc;
                        continue;
                    }
                    pc = 0x003cfcdc;
                    continue;
                }
                0x003cfcdc => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[A0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x5a30));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x003cfcf4 => {
                    c.cycles += 8;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x130));
                    c.g[V0][0] = 0x450000;
                    c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_sub(0xbc8));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(c.g[A0][0] as u32));
                    c.g[V1][0] = (c.g[V1][0] < c.g[S4][0]) as u64;
                    let t = c.g[V1][0] != 0u64;
                    c.g[S5][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x003d0acc;
                        continue;
                    }
                    pc = 0x003cfd14;
                    continue;
                }
                0x003cfd14 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d0ac0;
                        continue;
                    }
                    pc = 0x003cfd1c;
                    continue;
                }
                0x003cfd1c => {
                    c.cycles += 8;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x54));
                    c.g[RA][0] = sx(0x003cfd28);
                    c.g[S5][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    call_ptr(c, 0x002aec28, 0x003cfd28)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x003cfd34);
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x110));
                    Callee {
                        addr: 0x003d32b8,
                        f: ee::s14::PATH_TrackGetBeatPos,
                    }
                    .call(c, 0x003cfd34)?;
                    let t = (c.g[V0][0] as i64) < 0;
                    c.g[V0][0] = 0x2;
                    if t {
                        pc = 0x003d0acc;
                        continue;
                    }
                    pc = 0x003cfd3c;
                    continue;
                }
                0x003cfd3c => {
                    c.cycles += 7;
                    c.g[T0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                    c.sb((c.g[S1][0] as u32).wrapping_add(0x9), c.g[V0][0]);
                    c.g[V1][0] = 0x1;
                    c.g[V0][0] = sx((c.g[T0][0] as u32) >> 4);
                    c.g[A3][0] = c.g[V0][0] & 0xf;

                    if c.g[A3][0] == c.g[V1][0] {
                        c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x124));
                        pc = 0x003cfd84;
                        continue;
                    }
                    pc = 0x003cfd58;
                    continue;
                }
                0x003cfd58 => {
                    c.cycles += 2;
                    let t = c.g[A3][0] == 0u64;
                    c.g[T1][0] = 0x2;
                    if t {
                        pc = 0x003cfd78;
                        continue;
                    }
                    pc = 0x003cfd60;
                    continue;
                }
                0x003cfd60 => {
                    c.cycles += 2;
                    let t = c.g[A3][0] == c.g[T1][0];
                    c.g[V0][0] = 0x3;
                    if t {
                        pc = 0x003cfd8c;
                        continue;
                    }
                    pc = 0x003cfd68;
                    continue;
                }
                0x003cfd68 => {
                    c.cycles += 2;
                    let t = c.g[A3][0] == c.g[V0][0];
                    c.g[S3][0] = c.g[S5][0];
                    if t {
                        pc = 0x003cfd98;
                        continue;
                    }
                    pc = 0x003cfd70;
                    continue;
                }
                0x003cfd70 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = ((c.g[S3][0] as i64) < 24i64) as u64;
                    if t {
                        pc = 0x003d0ad4;
                        continue;
                    }
                    pc = 0x003cfd78;
                    continue;
                }
                0x003cfd78 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x120));
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                    if t {
                        pc = 0x003d0acc;
                        continue;
                    }
                    pc = 0x003cfd84;
                    continue;
                }
                0x003cfd84 => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                    if t {
                        pc = 0x003d0acc;
                        continue;
                    }
                    pc = 0x003cfd8c;
                    continue;
                }
                0x003cfd8c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x128));
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                    if t {
                        pc = 0x003d0acc;
                        continue;
                    }
                    pc = 0x003cfd98;
                    continue;
                }
                0x003cfd98 => {
                    c.cycles += 11;
                    c.g[V0][0] = c.lw((c.g[S7][0] as u32).wrapping_sub(0xbe0));
                    c.g[A2][0] = c.g[T0][0] & 0xf;
                    c.g[V1][0] = c.lh((c.g[S2][0] as u32).wrapping_add(0x36));
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x38));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 1);
                    c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x34));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[V0][0] = c.lh(c.g[V1][0] as u32);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    let t = c.g[A2][0] != 0u64;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    if t {
                        pc = 0x003cfdf0;
                        continue;
                    }
                    pc = 0x003cfdc4;
                    continue;
                }
                0x003cfdc4 => {
                    c.cycles += 11;
                    c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = 0xffffffffff000000;
                    c.g[V1][0] = c.g[V1][0] | 0xfff;
                    c.g[A0][0] = 0xfffffffffffffff0;
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 20);
                    c.g[V1][0] = c.g[T0][0] & c.g[V1][0];
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 12);
                    c.g[V1][0] = c.g[V1][0] | c.g[V0][0];
                    c.g[V1][0] = c.g[V1][0] & c.g[A0][0];
                    c.g[V1][0] = c.g[V1][0] | 0x1;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0xc), c.g[V1][0]);
                    pc = 0x003cfdf0;
                    continue;
                }
                0x003cfdf0 => {
                    c.cycles += 7;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                    c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 12);
                    c.g[V0][0] = c.g[V0][0] & 0xfff;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) >> 20);
                    let t = c.g[V0][0] == c.g[V1][0];
                    c.g[V0][0] = 0x450000;
                    if t {
                        pc = 0x003cfe28;
                        continue;
                    }
                    pc = 0x003cfe0c;
                    continue;
                }
                0x003cfe0c => {
                    c.cycles += 7;
                    c.sb((c.g[S1][0] as u32).wrapping_add(0x9), c.g[T1][0]);
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x128));
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_sub(0xbc8));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0xc), c.g[V1][0]);
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x130));
                    let t = true;
                    c.sw((c.g[A1][0] as u32).wrapping_add(0x8), c.g[A0][0]);
                    if t {
                        pc = 0x003d0acc;
                        continue;
                    }
                    pc = 0x003cfe28;
                    continue;
                }
                0x003cfe28 => {
                    c.cycles += 2;
                    let t = true;
                    c.sb((c.g[S1][0] as u32).wrapping_add(0x9), c.g[A3][0]);
                    if t {
                        pc = 0x003d0acc;
                        continue;
                    }
                    pc = 0x003cfe30;
                    continue;
                }
                0x003cfe30 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[V1][0] = c.g[S2][0];
                    c.g[V0][0] = c.g[S2][0] & 0x7;
                    let t = c.g[V0][0] == 0u64;
                    c.g[FP][0] = c.g[S2][0] | c.g[SP][0];
                    if t {
                        pc = 0x003cfea8;
                        continue;
                    }
                    pc = 0x003cfe44;
                    continue;
                }
                0x003cfe44 => {
                    c.cycles += 4;
                    c.g[S5][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x100));
                    c.g[T0][0] = sx((c.g[S4][0] as u32) << 16);
                    c.g[V0][0] = sx((c.g[S4][0] as u32) << 8);
                    pc = 0x003cfe54;
                    continue;
                }
                0x003cfe54 => {
                    c.cycles += 19;
                    c.ldl(6, (c.g[V1][0] as u32).wrapping_add(0x7));
                    c.ldr(6, c.g[V1][0] as u32);
                    c.ldl(7, (c.g[V1][0] as u32).wrapping_add(0xf));
                    c.ldr(7, (c.g[V1][0] as u32).wrapping_add(0x8));
                    c.ldl(9, (c.g[V1][0] as u32).wrapping_add(0x17));
                    c.ldr(9, (c.g[V1][0] as u32).wrapping_add(0x10));
                    c.ldl(10, (c.g[V1][0] as u32).wrapping_add(0x1f));
                    c.ldr(10, (c.g[V1][0] as u32).wrapping_add(0x18));
                    c.sdl(6, (c.g[A0][0] as u32).wrapping_add(0x7));
                    c.sdr(6, c.g[A0][0] as u32);
                    c.sdl(7, (c.g[A0][0] as u32).wrapping_add(0xf));
                    c.sdr(7, (c.g[A0][0] as u32).wrapping_add(0x8));
                    c.sdl(9, (c.g[A0][0] as u32).wrapping_add(0x17));
                    c.sdr(9, (c.g[A0][0] as u32).wrapping_add(0x10));
                    c.sdl(10, (c.g[A0][0] as u32).wrapping_add(0x1f));
                    c.sdr(10, (c.g[A0][0] as u32).wrapping_add(0x18));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                    let t = c.g[V1][0] != c.g[A1][0];
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x20));
                    if t {
                        if back_edge_unwinds(c, 0x003cfe54) {
                            return Ok(());
                        }
                        pc = 0x003cfe54;
                        continue;
                    }
                    pc = 0x003cfea0;
                    continue;
                }
                0x003cfea0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S0][0] = sx(((c.g[T0][0] as u32) as i32 >> 16) as u32);
                    if t {
                        pc = 0x003cfee8;
                        continue;
                    }
                    pc = 0x003cfea8;
                    continue;
                }
                0x003cfea8 => {
                    c.cycles += 4;
                    c.g[S5][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x100));
                    c.g[T0][0] = sx((c.g[S4][0] as u32) << 16);
                    c.g[V0][0] = sx((c.g[S4][0] as u32) << 8);
                    pc = 0x003cfeb8;
                    continue;
                }
                0x003cfeb8 => {
                    c.cycles += 11;
                    c.g[A2][0] = c.ld(c.g[V1][0] as u32);
                    c.g[A3][0] = c.ld((c.g[V1][0] as u32).wrapping_add(0x8));
                    c.g[T1][0] = c.ld((c.g[V1][0] as u32).wrapping_add(0x10));
                    c.g[T2][0] = c.ld((c.g[V1][0] as u32).wrapping_add(0x18));
                    c.sd(c.g[A0][0] as u32, c.g[A2][0]);
                    c.sd((c.g[A0][0] as u32).wrapping_add(0x8), c.g[A3][0]);
                    c.sd((c.g[A0][0] as u32).wrapping_add(0x10), c.g[T1][0]);
                    c.sd((c.g[A0][0] as u32).wrapping_add(0x18), c.g[T2][0]);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                    let t = c.g[V1][0] != c.g[A1][0];
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x20));
                    if t {
                        if back_edge_unwinds(c, 0x003cfeb8) {
                            return Ok(());
                        }
                        pc = 0x003cfeb8;
                        continue;
                    }
                    pc = 0x003cfee4;
                    continue;
                }
                0x003cfee4 => {
                    c.cycles += 1;
                    c.g[S0][0] = sx(((c.g[T0][0] as u32) as i32 >> 16) as u32);
                    pc = 0x003cfee8;
                    continue;
                }
                0x003cfee8 => {
                    c.cycles += 12;
                    c.g[S3][0] = sx(((c.g[V0][0] as u32) as i32 >> 24) as u32);
                    c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1f));
                    c.ldl(5, (c.g[V1][0] as u32).wrapping_add(0x7));
                    c.ldr(5, c.g[V1][0] as u32);
                    c.ldl(6, (c.g[V1][0] as u32).wrapping_add(0xf));
                    c.ldr(6, (c.g[V1][0] as u32).wrapping_add(0x8));
                    c.sdl(5, (c.g[A0][0] as u32).wrapping_add(0x7));
                    c.sdr(5, c.g[A0][0] as u32);
                    c.sdl(6, (c.g[A0][0] as u32).wrapping_add(0xf));
                    c.g[V0][0] = (c.g[V0][0] < 0x10u64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.sdr(6, (c.g[A0][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003cff30;
                        continue;
                    }
                    pc = 0x003cff18;
                    continue;
                }
                0x003cff18 => {
                    c.cycles += 6;
                    c.g[V0][0] = sx(0u32.wrapping_sub(c.g[S0][0] as u32));
                    c.g[V1][0] = c.lw((c.g[S7][0] as u32).wrapping_sub(0xbe0));
                    c.g[V0][0] = c.g[V0][0] & 0xf;
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 1);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[S0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0xbc));
                    pc = 0x003cff30;
                    continue;
                }
                0x003cff30 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[S3][0] as i64) < -15i64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = ((c.g[S0][0] as i64) < -31i64) as u64;
                    if t {
                        pc = 0x003cff58;
                        continue;
                    }
                    pc = 0x003cff3c;
                    continue;
                }
                0x003cff3c => {
                    c.cycles += 2;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = sx(0u32.wrapping_sub(c.g[S3][0] as u32));
                    if t {
                        pc = 0x003cff58;
                        continue;
                    }
                    pc = 0x003cff44;
                    continue;
                }
                0x003cff44 => {
                    c.cycles += 5;
                    c.g[V1][0] = c.lw((c.g[S7][0] as u32).wrapping_sub(0xbe0));
                    c.g[V0][0] = c.g[V0][0] & 0xf;
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 1);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[S3][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0xbc));
                    pc = 0x003cff58;
                    continue;
                }
                0x003cff58 => {
                    c.cycles += 2;
                    let t = (c.g[S0][0] as i64) < 0;
                    c.g[V1][0] = 0x450000;
                    if t {
                        pc = 0x003cff78;
                        continue;
                    }
                    pc = 0x003cff60;
                    continue;
                }
                0x003cff60 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.lw((c.g[S7][0] as u32).wrapping_sub(0xbe0));
                    c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x34));
                    c.g[V0][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x12));
                    c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[S0][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = 0x450000;
                    if t {
                        pc = 0x003cffa0;
                        continue;
                    }
                    pc = 0x003cff78;
                    continue;
                }
                0x003cff78 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_sub(0xbc4));
                    c.g[V0][0] = c.g[V0][0] & 0x20;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = 0x490000;
                    if t {
                        pc = 0x003cff94;
                        continue;
                    }
                    pc = 0x003cff88;
                    continue;
                }
                0x003cff88 => {
                    c.cycles += 3;
                    c.g[A1][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x003cff94);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x59d0));
                    Callee {
                        addr: 0x003d1658,
                        f: ee::s14::PATH_DebugPrintf,
                    }
                    .call(c, 0x003cff94)?;
                    pc = 0x003cff94;
                    continue;
                }
                0x003cff94 => {
                    c.cycles += 3;
                    c.g[S0][0] = 0xffffffffffffffff;
                    let t = true;
                    c.g[T0][0] = c.lhu((c.g[S2][0] as u32).wrapping_add(0x36));
                    if t {
                        pc = 0x003cffc4;
                        continue;
                    }
                    pc = 0x003cffa0;
                    continue;
                }
                0x003cffa0 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0xffffffffffffffdf;
                    let t = c.g[S0][0] != c.g[V0][0];
                    c.g[V0][0] = 0xffffffffffffffe0;
                    if t {
                        pc = 0x003cffb8;
                        continue;
                    }
                    pc = 0x003cffac;
                    continue;
                }
                0x003cffac => {
                    c.cycles += 3;
                    c.g[S0][0] = c.lh((c.g[S2][0] as u32).wrapping_add(0x36));
                    let t = true;
                    c.g[T0][0] = c.lhu((c.g[S2][0] as u32).wrapping_add(0x36));
                    if t {
                        pc = 0x003cffc4;
                        continue;
                    }
                    pc = 0x003cffb8;
                    continue;
                }
                0x003cffb8 => {
                    c.cycles += 2;
                    let t = c.g[S3][0] != c.g[V0][0];
                    c.g[T0][0] = c.lhu((c.g[S2][0] as u32).wrapping_add(0x36));
                    if t {
                        pc = 0x003cffc4;
                        continue;
                    }
                    pc = 0x003cffc0;
                    continue;
                }
                0x003cffc0 => {
                    c.cycles += 1;
                    c.g[S3][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
                    pc = 0x003cffc4;
                    continue;
                }
                0x003cffc4 => {
                    c.cycles += 2;
                    let t = (c.g[S3][0] as i64) < 0;
                    c.g[A0][0] = c.lw((c.g[S7][0] as u32).wrapping_sub(0xbe0));
                    if t {
                        pc = 0x003d0048;
                        continue;
                    }
                    pc = 0x003cffcc;
                    continue;
                }
                0x003cffcc => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x34));
                    c.g[V1][0] = c.lhu((c.g[V0][0] as u32).wrapping_add(0x12));
                    let t = c.g[V1][0] == 0u64;
                    c.g[A2][0] = 0u64;
                    if t {
                        pc = 0x003d0034;
                        continue;
                    }
                    pc = 0x003cffdc;
                    continue;
                }
                0x003cffdc => {
                    c.cycles += 3;
                    c.g[A0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x38));
                    c.g[T1][0] = c.g[V0][0];
                    c.g[A3][0] = c.g[V1][0];
                    pc = 0x003cffe8;
                    continue;
                }
                0x003cffe8 => {
                    c.cycles += 8;
                    c.g[V1][0] = c.lh(c.g[A0][0] as u32);
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[A1][0] = sx((c.g[T1][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[A1][0] as u32);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 21);
                    c.g[V0][0] = c.g[V0][0] & 0x3f;

                    if c.g[V0][0] != c.g[S3][0] {
                        c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1));
                        pc = 0x003d0024;
                        continue;
                    }
                    pc = 0x003d0008;
                    continue;
                }
                0x003d0008 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lh(c.g[A1][0] as u32);

                    if c.g[V0][0] != 0u64 {
                        c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1));
                        pc = 0x003d0024;
                        continue;
                    }
                    pc = 0x003d0014;
                    continue;
                }
                0x003d0014 => {
                    c.cycles += 3;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x1));

                    if c.g[S0][0] == 0u64 {
                        c.g[S0][0] = c.g[A2][0];
                        pc = 0x003d0030;
                        continue;
                    }
                    pc = 0x003d0020;
                    continue;
                }
                0x003d0020 => {
                    c.cycles += 1;
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1));
                    pc = 0x003d0024;
                    continue;
                }
                0x003d0024 => {
                    c.cycles += 3;
                    c.g[V0][0] = (c.g[A2][0] < c.g[A3][0]) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x2));
                    if t {
                        if back_edge_unwinds(c, 0x003cffe8) {
                            return Ok(());
                        }
                        pc = 0x003cffe8;
                        continue;
                    }
                    pc = 0x003d0030;
                    continue;
                }
                0x003d0030 => {
                    c.cycles += 1;
                    c.g[A0][0] = c.lw((c.g[S7][0] as u32).wrapping_sub(0xbe0));
                    pc = 0x003d0034;
                    continue;
                }
                0x003d0034 => {
                    c.cycles += 5;
                    c.g[A1][0] = 0xffffffffffffffff;
                    c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x34));
                    c.g[V0][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x12));
                    c.g[V0][0] = (c.g[A2][0] < c.g[V0][0]) as u64;
                    if c.g[V0][0] == 0 {
                        c.g[S0][0] = c.g[A1][0];
                    }
                    pc = 0x003d0048;
                    continue;
                }
                0x003d0048 => {
                    c.cycles += 5;
                    c.g[V1][0] = sx((c.g[T0][0] as u32) << 16);
                    c.g[V0][0] = 0x1000000;
                    c.g[V0][0] = c.g[S4][0] & c.g[V0][0];
                    let t = c.g[V0][0] == 0u64;
                    c.g[S6][0] = sx(((c.g[V1][0] as u32) as i32 >> 16) as u32);
                    if t {
                        pc = 0x003d006c;
                        continue;
                    }
                    pc = 0x003d005c;
                    continue;
                }
                0x003d005c => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x003d0064);
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x54));
                    call_ptr(c, 0x002af838, 0x003d0064)?;
                    let t = true;
                    c.g[T2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x138));
                    if t {
                        pc = 0x003d00b0;
                        continue;
                    }
                    pc = 0x003d006c;
                    continue;
                }
                0x003d006c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V0][0] == 0u64;
                    c.g[T2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x138));
                    if t {
                        pc = 0x003d00b0;
                        continue;
                    }
                    pc = 0x003d0078;
                    continue;
                }
                0x003d0078 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lbu((c.g[S2][0] as u32).wrapping_add(0x2f));
                    let t = c.g[V0][0] != 0u64;
                    c.g[S3][0] = 0xffffffffffffd8f1;
                    if t {
                        pc = 0x003d00b4;
                        continue;
                    }
                    pc = 0x003d0084;
                    continue;
                }
                0x003d0084 => {
                    c.cycles += 6;
                    c.g[RA][0] = sx(0x003d008c);
                    c.g[A0][0] = c.g[S2][0];
                    Callee {
                        addr: 0x003d0cc8,
                        f: ee::s14::PATH_TrackGetStatus,
                    }
                    .call(c, 0x003d008c)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x100));
                    c.g[V0][0] = 0x2;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x138));
                    if t {
                        pc = 0x003d00ac;
                        continue;
                    }
                    pc = 0x003d009c;
                    continue;
                }
                0x003d009c => {
                    c.cycles += 4;
                    c.g[V1][0] = c.g[V1][0] ^ 0x5;
                    c.g[V0][0] = 0xffffffffffffd8f1;
                    if c.g[V1][0] != 0 {
                        c.g[T1][0] = c.g[V0][0];
                    }
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x138), c.g[T1][0]);
                    pc = 0x003d00ac;
                    continue;
                }
                0x003d00ac => {
                    c.cycles += 1;
                    c.g[T2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x138));
                    pc = 0x003d00b0;
                    continue;
                }
                0x003d00b0 => {
                    c.cycles += 1;
                    c.g[S3][0] = 0xffffffffffffd8f1;
                    pc = 0x003d00b4;
                    continue;
                }
                0x003d00b4 => {
                    c.cycles += 2;
                    let t = c.g[T2][0] == c.g[S3][0];
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x138));
                    if t {
                        pc = 0x003d00e0;
                        continue;
                    }
                    pc = 0x003d00bc;
                    continue;
                }
                0x003d00bc => {
                    c.cycles += 9;
                    c.g[A2][0] = c.lbu((c.g[S2][0] as u32).wrapping_add(0x1));
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x003d00cc);
                    c.g[A1][0] = c.g[S0][0];
                    Callee {
                        addr: 0x003d3900,
                        f: ee::s14::PATH_TrackQueueNode,
                    }
                    .call(c, 0x003d00cc)?;
                    c.sh((c.g[S2][0] as u32).wrapping_add(0x36), c.g[V0][0]);
                    c.g[RA][0] = sx(0x003d00d8);
                    c.g[A0][0] = c.g[S2][0];
                    Callee {
                        addr: 0x003d41a8,
                        f: ee::s14::PATH_TrackSubmitQueue,
                    }
                    .call(c, 0x003d00d8)?;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x138), c.g[V0][0]);
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x138));
                    pc = 0x003d00e0;
                    continue;
                }
                0x003d00e0 => {
                    c.cycles += 2;

                    if (c.g[V0][0] as i64) >= 0 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d0ac0;
                        continue;
                    }
                    pc = 0x003d00e8;
                    continue;
                }
                0x003d00e8 => {
                    c.cycles += 3;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x138));
                    let t = c.g[V1][0] == c.g[S3][0];
                    c.g[V1][0] = c.lw((c.g[S7][0] as u32).wrapping_sub(0xbe0));
                    if t {
                        pc = 0x003d0acc;
                        continue;
                    }
                    pc = 0x003d00f4;
                    continue;
                }
                0x003d00f4 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x134));
                    c.g[V0][0] = c.g[FP][0] & 0x7;
                    c.g[A1][0] = c.g[SP][0];
                    let t = c.g[V0][0] == 0u64;
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x91c), c.g[A2][0]);
                    if t {
                        pc = 0x003d0164;
                        continue;
                    }
                    pc = 0x003d010c;
                    continue;
                }
                0x003d010c => {
                    c.cycles += 1;
                    c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x100));
                    pc = 0x003d0110;
                    continue;
                }
                0x003d0110 => {
                    c.cycles += 19;
                    c.ldl(7, (c.g[A1][0] as u32).wrapping_add(0x7));
                    c.ldr(7, c.g[A1][0] as u32);
                    c.ldl(8, (c.g[A1][0] as u32).wrapping_add(0xf));
                    c.ldr(8, (c.g[A1][0] as u32).wrapping_add(0x8));
                    c.ldl(9, (c.g[A1][0] as u32).wrapping_add(0x17));
                    c.ldr(9, (c.g[A1][0] as u32).wrapping_add(0x10));
                    c.ldl(10, (c.g[A1][0] as u32).wrapping_add(0x1f));
                    c.ldr(10, (c.g[A1][0] as u32).wrapping_add(0x18));
                    c.sdl(7, (c.g[A0][0] as u32).wrapping_add(0x7));
                    c.sdr(7, c.g[A0][0] as u32);
                    c.sdl(8, (c.g[A0][0] as u32).wrapping_add(0xf));
                    c.sdr(8, (c.g[A0][0] as u32).wrapping_add(0x8));
                    c.sdl(9, (c.g[A0][0] as u32).wrapping_add(0x17));
                    c.sdr(9, (c.g[A0][0] as u32).wrapping_add(0x10));
                    c.sdl(10, (c.g[A0][0] as u32).wrapping_add(0x1f));
                    c.sdr(10, (c.g[A0][0] as u32).wrapping_add(0x18));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x20));
                    let t = c.g[A1][0] != c.g[V0][0];
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x20));
                    if t {
                        if back_edge_unwinds(c, 0x003d0110) {
                            return Ok(());
                        }
                        pc = 0x003d0110;
                        continue;
                    }
                    pc = 0x003d015c;
                    continue;
                }
                0x003d015c => {
                    c.cycles += 2;
                    let t = true;

                    if t {
                        pc = 0x003d0194;
                        continue;
                    }
                    pc = 0x003d0164;
                    continue;
                }
                0x003d0164 => {
                    c.cycles += 1;
                    c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x100));
                    pc = 0x003d0168;
                    continue;
                }
                0x003d0168 => {
                    c.cycles += 11;
                    c.g[V1][0] = c.ld(c.g[A1][0] as u32);
                    c.g[A2][0] = c.ld((c.g[A1][0] as u32).wrapping_add(0x8));
                    c.g[A3][0] = c.ld((c.g[A1][0] as u32).wrapping_add(0x10));
                    c.g[T0][0] = c.ld((c.g[A1][0] as u32).wrapping_add(0x18));
                    c.sd(c.g[A0][0] as u32, c.g[V1][0]);
                    c.sd((c.g[A0][0] as u32).wrapping_add(0x8), c.g[A2][0]);
                    c.sd((c.g[A0][0] as u32).wrapping_add(0x10), c.g[A3][0]);
                    c.sd((c.g[A0][0] as u32).wrapping_add(0x18), c.g[T0][0]);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x20));
                    let t = c.g[A1][0] != c.g[V0][0];
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x20));
                    if t {
                        if back_edge_unwinds(c, 0x003d0168) {
                            return Ok(());
                        }
                        pc = 0x003d0168;
                        continue;
                    }
                    pc = 0x003d0194;
                    continue;
                }
                0x003d0194 => {
                    c.cycles += 9;
                    c.ldl(9, (c.g[A1][0] as u32).wrapping_add(0x7));
                    c.ldr(9, c.g[A1][0] as u32);
                    c.ldl(10, (c.g[A1][0] as u32).wrapping_add(0xf));
                    c.ldr(10, (c.g[A1][0] as u32).wrapping_add(0x8));
                    c.sdl(9, (c.g[A0][0] as u32).wrapping_add(0x7));
                    c.sdr(9, c.g[A0][0] as u32);
                    c.sdl(10, (c.g[A0][0] as u32).wrapping_add(0xf));
                    let t = true;
                    c.sdr(10, (c.g[A0][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d0acc;
                        continue;
                    }
                    pc = 0x003d01b8;
                    continue;
                }
                0x003d01b8 => {
                    c.cycles += 9;
                    c.g[S0][0] = c.g[S4][0] & 0x1;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x54));
                    c.g[A1][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x003d01cc);
                    c.g[S5][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    call_ptr(c, 0x002af7a0, 0x003d01cc)?;
                    c.sb((c.g[S2][0] as u32).wrapping_add(0x3), c.g[S0][0]);
                    c.g[V1][0] = 0x4000000;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d0ac4;
                        continue;
                    }
                    pc = 0x003d01dc;
                    continue;
                }
                0x003d01dc => {
                    c.cycles += 13;
                    c.g[A3][0] = c.lw((c.g[S7][0] as u32).wrapping_sub(0xbe0));
                    c.g[V1][0] = sx((c.g[S4][0] as u32) << 17);
                    c.g[V1][0] = sx(((c.g[V1][0] as u32) as i32 >> 25) as u32);
                    c.g[V0][0] = sx((c.g[S4][0] as u32) >> 16);
                    c.g[A1][0] = sx((c.g[S4][0] as u32) << 24);
                    c.sw((c.g[A3][0] as u32).wrapping_add(0x14), c.g[V0][0]);
                    c.g[A2][0] = c.g[V1][0];
                    c.sw((c.g[A3][0] as u32).wrapping_add(0x18), c.g[V1][0]);
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x003d0208);
                    c.g[A1][0] = sx(((c.g[A1][0] as u32) as i32 >> 24) as u32);
                    Callee {
                        addr: 0x003d6378,
                        f: ee::s14::PATH_TrackStartVolumeFade,
                    }
                    .call(c, 0x003d0208)?;
                    let t = true;
                    c.g[S5][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x003d0abc;
                        continue;
                    }
                    pc = 0x003d0210;
                    continue;
                }
                0x003d0210 => {
                    c.cycles += 13;
                    c.g[A3][0] = c.lw((c.g[S7][0] as u32).wrapping_sub(0xbe0));
                    c.g[V1][0] = sx((c.g[S4][0] as u32) << 17);
                    c.g[V1][0] = sx(((c.g[V1][0] as u32) as i32 >> 25) as u32);
                    c.g[V0][0] = sx((c.g[S4][0] as u32) >> 16);
                    c.g[A1][0] = sx((c.g[S4][0] as u32) << 24);
                    c.sw((c.g[A3][0] as u32).wrapping_add(0x1c), c.g[V0][0]);
                    c.g[A2][0] = c.g[V1][0];
                    c.sw((c.g[A3][0] as u32).wrapping_add(0x20), c.g[V1][0]);
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x003d023c);
                    c.g[A1][0] = sx(((c.g[A1][0] as u32) as i32 >> 24) as u32);
                    Callee {
                        addr: 0x003d63f8,
                        f: ee::s14::PATH_TrackStartAuxSendFade,
                    }
                    .call(c, 0x003d023c)?;
                    let t = true;
                    c.g[S5][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x003d0abc;
                        continue;
                    }
                    pc = 0x003d0244;
                    continue;
                }
                0x003d0244 => {
                    c.cycles += 13;
                    c.g[A3][0] = c.lw((c.g[S7][0] as u32).wrapping_sub(0xbe0));
                    c.g[V1][0] = sx((c.g[S4][0] as u32) << 17);
                    c.g[V1][0] = sx(((c.g[V1][0] as u32) as i32 >> 25) as u32);
                    c.g[V0][0] = sx((c.g[S4][0] as u32) >> 16);
                    c.g[A1][0] = sx((c.g[S4][0] as u32) << 24);
                    c.sw((c.g[A3][0] as u32).wrapping_add(0x24), c.g[V0][0]);
                    c.g[A2][0] = c.g[V1][0];
                    c.sw((c.g[A3][0] as u32).wrapping_add(0x28), c.g[V1][0]);
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x003d0270);
                    c.g[A1][0] = sx(((c.g[A1][0] as u32) as i32 >> 24) as u32);
                    Callee {
                        addr: 0x003d6448,
                        f: ee::s14::PATH_TrackStartFade3,
                    }
                    .call(c, 0x003d0270)?;
                    let t = true;
                    c.g[S5][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x003d0abc;
                        continue;
                    }
                    pc = 0x003d0278;
                    continue;
                }
                0x003d0278 => {
                    c.cycles += 9;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x54));
                    c.g[A1][0] = sx((c.g[S4][0] as u32) << 24);
                    c.g[A2][0] = sx((c.g[S4][0] as u32) << 16);
                    c.g[A1][0] = sx(((c.g[A1][0] as u32) as i32 >> 24) as u32);
                    c.g[A2][0] = sx(((c.g[A2][0] as u32) as i32 >> 24) as u32);
                    c.g[RA][0] = sx(0x003d0294);
                    c.g[S5][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    call_ptr(c, 0x002af4e0, 0x003d0294)?;
                    let t = true;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d02f8;
                        continue;
                    }
                    pc = 0x003d029c;
                    continue;
                }
                0x003d029c => {
                    c.cycles += 7;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x54));
                    c.g[A1][0] = sx((c.g[S4][0] as u32) << 24);
                    c.g[A1][0] = sx(((c.g[A1][0] as u32) as i32 >> 24) as u32);
                    c.g[RA][0] = sx(0x003d02b0);
                    c.g[S5][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    call_ptr(c, 0x002af580, 0x003d02b0)?;
                    let t = true;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d02f8;
                        continue;
                    }
                    pc = 0x003d02b8;
                    continue;
                }
                0x003d02b8 => {
                    c.cycles += 16;
                    c.g[A0][0] = c.lw((c.g[S7][0] as u32).wrapping_sub(0xbe0));
                    c.g[V0][0] = sx((c.g[S4][0] as u32) << 24);
                    c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 23) as u32);
                    c.g[S5][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x40));
                    c.g[A1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x34));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[A0][0] = c.lh(c.g[V0][0] as u32);
                    c.g[A0][0] = sx((c.g[A0][0] as u32) << 2);
                    c.g[RA][0] = sx(0x003d02e4);
                    c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    Callee {
                        addr: 0x003d2068,
                        f: ee::s14::PATHI_copyevent,
                    }
                    .call(c, 0x003d02e4)?;
                    c.g[V1][0] = c.lw((c.g[S7][0] as u32).wrapping_sub(0xbe0));
                    c.g[A1][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x003d02f4);
                    c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x30));
                    Callee {
                        addr: 0x003d1f80,
                        f: ee::s14::PATH_AddEventToMaps,
                    }
                    .call(c, 0x003d02f4)?;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    pc = 0x003d02f8;
                    continue;
                }
                0x003d02f8 => {
                    c.cycles += 4;
                    c.g[V0][0] = 0x4000000;
                    c.g[V1][0] = c.g[V1][0] | c.g[V0][0];
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V1][0]);
                    if t {
                        pc = 0x003d0acc;
                        continue;
                    }
                    pc = 0x003d0308;
                    continue;
                }
                0x003d0308 => {
                    c.cycles += 5;
                    c.g[V0][0] = sx((c.g[S4][0] as u32) << 24);
                    c.g[V1][0] = 0xffffffffffffffff;
                    c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 24) as u32);
                    let t = c.g[V0][0] != c.g[V1][0];
                    c.g[A0][0] = c.lw((c.g[S7][0] as u32).wrapping_sub(0xbe0));
                    if t {
                        pc = 0x003d032c;
                        continue;
                    }
                    pc = 0x003d031c;
                    continue;
                }
                0x003d031c => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x003d0324);
                    Callee {
                        addr: 0x003d2218,
                        f: ee::s14::PATH_ClearEventMarkBits,
                    }
                    .call(c, 0x003d0324)?;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d0358;
                        continue;
                    }
                    pc = 0x003d032c;
                    continue;
                }
                0x003d032c => {
                    c.cycles += 11;
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 1);
                    c.g[A1][0] = sx((c.g[S4][0] as u32) << 16);
                    c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x40));
                    c.g[A1][0] = sx(((c.g[A1][0] as u32) as i32 >> 24) as u32);
                    c.g[A2][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x34));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[A0][0] = c.lh(c.g[V0][0] as u32);
                    c.g[A0][0] = sx((c.g[A0][0] as u32) << 2);
                    c.g[RA][0] = sx(0x003d0354);
                    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    Callee {
                        addr: 0x003d21c0,
                        f: ee::s14::PATH_SetEventMarkBit,
                    }
                    .call(c, 0x003d0354)?;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    pc = 0x003d0358;
                    continue;
                }
                0x003d0358 => {
                    c.cycles += 3;
                    c.g[V1][0] = 0x4000000;
                    let t = true;
                    c.g[S5][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x003d0ac4;
                        continue;
                    }
                    pc = 0x003d0364;
                    continue;
                }
                0x003d0364 => {
                    c.cycles += 7;
                    c.sb((c.g[S2][0] as u32).wrapping_add(0x34), c.g[S4][0]);
                    c.g[A0][0] = c.g[S2][0];
                    c.g[S5][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    c.g[RA][0] = sx(0x003d0378);
                    c.g[A1][0] = c.lb((c.g[A0][0] as u32).wrapping_add(0x4));
                    Callee {
                        addr: 0x003d62c8,
                        f: ee::s14::PATH_TrackSetVolume,
                    }
                    .call(c, 0x003d0378)?;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d0ac0;
                        continue;
                    }
                    pc = 0x003d0380;
                    continue;
                }
                0x003d0380 => {
                    c.cycles += 5;
                    c.g[V0][0] = sx((c.g[S4][0] as u32) << 8);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 24);
                    c.g[V0][0] = (c.g[V0][0] < 0x10u64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = sx((c.g[S4][0] as u32) << 16);
                    if t {
                        pc = 0x003d03ec;
                        continue;
                    }
                    pc = 0x003d0394;
                    continue;
                }
                0x003d0394 => {
                    c.cycles += 4;
                    c.g[V1][0] = 0xffffffffffffffdf;
                    c.g[A0][0] = sx(((c.g[V0][0] as u32) as i32 >> 16) as u32);
                    let t = c.g[A0][0] != c.g[V1][0];
                    c.g[V0][0] = 0xffffffffffffffe0;
                    if t {
                        pc = 0x003d03b8;
                        continue;
                    }
                    pc = 0x003d03a4;
                    continue;
                }
                0x003d03a4 => {
                    c.cycles += 5;
                    c.g[V1][0] = c.lhu((c.g[S2][0] as u32).wrapping_add(0x36));
                    c.g[V0][0] = 0xffffffffffff0000;
                    c.g[S4][0] = c.g[S4][0] & c.g[V0][0];
                    let t = true;
                    c.g[S4][0] = c.g[S4][0] | c.g[V1][0];
                    if t {
                        pc = 0x003d03d4;
                        continue;
                    }
                    pc = 0x003d03b8;
                    continue;
                }
                0x003d03b8 => {
                    c.cycles += 2;
                    let t = c.g[A0][0] != c.g[V0][0];
                    c.g[V0][0] = sx((c.g[S4][0] as u32) << 8);
                    if t {
                        pc = 0x003d03d8;
                        continue;
                    }
                    pc = 0x003d03c0;
                    continue;
                }
                0x003d03c0 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[S7][0] as u32).wrapping_sub(0xbe0));
                    c.g[V1][0] = 0xffffffffffff0000;
                    c.g[S4][0] = c.g[S4][0] & c.g[V1][0];
                    c.g[A0][0] = c.lhu((c.g[V0][0] as u32).wrapping_add(0x8));
                    c.g[S4][0] = c.g[S4][0] | c.g[A0][0];
                    pc = 0x003d03d4;
                    continue;
                }
                0x003d03d4 => {
                    c.cycles += 1;
                    c.g[V0][0] = sx((c.g[S4][0] as u32) << 8);
                    pc = 0x003d03d8;
                    continue;
                }
                0x003d03d8 => {
                    c.cycles += 5;
                    c.g[V1][0] = c.lw((c.g[S7][0] as u32).wrapping_sub(0xbe0));
                    c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 24) as u32);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 1);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.sh((c.g[V1][0] as u32).wrapping_add(0xbc), c.g[S4][0]);
                    pc = 0x003d03ec;
                    continue;
                }
                0x003d03ec => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = 0x4000000;
                    let t = true;
                    c.g[S5][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x003d0ac4;
                        continue;
                    }
                    pc = 0x003d03fc;
                    continue;
                }
                0x003d03fc => {
                    c.cycles += 7;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[A2][0] = c.g[V0][0];
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 16);
                    c.g[A0][0] = c.g[V0][0] & 0xf;
                    c.g[V1][0] = (c.g[A0][0] < 0x6u64) as u64;
                    let t = c.g[V1][0] == 0u64;
                    c.g[V0][0] = 0x490000;
                    if t {
                        pc = 0x003d09f8;
                        continue;
                    }
                    pc = 0x003d0418;
                    continue;
                }
                0x003d0418 => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[A0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x5a70));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x003d0430 => {
                    c.cycles += 6;
                    c.g[RA][0] = sx(0x003d0438);
                    c.g[A0][0] = c.g[S2][0];
                    Callee {
                        addr: 0x003d0cc8,
                        f: ee::s14::PATH_TrackGetStatus,
                    }
                    .call(c, 0x003d0438)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[V0][0] = 0x5;
                    let t = c.g[S4][0] == c.g[V0][0];
                    c.g[V0][0] = 0x6;
                    if t {
                        pc = 0x003d0488;
                        continue;
                    }
                    pc = 0x003d0448;
                    continue;
                }
                0x003d0448 => {
                    c.cycles += 2;
                    let t = c.g[S4][0] != c.g[V0][0];
                    c.g[A1][0] = 0x400000;
                    if t {
                        pc = 0x003d04a0;
                        continue;
                    }
                    pc = 0x003d0450;
                    continue;
                }
                0x003d0450 => {
                    c.cycles += 14;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = 0xfffffffffff00000;
                    c.g[V1][0] = c.g[V1][0] | 0xffff;
                    c.g[A0][0] = 0x20000;
                    c.g[V0][0] = c.g[V0][0] & c.g[V1][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[A0][0];
                    c.g[V1][0] = 0x4000000;
                    c.g[V0][0] = c.g[V0][0] | c.g[A1][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    c.g[V1][0] = c.lh((c.g[S2][0] as u32).wrapping_add(0x36));
                    c.sh((c.g[S1][0] as u32).wrapping_add(0xe), 0u64);
                    let t = true;
                    c.sh((c.g[S1][0] as u32).wrapping_add(0xc), c.g[V1][0]);
                    if t {
                        pc = 0x003d09f8;
                        continue;
                    }
                    pc = 0x003d0488;
                    continue;
                }
                0x003d0488 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x2;
                    let t = c.g[A0][0] != c.g[V0][0];
                    c.g[V1][0] = 0x4000000;
                    if t {
                        pc = 0x003d04a0;
                        continue;
                    }
                    pc = 0x003d0494;
                    continue;
                }
                0x003d0494 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    pc = 0x003d04a0;
                    continue;
                }
                0x003d04a0 => {
                    c.cycles += 2;
                    let t = c.g[S4][0] != c.g[A0][0];
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d04a8;
                    continue;
                }
                0x003d04a8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V1][0] = 0x4000000;
                    if t {
                        pc = 0x003d09f0;
                        continue;
                    }
                    pc = 0x003d04b0;
                    continue;
                }
                0x003d04b0 => {
                    c.cycles += 14;
                    c.g[A0][0] = c.lw((c.g[S7][0] as u32).wrapping_sub(0xbe0));
                    c.g[V0][0] = sx((c.g[A2][0] as u32) >> 23);
                    c.g[A1][0] = sx((c.g[S4][0] as u32) << 16);
                    c.g[T1][0] = c.g[V0][0] & 0x7;
                    c.g[A2][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x38));
                    c.g[V1][0] = sx(((c.g[A1][0] as u32) as i32 >> 15) as u32);
                    c.g[A3][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x34));
                    c.g[T0][0] = c.g[A1][0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A2][0] as u32));
                    c.g[A0][0] = (c.g[T1][0] < 0x7u64) as u64;
                    c.g[V0][0] = c.lh(c.g[V1][0] as u32);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    let t = c.g[A0][0] == 0u64;
                    c.g[A1][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    if t {
                        pc = 0x003d09f8;
                        continue;
                    }
                    pc = 0x003d04e8;
                    continue;
                }
                0x003d04e8 => {
                    c.cycles += 7;
                    c.g[V0][0] = 0x490000;
                    c.g[V1][0] = sx((c.g[T1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x5a90));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x003d0504 => {
                    c.cycles += 4;
                    c.g[V1][0] = sx(((c.g[S4][0] as u32) as i32 >> 16) as u32);
                    c.g[V0][0] = 0x1;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = ((c.g[V1][0] as i64) < 2i64) as u64;
                    if t {
                        pc = 0x003d0550;
                        continue;
                    }
                    pc = 0x003d0514;
                    continue;
                }
                0x003d0514 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x2;
                    if t {
                        pc = 0x003d052c;
                        continue;
                    }
                    pc = 0x003d051c;
                    continue;
                }
                0x003d051c => {
                    c.cycles += 2;

                    if c.g[V1][0] == 0u64 {
                        c.g[V1][0] = c.lh((c.g[S2][0] as u32).wrapping_add(0x36));
                        pc = 0x003d053c;
                        continue;
                    }
                    pc = 0x003d0524;
                    continue;
                }
                0x003d0524 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d052c;
                    continue;
                }
                0x003d052c => {
                    c.cycles += 2;

                    if c.g[V1][0] == c.g[V0][0] {
                        c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x30));
                        pc = 0x003d0594;
                        continue;
                    }
                    pc = 0x003d0534;
                    continue;
                }
                0x003d0534 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d053c;
                    continue;
                }
                0x003d053c => {
                    c.cycles += 3;
                    c.g[V0][0] = sx(((c.g[T0][0] as u32) as i32 >> 16) as u32);
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0548;
                    continue;
                }
                0x003d0548 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V1][0] = 0x4000000;
                    if t {
                        pc = 0x003d09f0;
                        continue;
                    }
                    pc = 0x003d0550;
                    continue;
                }
                0x003d0550 => {
                    c.cycles += 2;

                    if c.g[A1][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0558;
                    continue;
                }
                0x003d0558 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lh(c.g[A1][0] as u32);

                    if c.g[V0][0] != 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0564;
                    continue;
                }
                0x003d0564 => {
                    c.cycles += 3;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x30));

                    if c.g[V1][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0570;
                    continue;
                }
                0x003d0570 => {
                    c.cycles += 7;
                    c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = 0xfffffffffff00000;
                    c.g[V1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.g[V0][0] & c.g[A0][0];
                    c.g[V1][0] = c.g[V1][0] & c.g[A0][0];
                    let t = c.g[V0][0] != c.g[V1][0];
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d058c;
                    continue;
                }
                0x003d058c => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V1][0] = 0x4000000;
                    if t {
                        pc = 0x003d09f0;
                        continue;
                    }
                    pc = 0x003d0594;
                    continue;
                }
                0x003d0594 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = sx(((c.g[T0][0] as u32) as i32 >> 16) as u32);
                    if t {
                        pc = 0x003d09f8;
                        continue;
                    }
                    pc = 0x003d059c;
                    continue;
                }
                0x003d059c => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw(c.g[V0][0] as u32);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 21);
                    c.g[V0][0] = c.g[V0][0] & 0x3f;
                    let t = c.g[V0][0] != c.g[V1][0];
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d05b0;
                    continue;
                }
                0x003d05b0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V1][0] = 0x4000000;
                    if t {
                        pc = 0x003d09f0;
                        continue;
                    }
                    pc = 0x003d05b8;
                    continue;
                }
                0x003d05b8 => {
                    c.cycles += 4;
                    c.g[V1][0] = sx(((c.g[S4][0] as u32) as i32 >> 16) as u32);
                    c.g[V0][0] = 0x1;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = ((c.g[V1][0] as i64) < 2i64) as u64;
                    if t {
                        pc = 0x003d0604;
                        continue;
                    }
                    pc = 0x003d05c8;
                    continue;
                }
                0x003d05c8 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x2;
                    if t {
                        pc = 0x003d05e0;
                        continue;
                    }
                    pc = 0x003d05d0;
                    continue;
                }
                0x003d05d0 => {
                    c.cycles += 2;

                    if c.g[V1][0] == 0u64 {
                        c.g[V1][0] = c.lh((c.g[S2][0] as u32).wrapping_add(0x36));
                        pc = 0x003d05f0;
                        continue;
                    }
                    pc = 0x003d05d8;
                    continue;
                }
                0x003d05d8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d05e0;
                    continue;
                }
                0x003d05e0 => {
                    c.cycles += 2;

                    if c.g[V1][0] == c.g[V0][0] {
                        c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x30));
                        pc = 0x003d0648;
                        continue;
                    }
                    pc = 0x003d05e8;
                    continue;
                }
                0x003d05e8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d05f0;
                    continue;
                }
                0x003d05f0 => {
                    c.cycles += 3;
                    c.g[V0][0] = sx(((c.g[T0][0] as u32) as i32 >> 16) as u32);
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d05fc;
                    continue;
                }
                0x003d05fc => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V1][0] = 0x4000000;
                    if t {
                        pc = 0x003d09f0;
                        continue;
                    }
                    pc = 0x003d0604;
                    continue;
                }
                0x003d0604 => {
                    c.cycles += 3;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x30));

                    if c.g[V1][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0610;
                    continue;
                }
                0x003d0610 => {
                    c.cycles += 2;

                    if c.g[A1][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0618;
                    continue;
                }
                0x003d0618 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lh(c.g[A1][0] as u32);

                    if c.g[V0][0] != 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0624;
                    continue;
                }
                0x003d0624 => {
                    c.cycles += 7;
                    c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = 0xfffffffffff00000;
                    c.g[V1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.g[V0][0] & c.g[A0][0];
                    c.g[V1][0] = c.g[V1][0] & c.g[A0][0];
                    let t = c.g[V0][0] == c.g[V1][0];
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0640;
                    continue;
                }
                0x003d0640 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V1][0] = 0x4000000;
                    if t {
                        pc = 0x003d09f0;
                        continue;
                    }
                    pc = 0x003d0648;
                    continue;
                }
                0x003d0648 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = sx(((c.g[T0][0] as u32) as i32 >> 16) as u32);
                    if t {
                        pc = 0x003d09f8;
                        continue;
                    }
                    pc = 0x003d0650;
                    continue;
                }
                0x003d0650 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw(c.g[V0][0] as u32);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 21);
                    c.g[V0][0] = c.g[V0][0] & 0x3f;
                    let t = c.g[V0][0] == c.g[V1][0];
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0664;
                    continue;
                }
                0x003d0664 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V1][0] = 0x4000000;
                    if t {
                        pc = 0x003d09f0;
                        continue;
                    }
                    pc = 0x003d066c;
                    continue;
                }
                0x003d066c => {
                    c.cycles += 4;
                    c.g[V1][0] = sx(((c.g[S4][0] as u32) as i32 >> 16) as u32);
                    c.g[V0][0] = 0x1;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = ((c.g[V1][0] as i64) < 2i64) as u64;
                    if t {
                        pc = 0x003d06bc;
                        continue;
                    }
                    pc = 0x003d067c;
                    continue;
                }
                0x003d067c => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x2;
                    if t {
                        pc = 0x003d0694;
                        continue;
                    }
                    pc = 0x003d0684;
                    continue;
                }
                0x003d0684 => {
                    c.cycles += 2;

                    if c.g[V1][0] == 0u64 {
                        c.g[V1][0] = c.lh((c.g[S2][0] as u32).wrapping_add(0x36));
                        pc = 0x003d06a4;
                        continue;
                    }
                    pc = 0x003d068c;
                    continue;
                }
                0x003d068c => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0694;
                    continue;
                }
                0x003d0694 => {
                    c.cycles += 2;

                    if c.g[V1][0] == c.g[V0][0] {
                        c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x30));
                        pc = 0x003d0700;
                        continue;
                    }
                    pc = 0x003d069c;
                    continue;
                }
                0x003d069c => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d06a4;
                    continue;
                }
                0x003d06a4 => {
                    c.cycles += 1;
                    c.g[V0][0] = sx(((c.g[T0][0] as u32) as i32 >> 16) as u32);
                    pc = 0x003d06a8;
                    continue;
                }
                0x003d06a8 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[V1][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d06b4;
                    continue;
                }
                0x003d06b4 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V1][0] = 0x4000000;
                    if t {
                        pc = 0x003d09f0;
                        continue;
                    }
                    pc = 0x003d06bc;
                    continue;
                }
                0x003d06bc => {
                    c.cycles += 3;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x30));

                    if c.g[A0][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d06c8;
                    continue;
                }
                0x003d06c8 => {
                    c.cycles += 2;

                    if c.g[A1][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d06d0;
                    continue;
                }
                0x003d06d0 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lh(c.g[A1][0] as u32);

                    if c.g[V0][0] != 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d06dc;
                    continue;
                }
                0x003d06dc => {
                    c.cycles += 4;
                    c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) >> 20);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 20);
                    pc = 0x003d06ec;
                    continue;
                }
                0x003d06ec => {
                    c.cycles += 3;
                    c.g[V1][0] = (c.g[V1][0] < c.g[V0][0]) as u64;
                    let t = c.g[V1][0] == 0u64;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d06f8;
                    continue;
                }
                0x003d06f8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V1][0] = 0x4000000;
                    if t {
                        pc = 0x003d09f0;
                        continue;
                    }
                    pc = 0x003d0700;
                    continue;
                }
                0x003d0700 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = sx(((c.g[T0][0] as u32) as i32 >> 16) as u32);
                    if t {
                        pc = 0x003d09f8;
                        continue;
                    }
                    pc = 0x003d0708;
                    continue;
                }
                0x003d0708 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw(c.g[V0][0] as u32);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 21);
                    let t = true;
                    c.g[V0][0] = c.g[V0][0] & 0x3f;
                    if t {
                        if back_edge_unwinds(c, 0x003d06ec) {
                            return Ok(());
                        }
                        pc = 0x003d06ec;
                        continue;
                    }
                    pc = 0x003d0718;
                    continue;
                }
                0x003d0718 => {
                    c.cycles += 4;
                    c.g[V1][0] = sx(((c.g[S4][0] as u32) as i32 >> 16) as u32);
                    c.g[V0][0] = 0x1;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = ((c.g[V1][0] as i64) < 2i64) as u64;
                    if t {
                        pc = 0x003d0758;
                        continue;
                    }
                    pc = 0x003d0728;
                    continue;
                }
                0x003d0728 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x2;
                    if t {
                        pc = 0x003d0740;
                        continue;
                    }
                    pc = 0x003d0730;
                    continue;
                }
                0x003d0730 => {
                    c.cycles += 2;

                    if c.g[V1][0] == 0u64 {
                        c.g[V0][0] = c.lh((c.g[S2][0] as u32).wrapping_add(0x36));
                        pc = 0x003d0750;
                        continue;
                    }
                    pc = 0x003d0738;
                    continue;
                }
                0x003d0738 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0740;
                    continue;
                }
                0x003d0740 => {
                    c.cycles += 2;

                    if c.g[V1][0] == c.g[V0][0] {
                        c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x30));
                        pc = 0x003d079c;
                        continue;
                    }
                    pc = 0x003d0748;
                    continue;
                }
                0x003d0748 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0750;
                    continue;
                }
                0x003d0750 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V1][0] = sx(((c.g[T0][0] as u32) as i32 >> 16) as u32);
                    if t {
                        if back_edge_unwinds(c, 0x003d06a8) {
                            return Ok(());
                        }
                        pc = 0x003d06a8;
                        continue;
                    }
                    pc = 0x003d0758;
                    continue;
                }
                0x003d0758 => {
                    c.cycles += 3;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x30));

                    if c.g[A0][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0764;
                    continue;
                }
                0x003d0764 => {
                    c.cycles += 2;

                    if c.g[A1][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d076c;
                    continue;
                }
                0x003d076c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lh(c.g[A1][0] as u32);

                    if c.g[V0][0] != 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0778;
                    continue;
                }
                0x003d0778 => {
                    c.cycles += 4;
                    c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) >> 20);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 20);
                    pc = 0x003d0788;
                    continue;
                }
                0x003d0788 => {
                    c.cycles += 3;
                    c.g[V0][0] = (c.g[V0][0] < c.g[V1][0]) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0794;
                    continue;
                }
                0x003d0794 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V1][0] = 0x4000000;
                    if t {
                        pc = 0x003d09f0;
                        continue;
                    }
                    pc = 0x003d079c;
                    continue;
                }
                0x003d079c => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = sx(((c.g[T0][0] as u32) as i32 >> 16) as u32);
                    if t {
                        pc = 0x003d09f8;
                        continue;
                    }
                    pc = 0x003d07a4;
                    continue;
                }
                0x003d07a4 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw(c.g[V0][0] as u32);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 21);
                    let t = true;
                    c.g[V0][0] = c.g[V0][0] & 0x3f;
                    if t {
                        if back_edge_unwinds(c, 0x003d0788) {
                            return Ok(());
                        }
                        pc = 0x003d0788;
                        continue;
                    }
                    pc = 0x003d07b4;
                    continue;
                }
                0x003d07b4 => {
                    c.cycles += 4;
                    c.g[V1][0] = sx(((c.g[S4][0] as u32) as i32 >> 16) as u32);
                    c.g[V0][0] = 0x1;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = ((c.g[V1][0] as i64) < 2i64) as u64;
                    if t {
                        pc = 0x003d07f8;
                        continue;
                    }
                    pc = 0x003d07c4;
                    continue;
                }
                0x003d07c4 => {
                    c.cycles += 2;

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = 0x2;
                        pc = 0x003d07dc;
                        continue;
                    }
                    pc = 0x003d07cc;
                    continue;
                }
                0x003d07cc => {
                    c.cycles += 2;

                    if c.g[V1][0] == 0u64 {
                        c.g[V0][0] = c.lh((c.g[S2][0] as u32).wrapping_add(0x36));
                        pc = 0x003d07ec;
                        continue;
                    }
                    pc = 0x003d07d4;
                    continue;
                }
                0x003d07d4 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d07dc;
                    continue;
                }
                0x003d07dc => {
                    c.cycles += 2;

                    if c.g[V1][0] == c.g[V0][0] {
                        c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x30));
                        pc = 0x003d0830;
                        continue;
                    }
                    pc = 0x003d07e4;
                    continue;
                }
                0x003d07e4 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d07ec;
                    continue;
                }
                0x003d07ec => {
                    c.cycles += 1;
                    c.g[V1][0] = sx(((c.g[T0][0] as u32) as i32 >> 16) as u32);
                    pc = 0x003d07f0;
                    continue;
                }
                0x003d07f0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[V1][0] as i64)) as u64;
                    if t {
                        pc = 0x003d09e0;
                        continue;
                    }
                    pc = 0x003d07f8;
                    continue;
                }
                0x003d07f8 => {
                    c.cycles += 2;

                    if c.g[A1][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0800;
                    continue;
                }
                0x003d0800 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lh(c.g[A1][0] as u32);

                    if c.g[V0][0] != 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d080c;
                    continue;
                }
                0x003d080c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x30));

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0818;
                    continue;
                }
                0x003d0818 => {
                    c.cycles += 4;
                    c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) >> 20);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 20);
                    pc = 0x003d0828;
                    continue;
                }
                0x003d0828 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = (c.g[V0][0] < c.g[V1][0]) as u64;
                    if t {
                        pc = 0x003d09e0;
                        continue;
                    }
                    pc = 0x003d0830;
                    continue;
                }
                0x003d0830 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = sx(((c.g[T0][0] as u32) as i32 >> 16) as u32);
                    if t {
                        pc = 0x003d09f8;
                        continue;
                    }
                    pc = 0x003d0838;
                    continue;
                }
                0x003d0838 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw(c.g[V0][0] as u32);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 21);
                    let t = true;
                    c.g[V0][0] = c.g[V0][0] & 0x3f;
                    if t {
                        if back_edge_unwinds(c, 0x003d0828) {
                            return Ok(());
                        }
                        pc = 0x003d0828;
                        continue;
                    }
                    pc = 0x003d0848;
                    continue;
                }
                0x003d0848 => {
                    c.cycles += 4;
                    c.g[V1][0] = sx(((c.g[S4][0] as u32) as i32 >> 16) as u32);
                    c.g[V0][0] = 0x1;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = ((c.g[V1][0] as i64) < 2i64) as u64;
                    if t {
                        pc = 0x003d0888;
                        continue;
                    }
                    pc = 0x003d0858;
                    continue;
                }
                0x003d0858 => {
                    c.cycles += 2;

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = 0x2;
                        pc = 0x003d0870;
                        continue;
                    }
                    pc = 0x003d0860;
                    continue;
                }
                0x003d0860 => {
                    c.cycles += 2;

                    if c.g[V1][0] == 0u64 {
                        c.g[V1][0] = c.lh((c.g[S2][0] as u32).wrapping_add(0x36));
                        pc = 0x003d0880;
                        continue;
                    }
                    pc = 0x003d0868;
                    continue;
                }
                0x003d0868 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0870;
                    continue;
                }
                0x003d0870 => {
                    c.cycles += 2;

                    if c.g[V1][0] == c.g[V0][0] {
                        c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x30));
                        pc = 0x003d08cc;
                        continue;
                    }
                    pc = 0x003d0878;
                    continue;
                }
                0x003d0878 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0880;
                    continue;
                }
                0x003d0880 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = sx(((c.g[T0][0] as u32) as i32 >> 16) as u32);
                    if t {
                        if back_edge_unwinds(c, 0x003d07f0) {
                            return Ok(());
                        }
                        pc = 0x003d07f0;
                        continue;
                    }
                    pc = 0x003d0888;
                    continue;
                }
                0x003d0888 => {
                    c.cycles += 2;

                    if c.g[A1][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0890;
                    continue;
                }
                0x003d0890 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lh(c.g[A1][0] as u32);

                    if c.g[V0][0] != 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d089c;
                    continue;
                }
                0x003d089c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x30));

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d08a8;
                    continue;
                }
                0x003d08a8 => {
                    c.cycles += 4;
                    c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) >> 20);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 20);
                    pc = 0x003d08b8;
                    continue;
                }
                0x003d08b8 => {
                    c.cycles += 3;
                    c.g[V1][0] = (c.g[V1][0] < c.g[V0][0]) as u64;
                    let t = c.g[V1][0] != 0u64;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d08c4;
                    continue;
                }
                0x003d08c4 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V1][0] = 0x4000000;
                    if t {
                        pc = 0x003d09f0;
                        continue;
                    }
                    pc = 0x003d08cc;
                    continue;
                }
                0x003d08cc => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = sx(((c.g[T0][0] as u32) as i32 >> 16) as u32);
                    if t {
                        pc = 0x003d09f8;
                        continue;
                    }
                    pc = 0x003d08d4;
                    continue;
                }
                0x003d08d4 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw(c.g[V0][0] as u32);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 21);
                    let t = true;
                    c.g[V0][0] = c.g[V0][0] & 0x3f;
                    if t {
                        if back_edge_unwinds(c, 0x003d08b8) {
                            return Ok(());
                        }
                        pc = 0x003d08b8;
                        continue;
                    }
                    pc = 0x003d08e4;
                    continue;
                }
                0x003d08e4 => {
                    c.cycles += 5;
                    c.g[V1][0] = sx((c.g[A2][0] as u32) >> 23);
                    c.g[V1][0] = c.g[V1][0] & 0x7;
                    c.g[V0][0] = (c.g[V1][0] < 0x7u64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = c.lb((c.g[S2][0] as u32).wrapping_add(0x34));
                    if t {
                        pc = 0x003d09f8;
                        continue;
                    }
                    pc = 0x003d08f8;
                    continue;
                }
                0x003d08f8 => {
                    c.cycles += 7;
                    c.g[V0][0] = 0x490000;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x5ab0));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x003d0914 => {
                    c.cycles += 2;
                    let t = c.g[S4][0] != c.g[A1][0];
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d091c;
                    continue;
                }
                0x003d091c => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V1][0] = 0x4000000;
                    if t {
                        pc = 0x003d09f0;
                        continue;
                    }
                    pc = 0x003d0924;
                    continue;
                }
                0x003d0924 => {
                    c.cycles += 2;
                    let t = c.g[S4][0] == c.g[A1][0];
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d092c;
                    continue;
                }
                0x003d092c => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V1][0] = 0x4000000;
                    if t {
                        pc = 0x003d09f0;
                        continue;
                    }
                    pc = 0x003d0934;
                    continue;
                }
                0x003d0934 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[S4][0] as i64) < (c.g[A1][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0940;
                    continue;
                }
                0x003d0940 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V1][0] = 0x4000000;
                    if t {
                        pc = 0x003d09f0;
                        continue;
                    }
                    pc = 0x003d0948;
                    continue;
                }
                0x003d0948 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[A1][0] as i64) < (c.g[S4][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d0954;
                    continue;
                }
                0x003d0954 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V1][0] = 0x4000000;
                    if t {
                        pc = 0x003d09f0;
                        continue;
                    }
                    pc = 0x003d095c;
                    continue;
                }
                0x003d095c => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = ((c.g[A1][0] as i64) < (c.g[S4][0] as i64)) as u64;
                    if t {
                        pc = 0x003d09e0;
                        continue;
                    }
                    pc = 0x003d0964;
                    continue;
                }
                0x003d0964 => {
                    c.cycles += 9;
                    c.g[RA][0] = sx(0x003d096c);
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x54));
                    call_ptr(c, 0x002af480, 0x003d096c)?;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[A1][0] = c.g[V0][0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32) >> 23);
                    c.g[V1][0] = c.g[V1][0] & 0x7;
                    c.g[V0][0] = (c.g[V1][0] < 0x7u64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x490000;
                    if t {
                        pc = 0x003d09f8;
                        continue;
                    }
                    pc = 0x003d0988;
                    continue;
                }
                0x003d0988 => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x5ad0));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x003d09a0 => {
                    c.cycles += 9;
                    c.g[RA][0] = sx(0x003d09a8);
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x54));
                    call_ptr(c, 0x002af4b0, 0x003d09a8)?;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[A1][0] = c.g[V0][0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32) >> 23);
                    c.g[V1][0] = c.g[V1][0] & 0x7;
                    c.g[V0][0] = (c.g[V1][0] < 0x7u64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x490000;
                    if t {
                        pc = 0x003d09f8;
                        continue;
                    }
                    pc = 0x003d09c4;
                    continue;
                }
                0x003d09c4 => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x5af0));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x003d09dc => {
                    c.cycles += 1;
                    c.g[V0][0] = ((c.g[S4][0] as i64) < (c.g[A1][0] as i64)) as u64;
                    pc = 0x003d09e0;
                    continue;
                }
                0x003d09e0 => {
                    c.cycles += 2;

                    if c.g[V0][0] != 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d09fc;
                        continue;
                    }
                    pc = 0x003d09e8;
                    continue;
                }
                0x003d09e8 => {
                    c.cycles += 2;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = 0x4000000;
                    pc = 0x003d09f0;
                    continue;
                }
                0x003d09f0 => {
                    c.cycles += 2;
                    c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    pc = 0x003d09f8;
                    continue;
                }
                0x003d09f8 => {
                    c.cycles += 1;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    pc = 0x003d09fc;
                    continue;
                }
                0x003d09fc => {
                    c.cycles += 4;
                    c.g[S0][0] = 0x4000000;
                    c.g[V0][0] = c.g[V0][0] & c.g[S0][0];

                    if c.g[V0][0] != 0u64 {
                        c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x003d0a30;
                        continue;
                    }
                    pc = 0x003d0a0c;
                    continue;
                }
                0x003d0a0c => {
                    c.cycles += 9;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x130));
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x130));
                    c.g[A1][0] = c.lhu((c.g[A0][0] as u32).wrapping_add(0xe));
                    c.g[A0][0] = c.g[S1][0];
                    c.g[A1][0] = c.g[A1][0] & 0x3f;
                    c.g[A1][0] = sx((c.g[A1][0] as u32) << 4);
                    c.g[RA][0] = sx(0x003d0a2c);
                    c.g[A1][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A1][0] as u32));
                    Callee {
                        addr: 0x003d0c20,
                        f: ee::s14::PATH_SkipRemainingActions,
                    }
                    .call(c, 0x003d0a2c)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    pc = 0x003d0a30;
                    continue;
                }
                0x003d0a30 => {
                    c.cycles += 4;
                    c.g[V0][0] = 0x400000;
                    c.g[V0][0] = c.g[A0][0] & c.g[V0][0];
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = sx(((c.g[A0][0] as u32) as i32 >> 26) as u32);
                    if t {
                        pc = 0x003d0a60;
                        continue;
                    }
                    pc = 0x003d0a40;
                    continue;
                }
                0x003d0a40 => {
                    c.cycles += 8;
                    c.g[V1][0] = 0xfffffffffbff0000;
                    c.g[V0][0] = c.g[V0][0] ^ 0x1;
                    c.g[V1][0] = c.g[V1][0] | 0xffff;
                    c.g[V0][0] = c.g[V0][0] & 0x1;
                    c.g[V1][0] = c.g[A0][0] & c.g[V1][0];
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 26);
                    c.g[V1][0] = c.g[V1][0] | c.g[V0][0];
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V1][0]);
                    pc = 0x003d0a60;
                    continue;
                }
                0x003d0a60 => {
                    c.cycles += 6;
                    c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = 0x300000;
                    c.g[V1][0] = 0x100000;
                    c.g[A0][0] = c.g[A1][0] & c.g[V0][0];
                    let t = c.g[A0][0] == c.g[V1][0];
                    c.g[V0][0] = 0x200000;
                    if t {
                        pc = 0x003d0a80;
                        continue;
                    }
                    pc = 0x003d0a78;
                    continue;
                }
                0x003d0a78 => {
                    c.cycles += 2;
                    let t = c.g[A0][0] != c.g[V0][0];
                    c.g[S5][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x003d0acc;
                        continue;
                    }
                    pc = 0x003d0a80;
                    continue;
                }
                0x003d0a80 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[A1][0] & c.g[S0][0];
                    let t = c.g[V0][0] == 0u64;
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x130));
                    if t {
                        pc = 0x003d0aac;
                        continue;
                    }
                    pc = 0x003d0a8c;
                    continue;
                }
                0x003d0a8c => {
                    c.cycles += 8;
                    c.g[A1][0] = sx((c.g[A1][0] as u32) >> 26);
                    c.g[A1][0] = c.g[A1][0] & 0x1;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[A2][0] = c.lhu((c.g[A3][0] as u32).wrapping_add(0xe));
                    c.g[A2][0] = c.g[A2][0] & 0x3f;
                    c.g[A2][0] = sx((c.g[A2][0] as u32) << 4);
                    c.g[RA][0] = sx(0x003d0aac);
                    c.g[A2][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[A2][0] as u32));
                    Callee {
                        addr: 0x003d0b78,
                        f: ee::s14::PATH_SkipCondBlock,
                    }
                    .call(c, 0x003d0aac)?;
                    pc = 0x003d0aac;
                    continue;
                }
                0x003d0aac => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[S5][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    let t = true;
                    c.g[V0][0] = c.g[V0][0] | c.g[S0][0];
                    if t {
                        pc = 0x003d0ac8;
                        continue;
                    }
                    pc = 0x003d0abc;
                    continue;
                }
                0x003d0abc => {
                    c.cycles += 1;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    pc = 0x003d0ac0;
                    continue;
                }
                0x003d0ac0 => {
                    c.cycles += 1;
                    c.g[V1][0] = 0x4000000;
                    pc = 0x003d0ac4;
                    continue;
                }
                0x003d0ac4 => {
                    c.cycles += 1;
                    c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                    pc = 0x003d0ac8;
                    continue;
                }
                0x003d0ac8 => {
                    c.cycles += 1;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    pc = 0x003d0acc;
                    continue;
                }
                0x003d0acc => {
                    c.cycles += 1;
                    c.g[S3][0] = c.g[S5][0];
                    pc = 0x003d0ad0;
                    continue;
                }
                0x003d0ad0 => {
                    c.cycles += 1;
                    c.g[V0][0] = ((c.g[S3][0] as i64) < 24i64) as u64;
                    pc = 0x003d0ad4;
                    continue;
                }
                0x003d0ad4 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A1][0] = 0x1;
                    if t {
                        if back_edge_unwinds(c, 0x003cfc88) {
                            return Ok(());
                        }
                        pc = 0x003cfc88;
                        continue;
                    }
                    pc = 0x003d0adc;
                    continue;
                }
                0x003d0adc => {
                    c.cycles += 15;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x1d0));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 26);
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x1c0));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x1b0));
                    c.g[V0][0] = c.g[V0][0] & 0x1;
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x1a0));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x190));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x180));
                    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x170));
                    c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x160));
                    c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x150));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x140));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x1e0));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x003cfc30, 0x003d0b18);
                    return Ok(());
                }
            }
        }
    });
}







/// `int PATH_PlatGetTrackStatus(int slot, int* elapsed_ms, int* remaining_ms)`
/// (0x2aec58): reads one of the 24 sound-bank monitor slots (`D_004D3E98[slot]`),
/// locks the sound system and refreshes the slot's stream state (in-memory
/// streams: position from the stream header; streaming ones: each sub-request's
/// state), stores the two out values, and returns 0, -1 (no slot) or -2 (no
/// stream handle). Straight transcription of the generated body (labels kept).
#[allow(
    unused_labels,
    unused_assignments,
    unused_mut,
    unreachable_code,
    unused_variables
)]
pub fn path_plat_get_track_status(c: &mut Cpu) {
    guest(c, |c| {
        'b_2aef80: {
            'b_2aeca8: {
                c.cycles += 18;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x130));
                c.g[V0][0] = 0x4d0000;
                c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x100));
                c.g[A0][0] = sx((c.g[A0][0] as u32) << 2);
                c.sq(20, (c.g[SP][0] as u32).wrapping_add(0xe0));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3e98));
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x110));
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                c.sq(19, (c.g[SP][0] as u32).wrapping_add(0xf0));
                c.g[S4][0] = c.g[A1][0];
                c.sq(21, (c.g[SP][0] as u32).wrapping_add(0xd0));
                c.g[S2][0] = c.g[A2][0];
                c.sd((c.g[SP][0] as u32).wrapping_add(0xc0), c.g[RA][0]);
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x120));
                c.g[S0][0] = c.lw(c.g[A0][0] as u32);
                c.sw(c.g[S4][0] as u32, 0u64);
                let t = c.g[S0][0] != 0u64;
                c.sw(c.g[S2][0] as u32, 0u64);
                if t {
                    break 'b_2aeca8;
                } else {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = 0xffffffffffffffff;
                    if t {
                        break 'b_2aef80;
                    } else {
                        break 'b_2aeca8;
                    }
                }
            }
            'b_2aecc4: {
                c.cycles += 5;
                c.g[V1][0] = 0x1;
                c.g[V0][0] = c.lw(c.g[S0][0] as u32);
                c.g[S5][0] = 0xfffffffffffffff8;
                let t = (c.g[V0][0] as i64) >= 0;
                c.sw((c.g[S0][0] as u32).wrapping_add(0x58), c.g[V1][0]);
                if t {
                    break 'b_2aecc4;
                } else {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = 0xfffffffffffffffe;
                    if t {
                        break 'b_2aef80;
                    } else {
                        break 'b_2aecc4;
                    }
                }
            }
            'b_2aef6c: {
                'b_2aef68: {
                    'b_2aeddc: {
                        c.cycles += 5;
                        c.g[RA][0] = sx(0x002aeccc);
                        c.sb((c.g[S0][0] as u32).wrapping_add(0x65), c.g[V1][0]);
                        call_ptr(c, 0x003b58a0, 0x002aeccc)?;
                        c.g[V0][0] = c.lb((c.g[S0][0] as u32).wrapping_add(0x64));
                        if c.g[V0][0] == 0u64 {
                            c.g[A0][0] = c.lw(c.g[S0][0] as u32);
                            break 'b_2aeddc;
                        } else {
                            c.cycles += 3;
                            c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                            if (c.g[A1][0] as i64) < 0 {
                                c.sw((c.g[S0][0] as u32).wrapping_add(0x48), c.g[S4][0]);
                                break 'b_2aef6c;
                            } else {
                                c.cycles += 4;
                                c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x6c));
                                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
                                let t = (c.g[V1][0] as i64) < 0;
                                c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                                if t {
                                    break 'b_2aef68;
                                } else {
                                    'b_2aedac: {
                                        c.cycles += 7;
                                        c.g[A0][0] = c.lw(c.g[S0][0] as u32);
                                        c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                                        c.g[RA][0] = sx(0x002aed04);
                                        c.g[T0][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
                                        call_ptr(c, 0x003b6670, 0x002aed04)?;
                                        c.g[S5][0] = c.g[V0][0];
                                        if (c.g[S5][0] as i64) < 0 {
                                            c.g[V1][0] = c.lw(c.g[S2][0] as u32);
                                            break 'b_2aedac;
                                        } else {
                                            'b_2aed3c: {
                                                c.cycles += 6;
                                                c.g[V0][0] =
                                                    c.lw((c.g[S0][0] as u32).wrapping_add(0x6c));
                                                c.g[RA][0] = sx(0x002aed1c);
                                                c.g[A0][0] =
                                                    c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
                                                call_ptr(c, 0x003b8ad8, 0x002aed1c)?;
                                                c.g[V1][0] = c.g[V0][0];
                                                let t = (c.g[V1][0] as i64) >= 0;
                                                c.sw(c.g[S2][0] as u32, c.g[V1][0]);
                                                if t {
                                                    break 'b_2aed3c;
                                                } else {
                                                    c.cycles += 5;
                                                    c.sw(c.g[S2][0] as u32, 0u64);
                                                    c.g[V1][0] = 0xffffffffffffffff;
                                                    c.g[V0][0] = c
                                                        .lw((c.g[S0][0] as u32).wrapping_add(0x6c));
                                                    let t = true;
                                                    c.sw(
                                                        (c.g[V0][0] as u32).wrapping_add(0x4),
                                                        c.g[V1][0],
                                                    );
                                                    if t {
                                                        break 'b_2aef68;
                                                    } else {
                                                        break 'b_2aed3c;
                                                    }
                                                }
                                            }
                                            'b_2aed7c: {
                                                'b_2aed60: {
                                                    c.cycles += 5;
                                                    c.g[V0][0] = 0xa;
                                                    c.g[A0][0] = c
                                                        .lw((c.g[SP][0] as u32).wrapping_add(0xa0));
                                                    c.mult(0, 2, 3, 2);
                                                    let t = (c.g[A0][0] as i64) < 0;
                                                    c.sw(c.g[S2][0] as u32, c.g[V0][0]);
                                                    if t {
                                                        break 'b_2aed60;
                                                    } else {
                                                        c.cycles += 4;
                                                        c.mtc1(4, 2);
                                                        c.cvt_s_w(2, 2);
                                                        let t = true;
                                                        c.g[V0][0] = c.lhu(
                                                            (c.g[SP][0] as u32).wrapping_add(0x20),
                                                        );
                                                        if t {
                                                            break 'b_2aed7c;
                                                        } else {
                                                            break 'b_2aed60;
                                                        }
                                                    }
                                                }
                                                c.cycles += 7;
                                                c.g[V1][0] = sx((c.g[A0][0] as u32) >> 1);
                                                c.g[V0][0] = c.g[A0][0] & 0x1;
                                                c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                                                c.mtc1(2, 2);
                                                c.cvt_s_w(2, 2);
                                                c.add_s(2, 2, 2);
                                                c.g[V0][0] =
                                                    c.lhu((c.g[SP][0] as u32).wrapping_add(0x20));
                                                break 'b_2aed7c;
                                            }
                                            c.cycles += 12;
                                            c.g[AT][0] = 0x447a0000;
                                            c.mtc1(1, 1);
                                            c.mtc1(2, 0);
                                            c.cvt_s_w(0, 0);
                                            c.g[V1][0] = c.lw(c.g[S2][0] as u32);
                                            c.div_s(0, 2, 0);
                                            c.mul_s(0, 0, 1);
                                            c.cvt_w_s(1, 0);
                                            c.mfc1(2, 1);
                                            c.g[V0][0] =
                                                sx((c.g[V0][0] as u32)
                                                    .wrapping_sub(c.g[V1][0] as u32));
                                            c.sw(c.g[S4][0] as u32, c.g[V0][0]);
                                            c.g[V1][0] = c.lw(c.g[S2][0] as u32);
                                            break 'b_2aedac;
                                        }
                                    }
                                    c.cycles += 12;
                                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x6c));
                                    c.sw((c.g[V0][0] as u32).wrapping_add(0x8), c.g[V1][0]);
                                    c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x6c));
                                    c.g[V0][0] = c.lw(c.g[A1][0] as u32);
                                    c.sw((c.g[S0][0] as u32).wrapping_add(0x50), c.g[V0][0]);
                                    c.g[RA][0] = sx(0x002aedc8);
                                    c.g[A0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x4));
                                    call_ptr(c, 0x003b86c0, 0x002aedc8)?;
                                    c.sw((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x6c));
                                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
                                    let t = true;
                                    c.sw((c.g[S0][0] as u32).wrapping_add(0x5c), c.g[V1][0]);
                                    if t {
                                        break 'b_2aef68;
                                    } else {
                                        break 'b_2aeddc;
                                    }
                                }
                            }
                        }
                    }
                    'b_2aee00: {
                        c.cycles += 9;
                        c.g[RA][0] = sx(0x002aede4);
                        c.g[A1][0] = c.g[SP][0];
                        call_ptr(c, 0x003b7b48, 0x002aede4)?;
                        c.sw((c.g[S0][0] as u32).wrapping_add(0x50), 0u64);
                        c.g[S5][0] = c.g[V0][0];
                        c.g[V1][0] = c.lb((c.g[S0][0] as u32).wrapping_add(0x66));
                        c.g[V0][0] = c.lw(c.g[SP][0] as u32);
                        c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[V1][0] as i64)) as u64;
                        if c.g[V0][0] == 0u64 {
                            c.sw((c.g[S0][0] as u32).wrapping_add(0x58), 0u64);
                            break 'b_2aee00;
                        } else {
                            break 'b_2aee00;
                        }
                    }
                    'b_2aef5c: {
                        c.cycles += 3;
                        c.g[V0][0] = c.lb((c.g[S0][0] as u32).wrapping_add(0x66));
                        let t = (c.g[V0][0] as i64) <= 0;
                        c.g[S3][0] = 0u64;
                        if t {
                            break 'b_2aef5c;
                        } else {
                            c.cycles += 1;
                            c.g[S1][0] = 0u64;
                            'l_2aee10: loop {
                                'b_2aef4c: {
                                    c.cycles += 8;
                                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x6c));
                                    c.g[V0][0] =
                                        sx((c.g[S1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                    c.sw((c.g[V0][0] as u32).wrapping_add(0x8), 0u64);
                                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x6c));
                                    c.g[V1][0] =
                                        sx((c.g[S1][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                    c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                                    if (c.g[A0][0] as i64) < 0 {
                                        c.g[V0][0] = c.lb((c.g[S0][0] as u32).wrapping_add(0x66));
                                        break 'b_2aef4c;
                                    } else {
                                        'b_2aef48: {
                                            'b_2aef3c: {
                                                'b_2aeeb8: {
                                                    'b_2aee70: {
                                                        c.cycles += 6;
                                                        c.g[RA][0] = sx(0x002aee38);
                                                        c.g[A1][0] =
                                                            sx((c.g[SP][0] as u32)
                                                                .wrapping_add(0x10));
                                                        call_ptr(c, 0x003b7c40, 0x002aee38)?;
                                                        c.g[V1][0] = c
                                                            .lw((c.g[SP][0] as u32)
                                                                .wrapping_add(0x10));
                                                        c.g[V0][0] = 0x1;
                                                        let t = c.g[V1][0] == c.g[V0][0];
                                                        c.g[V0][0] =
                                                            ((c.g[V1][0] as i64) < 2i64) as u64;
                                                        if t {
                                                            break 'b_2aee70;
                                                        } else {
                                                            'b_2aee60: {
                                                                c.cycles += 2;
                                                                let t = c.g[V0][0] == 0u64;
                                                                c.g[V0][0] = 0x2;
                                                                if t {
                                                                    break 'b_2aee60;
                                                                } else {
                                                                    c.cycles += 2;
                                                                    let t = c.g[V1][0] == 0u64;
                                                                    c.g[V0][0] = c
                                                                        .lw((c.g[SP][0] as u32)
                                                                            .wrapping_add(0x14));
                                                                    if t {
                                                                        break 'b_2aeeb8;
                                                                    } else {
                                                                        c.cycles += 2;
                                                                        let t = true;
                                                                        c.g[V0][0] = c.lw((c.g[S0]
                                                                            [0]
                                                                            as u32)
                                                                            .wrapping_add(0x6c));
                                                                        if t {
                                                                            break 'b_2aef3c;
                                                                        } else {
                                                                            break 'b_2aee60;
                                                                        }
                                                                    }
                                                                }
                                                            }
                                                            c.cycles += 2;
                                                            let t = c.g[V1][0] == c.g[V0][0];
                                                            c.g[V0][0] = c.lw((c.g[SP][0] as u32)
                                                                .wrapping_add(0x14));
                                                            if t {
                                                                break 'b_2aeeb8;
                                                            } else {
                                                                c.cycles += 2;
                                                                let t = true;
                                                                c.g[V0][0] = c
                                                                    .lw((c.g[S0][0] as u32)
                                                                        .wrapping_add(0x6c));
                                                                if t {
                                                                    break 'b_2aef3c;
                                                                } else {
                                                                    break 'b_2aee70;
                                                                }
                                                            }
                                                        }
                                                    }
                                                    c.cycles += 18;
                                                    c.g[V0][0] = c
                                                        .lw((c.g[S0][0] as u32).wrapping_add(0x6c));
                                                    c.g[V0][0] = sx((c.g[S1][0] as u32)
                                                        .wrapping_add(c.g[V0][0] as u32));
                                                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                                                    c.sw(
                                                        (c.g[V0][0] as u32).wrapping_add(0x8),
                                                        c.g[V1][0],
                                                    );
                                                    c.g[A1][0] = c
                                                        .lw((c.g[S0][0] as u32).wrapping_add(0x6c));
                                                    c.g[V1][0] = c
                                                        .lw((c.g[S0][0] as u32).wrapping_add(0x54));
                                                    c.g[A1][0] = sx((c.g[S1][0] as u32)
                                                        .wrapping_add(c.g[A1][0] as u32));
                                                    c.g[A0][0] = c
                                                        .lw((c.g[S0][0] as u32).wrapping_add(0x50));
                                                    c.g[V0][0] = c.lw(c.g[A1][0] as u32);
                                                    c.g[V1][0] = sx((c.g[V1][0] as u32)
                                                        .wrapping_add(c.g[V0][0] as u32));
                                                    c.sw(
                                                        (c.g[S0][0] as u32).wrapping_add(0x54),
                                                        c.g[V1][0],
                                                    );
                                                    c.g[V0][0] = c
                                                        .lw((c.g[SP][0] as u32).wrapping_add(0x1c));
                                                    c.sw(
                                                        (c.g[S0][0] as u32).wrapping_add(0x58),
                                                        0u64,
                                                    );
                                                    c.g[A0][0] = sx((c.g[A0][0] as u32)
                                                        .wrapping_add(c.g[V0][0] as u32));
                                                    c.sw(
                                                        (c.g[S0][0] as u32).wrapping_add(0x50),
                                                        c.g[A0][0],
                                                    );
                                                    c.g[V0][0] =
                                                        c.lw((c.g[A1][0] as u32).wrapping_add(0x4));
                                                    let t = true;
                                                    c.sw(
                                                        (c.g[S0][0] as u32).wrapping_add(0x5c),
                                                        c.g[V0][0],
                                                    );
                                                    if t {
                                                        break 'b_2aef48;
                                                    } else {
                                                        break 'b_2aeeb8;
                                                    }
                                                }
                                                'b_2aeee8: {
                                                    'b_2aeee4: {
                                                        c.cycles += 4;
                                                        c.g[V1][0] = c
                                                            .lw((c.g[SP][0] as u32)
                                                                .wrapping_add(0x18));
                                                        c.sw(c.g[S4][0] as u32, c.g[V0][0]);
                                                        let t = c.g[S4][0] != 0u64;
                                                        c.sw(c.g[S2][0] as u32, c.g[V1][0]);
                                                        if t {
                                                            break 'b_2aeee4;
                                                        } else {
                                                            c.cycles += 2;
                                                            if c.g[S2][0] != 0u64 {
                                                                c.g[V0][0] = c
                                                                    .lw((c.g[S0][0] as u32)
                                                                        .wrapping_add(0x6c));
                                                                break 'b_2aeee8;
                                                            } else {
                                                                c.cycles += 5;
                                                                c.sw(c.g[S2][0] as u32, 0u64);
                                                                c.g[V0][0] = c
                                                                    .lw((c.g[S0][0] as u32)
                                                                        .wrapping_add(0x6c));
                                                                c.g[V0][0] = sx((c.g[S1][0]
                                                                    as u32)
                                                                    .wrapping_add(
                                                                        c.g[V0][0] as u32,
                                                                    ));
                                                                c.g[V1][0] =
                                                                    c.lw(c.g[V0][0] as u32);
                                                                c.sw(c.g[S2][0] as u32, c.g[V1][0]);
                                                                break 'b_2aeee4;
                                                            }
                                                        }
                                                    }
                                                    c.cycles += 1;
                                                    c.g[V0][0] = c
                                                        .lw((c.g[S0][0] as u32).wrapping_add(0x6c));
                                                    break 'b_2aeee8;
                                                }
                                                'b_2aef28: {
                                                    c.cycles += 16;
                                                    c.g[V1][0] = c.lw(c.g[S2][0] as u32);
                                                    c.g[V0][0] = sx((c.g[S1][0] as u32)
                                                        .wrapping_add(c.g[V0][0] as u32));
                                                    c.sw(
                                                        (c.g[V0][0] as u32).wrapping_add(0x8),
                                                        c.g[V1][0],
                                                    );
                                                    c.g[A1][0] = c.lw(c.g[S2][0] as u32);
                                                    c.g[V0][0] = c
                                                        .lw((c.g[S0][0] as u32).wrapping_add(0x54));
                                                    c.g[A0][0] = c
                                                        .lw((c.g[S0][0] as u32).wrapping_add(0x50));
                                                    c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                        .wrapping_add(c.g[A1][0] as u32));
                                                    c.sw(
                                                        (c.g[S0][0] as u32).wrapping_add(0x54),
                                                        c.g[V0][0],
                                                    );
                                                    c.g[V1][0] = c
                                                        .lw((c.g[SP][0] as u32).wrapping_add(0x1c));
                                                    c.g[A0][0] = sx((c.g[A0][0] as u32)
                                                        .wrapping_add(c.g[V1][0] as u32));
                                                    c.sw(
                                                        (c.g[S0][0] as u32).wrapping_add(0x50),
                                                        c.g[A0][0],
                                                    );
                                                    c.g[V0][0] = c
                                                        .lw((c.g[SP][0] as u32).wrapping_add(0x1c));
                                                    c.g[V1][0] = c
                                                        .lw((c.g[SP][0] as u32).wrapping_add(0x18));
                                                    c.g[V0][0] = ((c.g[V0][0] as i64)
                                                        < (c.g[V1][0] as i64))
                                                        as u64;
                                                    if c.g[V0][0] != 0u64 {
                                                        c.sw(
                                                            (c.g[S0][0] as u32).wrapping_add(0x58),
                                                            0u64,
                                                        );
                                                        break 'b_2aef28;
                                                    } else {
                                                        break 'b_2aef28;
                                                    }
                                                }
                                                c.cycles += 5;
                                                c.g[V0][0] =
                                                    c.lw((c.g[S0][0] as u32).wrapping_add(0x6c));
                                                c.g[V0][0] = sx((c.g[S1][0] as u32)
                                                    .wrapping_add(c.g[V0][0] as u32));
                                                c.g[V1][0] =
                                                    c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
                                                let t = true;
                                                c.sw(
                                                    (c.g[S0][0] as u32).wrapping_add(0x5c),
                                                    c.g[V1][0],
                                                );
                                                if t {
                                                    break 'b_2aef48;
                                                } else {
                                                    break 'b_2aef3c;
                                                }
                                            }
                                            c.cycles += 3;
                                            c.g[V1][0] = 0xffffffffffffffff;
                                            c.g[V0][0] =
                                                sx((c.g[S1][0] as u32)
                                                    .wrapping_add(c.g[V0][0] as u32));
                                            c.sw((c.g[V0][0] as u32).wrapping_add(0x4), c.g[V1][0]);
                                            break 'b_2aef48;
                                        }
                                        c.cycles += 1;
                                        c.g[V0][0] = c.lb((c.g[S0][0] as u32).wrapping_add(0x66));
                                        break 'b_2aef4c;
                                    }
                                }
                                c.cycles += 4;
                                c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                                c.g[V0][0] = ((c.g[S3][0] as i64) < (c.g[V0][0] as i64)) as u64;
                                let t = c.g[V0][0] != 0u64;
                                c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0xc));
                                if t {
                                    if event_due(c) {
                                        deliver_event_here(c, 0x002aee10);
                                    }
                                    continue 'l_2aee10;
                                } else {
                                    break 'b_2aef5c;
                                }
                            }
                        }
                    }
                    c.cycles += 3;
                    c.g[RA][0] = sx(0x002aef64);
                    c.g[A0][0] = c.lw(c.g[S0][0] as u32);
                    call_ptr(c, 0x003b7f18, 0x002aef64)?;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                    break 'b_2aef68;
                }
                c.cycles += 1;
                c.sw((c.g[S0][0] as u32).wrapping_add(0x48), c.g[S4][0]);
                break 'b_2aef6c;
            }
            c.cycles += 5;
            c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), c.g[S2][0]);
            c.sw((c.g[S0][0] as u32).wrapping_add(0x60), c.g[S5][0]);
            c.g[RA][0] = sx(0x002aef7c);
            c.sb((c.g[S0][0] as u32).wrapping_add(0x65), 0u64);
            call_ptr(c, 0x003b58d8, 0x002aef7c)?;
            c.g[V0][0] = 0u64;
            break 'b_2aef80;
        }
        c.cycles += 9;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x120));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x110));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x100));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0xf0));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0xe0));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0xd0));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0xc0));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x130));
        c.pc = t;
        return Ok(());
    })
}






























/// `int SongInstance_GetPathStatusField(void)` (0x2b2550): the status word
/// the path table writes at `buf[9]` (`PATH_status`).
pub fn song_instance_get_path_status_field(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x40);
        c.g[A0][0] = 0x1100_0000;
        frame.save_ra(c, 0x30);
        c.g[A1][0] = c.g[SP][0];
        c.g[A0][0] = c.g[A0][0] | 0x1;
        call_ptr(c, PATH_STATUS, 0x002b_2568)?;
        c.g[V0][0] = Addr(frame.at(c, 0x24)).lw(c);
        frame.restore_ra(c, 0x30);
        frame.close(c);
        Ok(())
    })
}




pub(crate) const PATH_STATUS: u32 = 0x003d_11b8;


/// `s64 SongInstance_GetTimeRemaining(SongInstance* self)` (0x2b2640): the
/// request status's position word (`out + 8`) when the status is 2
/// (playing), else the phrase length from `SongInstance_GetPhraseMs`.
pub fn song_instance_get_time_remaining(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x30);
        frame.save(c, S0, 0x20);
        c.g[A1][0] = c.g[SP][0];
        frame.save_ra(c, 0x10);
        c.g[S0][0] = c.g[A0][0];
        Callee {
            addr: 0x002b_25c8,
            f: ee::s08::f_002b25c8,
        }
        .call(c, 0x002b_2658)?;
        c.g[V1][0] = Addr(sp(c)).lw(c);
        c.g[V0][0] = 2;
        let playing = c.g[V1][0] == c.g[V0][0];
        c.g[V0][0] = Addr(sp(c)).off(0x8).lw(c);
        if playing {
            c.cycles += 3;
            c.mtc1(2, 0);
            c.cvt_s_w(0, 0);
            frame.restore(c, S0, 0x20);
        } else {
            c.cycles += 4;
            c.g[A0][0] = c.g[S0][0];
            Callee {
                addr: 0x002b_26b8,
                f: ee::s08::f_002b26b8,
            }
            .call(c, 0x002b_2670)?;
            frame.restore(c, S0, 0x20);
        }
        c.cycles += 3;
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}













































// ---------------------------------------------------------------------------
// `PATH_PlatStopTrackSound` (0x2af838).



/// `D_0044F420`: the selected path map.
pub(crate) const CURRENT_MAP_OC1104: u32 = 0x0044_f420;

/// `D_0044F438`: the current tick the track start ticks are compared with.
pub(crate) const TICK_NOW_OC1104: u32 = 0x0044_f438;


/// `PATH_TrackGetBeatPos` (0x3d32b8).
pub(crate) const TRACK_BEAT_POS_OC1104: Callee = Callee {
    addr: 0x003d_32b8,
    f: ee::s14::f_003d32b8,
};






/// `int PATH_TrackGetStatus` state machine for a non-null voice (the body of
/// 0x3d0cc8 after its null check). Leaves the state in `+0x100` and in v0.
pub(crate) fn track_status_states(c: &mut Cpu, s0: u64) -> Flow {
    let voice = s0 as u32;
    c.cycles += 4;
    c.g[V0][0] = 2;
    c.g[A0][0] = Addr(voice.wrapping_add(0x4c)).lw(c);
    let two = c.g[V0][0];
    Addr(voice.wrapping_add(0x100)).sw(c, two);
    if c.g[A0][0] == 0 {
        return track_status_short(c, s0);
    }
    c.cycles += 5;
    c.g[V1][0] = 0x0045_0000;
    c.g[V0][0] = Addr(TICK_NOW_OC1104).lw(c);
    let before_start = c.g[V0][0] < c.g[A0][0];
    if before_start {
        c.g[V0][0] = 3;
    } else {
        c.cycles += 2;
        c.g[V0][0] = 4;
    }
    track_status_store_tail(c, s0)
}

/// Store the state in v0 to `+0x100`, then the load tail.
pub(crate) fn track_status_store_tail(c: &mut Cpu, s0: u64) -> Flow {
    let voice = s0 as u32;
    c.cycles += 1;
    let v = c.g[V0][0];
    Addr(voice.wrapping_add(0x100)).sw(c, v);
    track_status_load_tail(c, s0)
}

/// Return the state stored at `+0x100`.
pub(crate) fn track_status_load_tail(c: &mut Cpu, s0: u64) -> Flow {
    let voice = s0 as u32;
    c.cycles += 1;
    c.g[V0][0] = Addr(voice.wrapping_add(0x100)).lw(c);
    Ok(())
}

/// The path of the status function for a zero start tick: the voice's
/// short-path check, then the track's beat position against the map's
/// window.
pub(crate) fn track_status_short(c: &mut Cpu, s0: u64) -> Flow {
    let voice = s0 as u32;
    c.cycles += 3;
    c.g[V0][0] = Addr(voice.wrapping_add(0x36)).lh(c);
    let negative = (c.g[V0][0] as i64) < 0;
    c.g[V0][0] = 7;
    if negative {
        return track_status_load_tail(c, s0);
    }
    c.cycles += 6;
    c.g[A0][0] = s0;
    let seven = c.g[V0][0];
    Addr(voice.wrapping_add(0x100)).sw(c, seven);
    c.g[A1][0] = c.g[SP][0];
    TRACK_BEAT_POS_OC1104.call(c, 0x003d_0d28)?;
    let beat_negative = (c.g[V0][0] as i64) < 0;
    c.g[V1][0] = 0x0045_0000;
    if beat_negative {
        return track_status_load_tail(c, s0);
    }
    c.cycles += 8;
    c.g[V0][0] = Addr(voice.wrapping_add(0x24)).lw(c);
    c.g[A0][0] = Addr(CURRENT_MAP_OC1104).lw(c);
    c.g[A1][0] = Addr(sp(c).wrapping_add(0x18)).lw(c);
    c.g[V1][0] = Addr((c.g[A0][0] as u32).wrapping_add(0xc)).lw(c);
    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
    let below_window = c.g[V0][0] < c.g[A1][0];
    c.g[V0][0] = below_window as u64;
    if below_window {
        // The state stays what the call path stored (7).
        c.g[V0][0] = Addr(voice.wrapping_add(0x100)).lw(c);
        return Ok(());
    }
    c.cycles += 1;
    c.g[V0][0] = 5;
    track_status_store_tail(c, s0)
}

/// `int PATH_TrackGetStatus(PathVoice* voice)` (0x3d0cc8): the state of a
/// path voice (0 when null, 3..5 for a pending or running track, 7 when the
/// track's beat position is not yet reached, 2 when no start tick is set).
/// The state is kept at `+0x100`.
pub fn path_track_get_status(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 6;
        let frame = Frame::open(c, 0x40);
        frame.save(c, S0, 0x30);
        frame.save_ra(c, 0x20);
        c.g[S0][0] = c.g[A0][0];
        c.g[V0][0] = 1;
        if c.g[S0][0] != 0 {
            let s0 = c.g[S0][0];
            track_status_states(c, s0)?;
        }
        c.cycles += 4;
        frame.restore(c, S0, 0x30);
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
}




/// The path-map table `D_00517610` (four maps, 0x928 bytes each).
#[allow(dead_code)]
pub(crate) const MAPS: u32 = 0x0051_7610;


















/// `fd = (float)(uint32)V0` the way gcc emits it: `V1 = V0 >> 1` always, then
/// the plain convert, or (top bit set) halve with the low bit kept, convert
/// and double. `pos`/`neg` are the cycles of the two arms.
pub(crate) fn oc1109_u2f(c: &mut Cpu, fd: usize, pos: u64, neg: u64) {
    let negative = (c.g[V0][0] as i64) < 0;
    c.g[V1][0] = sx((c.g[V0][0] as u32) >> 1);
    if !negative {
        c.cycles += pos;
        c.mtc1(V0, fd);
        c.cvt_s_w(fd, fd);
    } else {
        c.cycles += neg;
        c.g[V0][0] &= 1;
        c.g[V0][0] |= c.g[V1][0];
        c.mtc1(V0, fd);
        c.cvt_s_w(fd, fd);
        c.add_s(fd, fd, fd);
    }
}

/// `int PATH_TrackGetBeatPos(Track* t, BeatPos* out)` (0x3d32b8): look up
/// the track's pattern entry, read the platform play position, compute the
/// beat index (returned) and, if `out` is non-null, fill it with beat
/// length, remaining ticks etc.
pub fn path_track_get_beat_pos(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 30;
        let frame = Frame::open(c, 0x70);
        c.g[V0][0] = 0x450000;
        frame.save(c, S1, 0x40);
        frame.save(c, S0, 0x50);
        c.g[S1][0] = c.g[A0][0];
        frame.save(c, S2, 0x30);
        c.g[S0][0] = c.g[A1][0];
        frame.save_ra(c, 0x20);
        let a = frame.at(c, 0x68);
        c.swc1(21, a);
        let a = frame.at(c, 0x60);
        c.swc1(20, a);
        let s1 = c.g[S1][0] as u32;
        let spp = sp(c);
        c.g[A0][0] = c.lw(0x450000u32.wrapping_sub(0xbe0));
        c.g[V1][0] = c.lh(s1.wrapping_add(0x36));
        let p = c.g[A0][0] as u32;
        c.g[V0][0] = c.lw(p.wrapping_add(0x38));
        c.g[V1][0] = sx((c.g[V1][0] as u32) << 1);
        c.g[A1][0] = c.lw(p.wrapping_add(0x34));
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
        c.g[A2][0] = c.lw(p.wrapping_add(0x50));
        c.g[V0][0] = c.lh(c.g[V1][0] as u32);
        c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
        c.g[S2][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[V0][0] as u32));
        let s2 = c.g[S2][0] as u32;
        c.g[V1][0] = c.lh(s2);
        c.g[V1][0] = sx((c.g[V1][0] as u32) << 3);
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A2][0] as u32));
        let v1 = c.g[V1][0] as u32;
        c.ldl(2, v1.wrapping_sub(1));
        c.ldr(2, v1.wrapping_sub(8));
        c.sdl(2, spp.wrapping_add(7));
        c.sdr(2, spp);
        // beat count (sp+4) -> f20
        c.g[V0][0] = c.lw(spp.wrapping_add(4));
        oc1109_u2f(c, 20, 4, 6);
        c.g[V0][0] = c.lw(s2.wrapping_add(4));
        // f0 = beats * subdivisions, f20 /= f0 when the time-signature bits are set
        c.cycles += 5;
        c.g[V1][0] = 0x0f00_0000;
        c.g[A0][0] = c.g[V0][0];
        c.g[V0][0] &= c.g[V1][0];
        let none = c.g[V0][0] == 0;
        c.g[V1][0] = sx((c.g[A0][0] as u32) >> 24);
        if !none {
            c.cycles += 6;
            c.g[V0][0] = sx((c.g[A0][0] as u32) >> 20);
            c.g[V1][0] &= 0xf;
            c.g[V0][0] &= 0xf;
            c.mult(0, 2, 3, 2);
            oc1109_u2f(c, 0, 4, 5);
            c.cycles += 1;
            c.div_s(20, 20, 0);
        }
        // f1 = float(sp+4)
        c.cycles += 3;
        c.g[V0][0] = c.lw(spp.wrapping_add(4));
        oc1109_u2f(c, 1, 4, 6);
        c.g[V0][0] = sx((c.g[A0][0] as u32) >> 20);
        // f0 = float((word >> 20) & 0xf)
        c.cycles += 3;
        c.g[V1][0] = c.g[V0][0] & 0xf;
        let t = (c.g[V1][0] as i64) < 0;
        c.g[V0][0] &= 1;
        if !t {
            c.cycles += 4;
            c.mtc1(V1, 0);
            c.cvt_s_w(0, 0);
        } else {
            c.cycles += 6;
            c.g[V1][0] = sx((c.g[V1][0] as u32) >> 1);
            c.g[V0][0] |= c.g[V1][0];
            c.mtc1(V0, 0);
            c.cvt_s_w(0, 0);
            c.add_s(0, 0, 0);
        }
        c.g[A0][0] = c.lw(s1.wrapping_add(0x54));
        c.cycles += 9;
        c.div_s(21, 1, 0);
        c.g[A1][0] = sx(spp.wrapping_add(0x10));
        c.g[A2][0] = sx(spp.wrapping_add(0x14));
        call_ptr(c, 0x002a_ec58, 0x003d_3424)?;
        c.g[V1][0] = c.lw(s1.wrapping_add(0x20));
        c.g[V1][0] = sx((c.g[V1][0] as u32) << 23);
        c.g[V1][0] = sx(((c.g[V1][0] as u32) as i32 >> 27) as u32);
        let t = (c.g[V1][0] as i64) <= 0;
        c.g[V0][0] = c.lw(spp.wrapping_add(0x14));
        let mut looped = false;
        if !t {
            c.cycles += 4;
            c.g[V0][0] = c.lw(s2.wrapping_add(0xc));
            c.g[V0][0] &= 2;
            let t = c.g[V0][0] == 0;
            c.g[V0][0] = c.lw(spp.wrapping_add(0x14));
            looped = !t;
        }
        if looped {
            c.cycles += 2;
            oc1109_u2f(c, 2, 4, 6);
            c.g[V0][0] = c.lw(s1.wrapping_add(0x40));
            c.cycles += 2;
            oc1109_u2f(c, 1, 4, 6);
            c.g[V0][0] = c.lw(s2.wrapping_add(4));
            c.cycles += 12;
            c.g[A0][0] = c.lw(s1.wrapping_add(0x20));
            c.g[V1][0] = sx((c.g[V0][0] as u32) >> 20);
            c.g[V0][0] = sx((c.g[V0][0] as u32) >> 24);
            c.g[V1][0] &= 0xf;
            c.g[V0][0] &= 0xf;
            c.g[A0][0] = sx((c.g[A0][0] as u32) << 23);
            c.mult(0, 2, 2, 3);
            c.g[A0][0] = sx(((c.g[A0][0] as u32) as i32 >> 27) as u32);
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(1));
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[A0][0] as u32));
            oc1109_u2f(c, 0, 4, 6);
            c.mul_s(0, 1, 0);
            c.cycles += 3;
            c.g[V0][0] = c.lw(spp.wrapping_add(4));
            c.add_s(2, 2, 0);
            oc1109_u2f(c, 1, 4, 8);
            c.sub_s(1, 1, 2);
        } else {
            c.cycles += 2;
            oc1109_u2f(c, 2, 4, 6);
            c.g[V0][0] = c.lw(spp.wrapping_add(0x10));
            c.cycles += 2;
            oc1109_u2f(c, 1, 4, 5);
        }
        c.cycles += 11;
        c.div_s(1, 1, 20);
        c.cvt_w_s(0, 1);
        c.mfc1(A3, 0);
        c.mul_s(1, 1, 20);
        c.g[V0][0] = sx((c.g[A3][0] as u32).wrapping_add(1));
        c.mtc1(V0, 0);
        c.cvt_s_w(0, 0);
        c.sub_s(3, 21, 1);
        c.mul_s(0, 0, 20);
        let out_null = c.g[S0][0] == 0;
        c.sub_s(0, 0, 1);
        if !out_null {
            c.cycles += 27;
            let s0 = c.g[S0][0] as u32;
            c.g[V1][0] = c.lbu(s2.wrapping_add(7));
            c.g[A0][0] = 0xffff_ffff_ffff_fff0;
            c.g[V0][0] = c.lw(s0);
            c.g[A1][0] = 0xffff_ffff_ffff_ff0f;
            c.g[V1][0] &= 0xf;
            c.g[A2][0] = c.lw(spp.wrapping_add(4));
            c.g[V0][0] &= c.g[A0][0];
            c.g[V0][0] |= c.g[V1][0];
            c.sw(s0, c.g[V0][0]);
            c.g[V0][0] &= c.g[A1][0];
            c.g[V1][0] = c.lbu(s2.wrapping_add(8));
            c.cvt_w_s(1, 2);
            c.swc1(1, s0.wrapping_add(0x18));
            c.sw(s0.wrapping_add(0xc), c.g[A2][0]);
            c.g[V1][0] >>= 4;
            c.cvt_w_s(1, 20);
            c.swc1(1, s0.wrapping_add(4));
            c.g[V1][0] = sx((c.g[V1][0] as u32) << 4);
            c.cvt_w_s(1, 21);
            c.swc1(1, s0.wrapping_add(8));
            c.g[V0][0] |= c.g[V1][0];
            c.sw(s0, c.g[V0][0]);
            c.cvt_w_s(1, 3);
            c.swc1(1, s0.wrapping_add(0x14));
            c.cvt_w_s(1, 0);
            c.swc1(1, s0.wrapping_add(0x10));
            c.sb(s0.wrapping_add(1), c.g[A3][0]);
        }
        c.cycles += 9;
        frame.restore(c, S0, 0x50);
        c.g[V0][0] = c.g[A3][0];
        frame.restore(c, S1, 0x40);
        frame.restore(c, S2, 0x30);
        frame.restore_ra(c, 0x20);
        let a = frame.at(c, 0x68);
        c.lwc1(21, a);
        let a = frame.at(c, 0x60);
        c.lwc1(20, a);
        frame.close(c);
        Ok(())
    })
}

/// The path data pointer (`DAT_0044f420`, loaded as `gp - 0xbe0`): its word
/// points at the path node table (+0x34, +0x38 and +0x50 are its fields).
pub(crate) const PATH_DATA_PTR: u32 = 0x0044_f420;

/// The high half of the `gp` the generated bodies keep in `s3`/`s4`.
pub(crate) const PATH_GP: u32 = 0x0045_0000;

/// `PATH_TrackGetBeatPos(track, out)` (0x3d32b8): the beat position of a track.
pub(crate) fn track_get_beat_pos() -> Callee {
    Callee {
        addr: 0x003d_32b8,
        f: ssx3_ee::s14::f_003d32b8,
    }
}

/// `PATH_QueueAppend(list, node)` (0x3d0b18).
pub(crate) fn queue_append() -> Callee {
    Callee {
        addr: 0x003d_0b18,
        f: ssx3_ee::s14::f_003d0b18,
    }
}

/// `PATHI_copyevent(event)` (0x3d2068): returns the copy in `v0`.
pub(crate) fn copy_event() -> Callee {
    Callee {
        addr: 0x003d_2068,
        f: ssx3_ee::s14::f_003d2068,
    }
}

/// `PATH_AddEventToMaps(map, event)` (0x3d1f80).
pub(crate) fn add_event_to_maps() -> Callee {
    Callee {
        addr: 0x003d_1f80,
        f: ssx3_ee::s14::f_003d1f80,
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



/// The memset-like clear the event code runs on its two 16-byte buffers
/// (`call_indirect 0x416210(buf, 0, 16)`), returning to `ret`.
pub(crate) fn clear_16(c: &mut Cpu, buf: u64, ret: u32) -> Flow {
    c.g[A0][0] = buf;
    c.g[A1][0] = 0;
    c.g[A2][0] = 0x10;
    call_ptr(c, 0x0041_6210, ret)
}

/// The event block of [`path_post_node_events`] (0x3d4134..0x3d4180): clears
/// two buffers, and, unless the track's first word is negative, asks the track
/// for its beat and queues a node; then copies the event, adds it to the maps.
pub(crate) fn post_node_events_body(c: &mut Cpu, frame: Frame) -> Flow {
    c.cycles += 18;
    c.g[V1][0] = 0x1100_0000;
    c.g[V0][0] = c.g[V0][0] << (c.g[A0][0] & 63);
    c.g[S0][0] = sx(sp(c).wrapping_add(0x10));
    c.g[V0][0] |= c.g[V1][0];
    c.g[A0][0] = c.g[S0][0];
    c.g[A1][0] = 0;
    c.g[S1][0] = c.g[V0][0] << 32;
    c.g[S1][0] = ((c.g[S1][0] as i64) >> 32) as u64;
    let buf = c.g[S0][0];
    clear_16(c, buf, 0x003d_40e0)?;
    let stack = c.g[SP][0];
    clear_16(c, stack, 0x003d_40f0)?;

    c.g[V1][0] = Addr(PATH_DATA_PTR).lw(c);
    c.g[V0][0] = Addr(c.g[V1][0] as u32).lw(c);
    let negative = (c.g[V0][0] as i64) < 0;
    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
    if !negative {
        c.cycles += 13;
        c.g[A1][0] = sx(sp(c).wrapping_add(0x20));
        c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
        c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x58)).lw(c);
        track_get_beat_pos().call(c, 0x003d_4110)?;
        c.g[V1][0] = Addr(sp(c).wrapping_add(0x38)).lw(c);
        c.g[V0][0] = 0x2;
        let kind = c.g[V0][0];
        Addr(sp(c).wrapping_add(0x9)).sb(c, kind);
        c.g[A0][0] = c.g[S0][0];
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0xa));
        let link = c.g[S1][0];
        Addr(sp(c)).sw(c, link);
        let slot = c.g[V1][0];
        Addr(sp(c).wrapping_add(0xc)).sw(c, slot);
        c.g[A1][0] = c.g[SP][0];
        queue_append().call(c, 0x003d_4134)?;
    }

    // The 19-cycle tail, reached on both paths.
    c.cycles += 19;
    c.g[V0][0] = 0x4;
    let event_list = c.g[S1][0];
    Addr(sp(c)).sw(c, event_list);
    let kind = c.g[V0][0];
    Addr(sp(c).wrapping_add(0x9)).sb(c, kind);
    c.g[V1][0] = u64::MAX;
    c.g[A1][0] = c.g[SP][0];
    c.g[A0][0] = c.g[S0][0];
    c.g[V0][0] = Addr(c.g[S2][0] as u32).lw(c);
    let node = c.g[S3][0];
    Addr(sp(c).wrapping_add(0xc)).sh(c, node);
    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 21);
    let neg = c.g[V1][0];
    Addr(sp(c).wrapping_add(0xe)).sb(c, neg);
    c.g[V0][0] &= 0x3f;
    let key = c.g[V0][0];
    Addr(sp(c).wrapping_add(0x8)).sb(c, key);
    queue_append().call(c, 0x003d_4168)?;
    c.g[A0][0] = c.g[S0][0];
    copy_event().call(c, 0x003d_4170)?;
    c.g[S0][0] = c.g[V0][0];
    c.g[A0][0] = c.g[S1][0];
    c.g[A1][0] = c.g[S0][0];
    add_event_to_maps().call(c, 0x003d_4180)?;
    let _ = frame;
    Ok(())
}

/// `PATH_PostNodeEvents(node)` (0x3d4050): posts a node's events to the track's
/// queue. Returns the event copy in `v0` (0 when the node has none).
pub fn path_post_node_events(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 19;
        let frame = Frame::open(c, 0xa0);
        frame.save(c, S4, 0x50);
        c.g[S4][0] = PATH_GP as u64;
        frame.save(c, S0, 0x90);
        frame.save(c, S2, 0x70);
        frame.save(c, S3, 0x60);
        frame.save(c, S1, 0x80);
        c.g[S3][0] = c.g[A0][0];
        frame.save_ra(c, 0x40);
        c.g[V1][0] = sx((c.g[S3][0] as u32) << 1);
        c.g[A2][0] = Addr(PATH_DATA_PTR).lw(c);
        c.g[A0][0] = Addr((c.g[A2][0] as u32).wrapping_add(0x38)).lw(c);
        c.g[A1][0] = Addr((c.g[A2][0] as u32).wrapping_add(0x34)).lw(c);
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A0][0] as u32));
        c.g[V0][0] = Addr(c.g[V1][0] as u32).lh(c);
        c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
        c.g[S2][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[V0][0] as u32));
        c.g[S0][0] = 0;
        if c.g[S2][0] != 0 {
            c.cycles += 7;
            c.g[V0][0] = Addr((c.g[S2][0] as u32).wrapping_add(0x2)).lhu(c);
            c.g[A0][0] = c.g[V0][0] & 0x1f;
            c.g[V1][0] = sx((c.g[A0][0] as u32) << 2);
            c.g[V1][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[V1][0] as u32));
            c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x58)).lw(c);
            let has_events = c.g[V0][0] != 0;
            c.g[V0][0] = 0x1;
            if has_events {
                post_node_events_body(c, frame)?;
            }
        }

        c.cycles += 9;
        c.g[V0][0] = c.g[S0][0];
        frame.restore(c, S1, 0x80);
        frame.restore(c, S0, 0x90);
        frame.restore(c, S2, 0x70);
        frame.restore(c, S3, 0x60);
        frame.restore(c, S4, 0x50);
        frame.restore_ra(c, 0x40);
        frame.close(c);
        Ok(())
    })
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





/// `int PATH_status(u32 id, PathStatus* out)` (0x3d11b8): fills `out` (12
/// words) with the playback status of path voice `id`: finds the track
/// (`PATH_FindTrack`) and its map (`PATH_FindMap(id & 0xff000000)`), asks
/// `PATH_PlatGetStatus` for the position (`off`, `len`) and then looks the
/// returned status up in the track's table (+0xfc, 0x10-byte entries with the key
/// at +0xc) to read the node format word from the path player (`0x44F420`):
/// samples per channel (`total / chans`) and per frame (`/ (chans * bytes)`)
/// and the remainders of `len` by them go to out+0x10/+0x14/+0x1c/+0x20. With the
/// debug flag (0x44F43C & 0x100) set and no table entry matching, the
/// miss is printed. Returns the status (or -8 / -18).
///
/// Resumable dispatcher: the generated body is a `match pc` loop whose back
/// edges (0x3d1218, 0x3d12e8) are resume points after an event unwinds the
/// thread, so the whole match is kept and starts at `c.pc`.
#[allow(unused_labels, unused_assignments, unused_variables, unreachable_code)]
pub fn path_status_port(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x003d11b8 => {
                    c.cycles += 14;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x80));
                    c.g[V0][0] = 0x450000;
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.g[S0][0] = c.g[A1][0];
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[S2][0] = c.g[A0][0];
                    c.g[V1][0] = c.lbu((c.g[V0][0] as u32).wrapping_sub(0xbd4));
                    c.g[S3][0] = 0xfffffffffffffff8;
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x20));
                    let t = c.g[V1][0] == 0u64;
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[RA][0]);
                    if t {
                        pc = 0x003d1210;
                        continue;
                    }
                    pc = 0x003d11f0;
                    continue;
                }
                0x003d11f0 => {
                    c.cycles += 4;
                    c.g[V1][0] = 0x450000;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_sub(0xbd0));
                    let t = c.g[V0][0] != 0u64;
                    c.g[S5][0] = c.g[V1][0];
                    if t {
                        pc = 0x003d1210;
                        continue;
                    }
                    pc = 0x003d1200;
                    continue;
                }
                0x003d1200 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x003d1208);
                    c.g[A0][0] = 0xffffffffffffffff;
                    Callee {
                        addr: 0x003d5450,
                        f: ee::s14::PATH_SelectMap,
                    }
                    .call(c, 0x003d1208)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0xffffffffffffffff;
                    if t {
                        pc = 0x003d1230;
                        continue;
                    }
                    pc = 0x003d1210;
                    continue;
                }
                0x003d1210 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = 0xffffffffffffffee;
                    if t {
                        pc = 0x003d144c;
                        continue;
                    }
                    pc = 0x003d1218;
                    continue;
                }
                0x003d1218 => {
                    c.cycles += 2;

                    if c.g[A3][0] == 0u64 {
                        pc = 0x003d1220;
                        continue;
                    }
                    pc = 0x003d1220;
                    continue;
                }
                0x003d1220 => {
                    c.cycles += 4;
                    c.divu(0, 2, 7);
                    c.g[V1][0] = c.hi[0];
                    let t = true;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x20), c.g[V1][0]);
                    if t {
                        pc = 0x003d1440;
                        continue;
                    }
                    pc = 0x003d1230;
                    continue;
                }
                0x003d1230 => {
                    c.cycles += 17;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0xc), 0u64);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x10), 0u64);
                    c.g[A0][0] = c.g[S2][0];
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x14), 0u64);
                    c.g[S4][0] = 0x450000;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x18), 0u64);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x20), 0u64);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x1c), 0u64);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x28), c.g[V0][0]);
                    c.sw(c.g[S0][0] as u32, c.g[V0][0]);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    c.g[RA][0] = sx(0x003d1268);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x24), c.g[V0][0]);
                    Callee {
                        addr: 0x003d5290,
                        f: ee::s14::PATH_FindTrack,
                    }
                    .call(c, 0x003d1268)?;
                    c.g[S1][0] = c.g[V0][0];

                    if c.g[S1][0] == 0u64 {
                        c.sw((c.g[S5][0] as u32).wrapping_sub(0xbd0), 0u64);
                        pc = 0x003d1444;
                        continue;
                    }
                    pc = 0x003d1274;
                    continue;
                }
                0x003d1274 => {
                    c.cycles += 5;
                    c.g[A0][0] = 0xffffffffff000000;
                    c.g[RA][0] = sx(0x003d1280);
                    c.g[A0][0] = c.g[S2][0] & c.g[A0][0];
                    Callee {
                        addr: 0x003d4bb0,
                        f: ee::s14::PATH_FindMap,
                    }
                    .call(c, 0x003d1280)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = c.g[SP][0];
                    if t {
                        pc = 0x003d1440;
                        continue;
                    }
                    pc = 0x003d1288;
                    continue;
                }
                0x003d1288 => {
                    c.cycles += 7;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x54));
                    c.g[A2][0] = c.g[SP][0] | 0x4;
                    c.g[RA][0] = sx(0x003d1298);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x002af2f0, 0x003d1298)?;
                    c.g[S3][0] = c.g[V0][0];
                    let t = (c.g[S3][0] as i64) < 0;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                    if t {
                        pc = 0x003d1440;
                        continue;
                    }
                    pc = 0x003d12a4;
                    continue;
                }
                0x003d12a4 => {
                    c.cycles += 11;
                    c.g[V0][0] = c.lw(c.g[SP][0] as u32);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x18), c.g[V1][0]);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.sw((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V0][0]);
                    c.g[V1][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0x36));
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x24), c.g[V1][0]);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x20));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 14);
                    c.g[V0][0] = c.g[V0][0] & 0x1f;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A2][0] = 0u64;
                    if t {
                        pc = 0x003d141c;
                        continue;
                    }
                    pc = 0x003d12d0;
                    continue;
                }
                0x003d12d0 => {
                    c.cycles += 6;
                    c.g[T1][0] = c.lw((c.g[S4][0] as u32).wrapping_sub(0xbe0));
                    c.g[T3][0] = 0xf00000;
                    c.g[T2][0] = 0u64;
                    c.g[T4][0] = 0xf000000;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xfc));
                    pc = 0x003d12e8;
                    continue;
                }
                0x003d12e8 => {
                    c.cycles += 5;
                    c.g[A0][0] = sx((c.g[A2][0] as u32) << 4);
                    c.g[A1][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0xc));

                    if c.g[V0][0] != c.g[S3][0] {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x20));
                        pc = 0x003d1404;
                        continue;
                    }
                    pc = 0x003d12fc;
                    continue;
                }
                0x003d12fc => {
                    c.cycles += 18;
                    c.g[A1][0] = c.lw(c.g[A1][0] as u32);
                    c.g[A3][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xc));
                    c.sw(c.g[S0][0] as u32, c.g[A1][0]);
                    c.g[A1][0] = sx((c.g[A1][0] as u32) << 1);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xfc));
                    c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8));
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V1][0]);
                    c.g[A0][0] = c.lw((c.g[T1][0] as u32).wrapping_add(0x38));
                    c.g[V1][0] = c.lw((c.g[T1][0] as u32).wrapping_add(0x34));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[V0][0] = c.lh(c.g[A1][0] as u32);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[T1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[V1][0] = c.lw((c.g[T1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.g[V1][0] & c.g[T3][0];
                    let t = c.g[V0][0] == 0u64;
                    c.g[T0][0] = c.g[A3][0];
                    if t {
                        pc = 0x003d13d4;
                        continue;
                    }
                    pc = 0x003d1344;
                    continue;
                }
                0x003d1344 => {
                    c.cycles += 5;
                    c.g[V0][0] = sx((c.g[V1][0] as u32) >> 20);
                    c.g[V0][0] = c.g[V0][0] & 0xf;
                    c.divu(0, 7, 2);

                    if c.g[V0][0] == c.g[T2][0] {
                        pc = 0x003d1358;
                        continue;
                    }
                    pc = 0x003d1358;
                    continue;
                }
                0x003d1358 => {
                    c.cycles += 9;
                    c.g[V1][0] = c.lo[0];
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x10), c.g[V1][0]);
                    c.g[A1][0] = c.lw((c.g[T1][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = sx((c.g[A1][0] as u32) >> 20);
                    c.g[A0][0] = c.g[A1][0] & c.g[T4][0];
                    c.g[A2][0] = c.g[V0][0] & 0xf;
                    c.divu(0, 7, 6);

                    if c.g[A2][0] == c.g[T2][0] {
                        pc = 0x003d137c;
                        continue;
                    }
                    pc = 0x003d137c;
                    continue;
                }
                0x003d137c => {
                    c.cycles += 3;
                    c.g[V1][0] = c.lo[0];
                    let t = c.g[A0][0] == 0u64;
                    c.g[T0][0] = c.g[V1][0];
                    if t {
                        pc = 0x003d13d4;
                        continue;
                    }
                    pc = 0x003d1388;
                    continue;
                }
                0x003d1388 => {
                    c.cycles += 6;
                    c.g[V0][0] = sx((c.g[A1][0] as u32) >> 24);
                    c.g[V0][0] = c.g[V0][0] & 0xf;
                    c.mult(0, 2, 2, 6);
                    c.divu(0, 7, 2);

                    if c.g[V0][0] == c.g[T2][0] {
                        pc = 0x003d13a0;
                        continue;
                    }
                    pc = 0x003d13a0;
                    continue;
                }
                0x003d13a0 => {
                    c.cycles += 11;
                    c.g[V1][0] = c.lo[0];
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x14), c.g[V1][0]);
                    c.g[V0][0] = c.lw((c.g[T1][0] as u32).wrapping_add(0x4));
                    c.g[V1][0] = sx((c.g[V0][0] as u32) >> 20);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 24);
                    c.g[V1][0] = c.g[V1][0] & 0xf;
                    c.g[V0][0] = c.g[V0][0] & 0xf;
                    c.mult(0, 2, 2, 3);
                    c.divu(0, 7, 2);

                    if c.g[V0][0] == c.g[T2][0] {
                        pc = 0x003d13cc;
                        continue;
                    }
                    pc = 0x003d13cc;
                    continue;
                }
                0x003d13cc => {
                    c.cycles += 2;
                    c.g[A0][0] = c.lo[0];
                    c.g[A3][0] = c.g[A0][0];
                    pc = 0x003d13d4;
                    continue;
                }
                0x003d13d4 => {
                    c.cycles += 2;

                    if c.g[T0][0] == 0u64 {
                        c.sw((c.g[S0][0] as u32).wrapping_add(0x1c), 0u64);
                        pc = 0x003d13f4;
                        continue;
                    }
                    pc = 0x003d13dc;
                    continue;
                }
                0x003d13dc => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x18));

                    if c.g[T0][0] == c.g[T2][0] {
                        pc = 0x003d13e8;
                        continue;
                    }
                    pc = 0x003d13e8;
                    continue;
                }
                0x003d13e8 => {
                    c.cycles += 3;
                    c.divu(0, 2, 8);
                    c.g[V1][0] = c.hi[0];
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x1c), c.g[V1][0]);
                    pc = 0x003d13f4;
                    continue;
                }
                0x003d13f4 => {
                    c.cycles += 2;

                    if c.g[A3][0] != 0u64 {
                        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x18));
                        if back_edge_unwinds(c, 0x003d1218) {
                            return Ok(());
                        }
                        pc = 0x003d1218;
                        continue;
                    }
                    pc = 0x003d13fc;
                    continue;
                }
                0x003d13fc => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x20), 0u64);
                    if t {
                        pc = 0x003d1440;
                        continue;
                    }
                    pc = 0x003d1404;
                    continue;
                }
                0x003d1404 => {
                    c.cycles += 6;
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 14);
                    c.g[V0][0] = c.g[V0][0] & 0x1f;
                    c.g[V0][0] = (c.g[A2][0] < c.g[V0][0]) as u64;

                    if c.g[V0][0] != 0u64 {
                        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xfc));
                        if back_edge_unwinds(c, 0x003d12e8) {
                            return Ok(());
                        }
                        pc = 0x003d12e8;
                        continue;
                    }
                    pc = 0x003d141c;
                    continue;
                }
                0x003d141c => {
                    c.cycles += 5;
                    c.g[V1][0] = 0x450000;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_sub(0xbc4));
                    c.g[V0][0] = c.g[V0][0] & 0x100;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = 0x490000;
                    if t {
                        pc = 0x003d1440;
                        continue;
                    }
                    pc = 0x003d1430;
                    continue;
                }
                0x003d1430 => {
                    c.cycles += 4;
                    c.g[A1][0] = sx((c.g[S1][0] as u32).wrapping_add(0xdc));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x5b10));
                    c.g[RA][0] = sx(0x003d1440);
                    c.g[A2][0] = c.g[S3][0];
                    Callee {
                        addr: 0x003d1658,
                        f: ee::s14::PATH_DebugPrintf,
                    }
                    .call(c, 0x003d1440)?;
                    pc = 0x003d1440;
                    continue;
                }
                0x003d1440 => {
                    c.cycles += 1;
                    c.sw((c.g[S5][0] as u32).wrapping_sub(0xbd0), 0u64);
                    pc = 0x003d1444;
                    continue;
                }
                0x003d1444 => {
                    c.cycles += 2;
                    c.g[V0][0] = c.g[S3][0];
                    c.sw((c.g[S4][0] as u32).wrapping_sub(0xbe0), 0u64);
                    pc = 0x003d144c;
                    continue;
                }
                0x003d144c => {
                    c.cycles += 9;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x003d11b8, 0x003d1470);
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



    pub(crate) use crate::game::fe::uitemplatemap::tests::oc777_install_fakes;
    pub(crate) use crate::game::sound::bankmanager::tests::oc762_install_fakes;


    pub(crate) use crate::game::sound::soundsys::tests::oc808_install_fakes;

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

    use crate::difftest::SP as STACK_TOP;
    use crate::difftest::SP as STACK;
    pub(crate) use crate::game::ai::ai::tests::fake_check;

    pub(crate) use crate::game::fe::feasyncfile::tests::alloc_base_setup;

    pub(crate) use crate::game::fe::feasyncfile::tests::put_str_4 as put_str;

    pub(crate) use crate::game::fe::feasyncfile::tests::SEEDS_13;

    pub(crate) use crate::game::fe::festatetrophyroom::tests::w;

    use ssx3_ee as ee;

    // PATH_PlatRefreshStatus ---------------------------------------------

    pub(crate) const MON_TABLE: u32 = 0x004d_3e98;

    pub(crate) const MON: u32 = DATA + 0x7000;

    pub(crate) const MON_SUBS: u32 = DATA + 0x7800;

    #[test]
    fn path_plat_refresh_status_matches() {
        covered(
            ssx3_ee::s08::f_002aefa8__generated,
            path_plat_refresh_status,
            120,
            &|c, seed| {
                let _r = machine(c, seed, 0x2aefa8, 1);
                c.g[A0][0] = (seed % 3 == 0) as u64; // reset
                for i in 0..24 {
                    let m = if i == (seed % 24) as u32 { MON } else { 0 };
                    c.bus.write32(MON_TABLE + 4 * i, m);
                }
                let m = MON;
                // One sub-stream on the slot's list.
                c.bus.write32(m + 0x6c, MON_SUBS);
                c.bus.write32(MON_SUBS, 0x40);
                c.bus.write32(MON_SUBS + 8, 0);
                match seed % 6 {
                    0 => c.bus.write32(m + 0x0, u32::MAX), // no stream
                    1 => {
                        // In memory, but the slot's sub index is negative.
                        c.bus.write8(m + 0x64, 1);
                        c.bus.write32(m + 0x4, u32::MAX);
                    }
                    2 => {
                        // Streaming with no sub-streams.
                        c.bus.write8(m + 0x64, 0);
                        c.bus.write8(m + 0x66, 0);
                    }
                    3 => {
                        // In memory, but its sub-stream is gone.
                        c.bus.write8(m + 0x64, 1);
                        c.bus.write32(MON_SUBS + 4, u32::MAX);
                    }
                    4 => {
                        // In memory with a live sub-stream.
                        c.bus.write8(m + 0x64, 1);
                        c.bus.write32(MON_SUBS + 4, 1);
                        c.bus.write32(m + 0x54, 0);
                        c.bus.write32(m + 0x50, 0);
                    }
                    _ => {
                        // Streaming with one live sub-stream.
                        c.bus.write8(m + 0x64, 0);
                        c.bus.write8(m + 0x66, 1);
                        c.bus.write32(MON_SUBS + 4, 1);
                    }
                }
            },
        );
    }

    /// The `gp` value the tests run with (`machine` sets it).
    pub(crate) fn difftest_gp() -> u32 {
        crate::difftest::GAME_GP
    }

    // -----------------------------------------------------------------
    // Music player.

    // ------------------------------------------------------- world triggers

    #[test]
    fn song_instance_get_request_status_matches() {
        check(
            ee::s08::f_002b25c8__generated,
            song_instance_get_request_status,
            80,
            &|c, seed| {
                let _r = machine(c, seed, 0x2b25_c8, 0);
                c.g[A0][0] = sx(DATA + 0x100);
                c.g[A1][0] = sx(DATA + 0x400);
                // The stream id the wrapper reloads from its frame (`lw(sp + 4)`):
                // negative means "no stream" to SNDSTRM_GetRequestStatus.
                c.bus.write32(STACK_TOP - 0x30 + 4, 0xffff_ffff);
                let _ = seed;
            },
        );
    }

    // ----------------------------------------------------------- bank monitor

    pub(crate) const SEEDS_4: u32 = 200;

    #[test]
    fn song_instance_get_position_ms_matches() {
        check(
            ee::s08::f_002b2600__generated,
            song_instance_get_position_ms,
            SEEDS_4,
            &|c, seed| {
                let _ = machine(c, seed, 0x2b2600, 0);
                let self_at = DATA + 0x200;
                c.g[A0][0] = self_at as u64;
                c.bus.write32(self_at, (seed % 4) as u32);
                c.bus.write32(self_at + 0x14, (seed % 6) as u32);
            },
        );
    }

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

    /// Gated slot replacements (the suite runs tests in parallel): a fake
    /// runs only while this magic is in the machine's RAM, else the generated
    /// body (the slot's default: the tests do not install the ports).
    pub(crate) const OC329_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC329_MAGIC: u32 = 0x0c32_9f01;

    // -- BankMonitor_TimerKill -------------------------------------------

    // -- SpeechSystem_OnSpchEvent ----------------------------------------

    // -- 0x2b0e28 SpeechSystem_IsInstanceReady ------------------------------

    use std::sync::atomic::AtomicUsize;

    // -- SpeechSystem_SpchEventCallback -------------------------------------

    use crate::difftest::elf_image;

    /// Gate of PATH_TrackSubmitQueue's fakes (off: the slot's previous body).
    pub(crate) const PTS_CTRL: u32 = DATA + 0x7_0000;

    pub(crate) const PTS_MAGIC: u32 = 0x3d41_a8c5;

    pub(crate) static PTS_PREV_QUEUED: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static PTS_PREV_VOLUME: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static PTS_PREV_QUEUE: AtomicUsize = AtomicUsize::new(0);

    /// A logged fake returning the sign-extended word at `result`.
    pub(crate) fn pts_fake_with(c: &mut Cpu, target: u32, result: u32) {
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, target);
        if c.pc == ra {
            c.g[V0][0] = sx(c.bus.read32(result));
        }
    }

    /// `PATH_PlatGetQueuedEntryValue(track, i)`: the value at `PTS_CTRL +
    /// 0x10 + 4 * (i & 3)`.
    pub(crate) fn pts_fake_queued(c: &mut Cpu) {
        if c.bus.read32(PTS_CTRL) != PTS_MAGIC {
            return fakes::fall_back(c, &PTS_PREV_QUEUED, ee::s08::f_002aeaa8__generated);
        }
        let i = c.g[A1][0] as u32 & 3;
        pts_fake_with(c, PTS_GET_QUEUED, PTS_CTRL + 0x10 + 4 * i);
    }

    /// `PATH_PlatGetTrackVolume(track)`: the word at `PTS_CTRL + 4`.
    pub(crate) fn pts_fake_volume(c: &mut Cpu) {
        if c.bus.read32(PTS_CTRL) != PTS_MAGIC {
            return fakes::fall_back(c, &PTS_PREV_VOLUME, ee::s08::f_002af428__generated);
        }
        pts_fake_with(c, PTS_GET_VOLUME, PTS_CTRL + 4);
    }

    /// `PATH_PlatQueue(...)`: the handle at `PTS_CTRL + 8`.
    pub(crate) fn pts_fake_queue(c: &mut Cpu) {
        if c.bus.read32(PTS_CTRL) != PTS_MAGIC {
            return fakes::fall_back(c, &PTS_PREV_QUEUE, ee::s08::f_002ae7a8__generated);
        }
        pts_fake_with(c, PTS_PLAT_QUEUE, PTS_CTRL + 8);
    }

    #[allow(unused_unsafe)]
    pub(crate) fn pts_install_fakes() {
        use std::ptr::addr_of_mut;
        unsafe {
            fakes::hook(
                addr_of_mut!(ee::s08::OVERRIDE_002AEAA8),
                pts_fake_queued,
                &PTS_PREV_QUEUED,
            );
            fakes::hook(
                addr_of_mut!(ee::s08::OVERRIDE_002AF428),
                pts_fake_volume,
                &PTS_PREV_VOLUME,
            );
            fakes::hook(
                addr_of_mut!(ee::s08::OVERRIDE_002AE7A8),
                pts_fake_queue,
                &PTS_PREV_QUEUE,
            );
        }
    }

    /// PATH_TrackSubmitQueue: no node (reset); 0-3 queued entries with
    /// negative and positive values; one-shot (idle time set or kept) and
    /// looping tracks (repeat count positive, or recomputed by the real
    /// `PATH_CalcNodeRepeatCount`); volume positive or negative (voice
    /// volume); the node index in and out of range and samples 0/-1/n; no
    /// master, the track itself as master, or another master with every
    /// sync mode, beat/bar nibbles zero or not, a pending resync early or
    /// due, the real `PATH_TrackGetBeatPos` (its voice idle), the last
    /// synced queue recent or old; queue handles negative or not and the
    /// repeat/history counters wrapping. The voice calls are gated logged
    /// fakes; one may unwind.
    #[test]
    fn path_track_submit_queue_matches() {
        const TRACK: u32 = DATA + 0x1000;
        const MASTER: u32 = DATA + 0x2000;
        const SYS: u32 = DATA + 0x3000;
        const NODES: u32 = DATA + 0x4000;
        const HIST: u32 = DATA + 0x5000;
        const IDX: u32 = DATA + 0x8000;
        const SAMPLES: u32 = DATA + 0xc000;
        /// `PATH_Plat` voice table (`0x4d3e98`): empty, so the beat
        /// position's status query returns at once.
        const VOICES: u32 = 0x004d_3e98;
        pts_install_fakes();
        covered(
            ee::s14::f_003d41a8__generated,
            path_track_submit_queue,
            300,
            &|c, seed| {
                elf_image(c);
                let mut r = machine(c, seed, 0x003d_41a8, 6);
                c.pc = 0x003d_41a8;
                c.bus.write32(PTS_CTRL, PTS_MAGIC);
                for i in 0..4 {
                    let v = match r.next_u32() % 3 {
                        0 => (-8i32) as u32,
                        _ => r.next_u32() % 100,
                    };
                    c.bus.write32(PTS_CTRL + 0x10 + 4 * i, v);
                }
                c.bus.write32(PTS_CTRL + 4, r.next_u32() % 128);
                let handle = if r.next_u32() % 4 == 0 {
                    u32::MAX
                } else {
                    r.next_u32() % 64
                };
                c.bus.write32(PTS_CTRL + 8, handle);

                let now = 100 + r.next_u32() % 1000;
                c.bus.write32(PTS_TIME, now);
                c.bus
                    .write32(PTS_LAST_SYNC, now.wrapping_sub(r.next_u32() % 700));
                c.bus.write32(PTS_PATH_SYS, SYS);
                for i in 0..4 {
                    c.bus.write32(VOICES + 4 * i, 0);
                }

                // The path system: master index -1..3 over {0, track, master, master}.
                let master = (r.next_u32() % 5) as i32 - 1;
                c.bus.write32(SYS, master as u32);
                c.bus.write32(SYS + 0x58, 0);
                c.bus.write32(SYS + 0x5c, TRACK);
                c.bus.write32(SYS + 0x60, MASTER);
                c.bus.write32(SYS + 0x64, MASTER);
                c.bus.write32(SYS + 0x34, NODES);
                c.bus.write32(SYS + 0x38, IDX);
                c.bus.write32(SYS + 0x50, SAMPLES);
                // Node indices: eight 16-byte nodes.
                for i in 0..0x1000u32 {
                    c.bus.write16(IDX + 2 * i, ((r.next_u32() % 8) * 4) as u16);
                }
                for k in 0..8u32 {
                    let n = NODES + 16 * k;
                    let sample = match r.next_u32() % 6 {
                        0 => 0,
                        1 => 0xffff,
                        _ => 1 + r.next_u32() % 8,
                    };
                    c.bus.write32(n, (r.next_u32() % 10) << 16 | sample);
                    let mut beats = r.next_u32();
                    if r.next_u32() % 3 == 0 {
                        beats &= 0xff0f_ffff;
                    }
                    if r.next_u32() % 3 == 0 {
                        beats &= 0xf0ff_ffff;
                    }
                    c.bus.write32(n + 4, beats);
                    c.bus.write32(n + 8, r.next_u32());
                    c.bus.write32(n + 0xc, r.next_u32());
                }
                for i in 0..0x18u32 {
                    let v = if r.next_u32() % 5 == 0 {
                        r.next_u32()
                    } else {
                        r.next_u32() % 2000
                    };
                    c.bus.write32(SAMPLES - 0x10 + 4 * i, v);
                }

                // The track.
                for i in 0..0x44u32 {
                    c.bus.write32(TRACK + 4 * i, r.next_u32());
                }
                let node = if seed % 8 == 0 {
                    0xffff
                } else {
                    r.next_u32() % 8
                };
                c.bus.write16(TRACK + PTS_NODE, node as u16);
                let flags = r.next_u32() & !(0x1f << 14) | (r.next_u32() % 4) << 14;
                c.bus.write32(TRACK + PTS_FLAGS, flags);
                let looping = if r.next_u32() % 3 == 0 {
                    0
                } else {
                    1 + r.next_u32() % 255
                };
                c.bus.write8(TRACK + PTS_LOOPING, looping as u8);
                if r.next_u32() % 2 == 0 {
                    c.bus.write32(TRACK + PTS_IDLE_SINCE, 0);
                }
                c.bus.write32(TRACK + PTS_PLAT_TRACK, r.next_u32() % 4);
                c.bus.write32(TRACK + PTS_HISTORY, HIST);
                let resync = match r.next_u32() % 3 {
                    0 => 0,
                    1 => now + 5 + r.next_u32() % 100,
                    _ => r.next_u32() % (now + 5),
                };
                c.bus.write32(TRACK + PTS_RESYNC, resync);

                // The master track.
                for i in 0..0x44u32 {
                    c.bus.write32(MASTER + 4 * i, r.next_u32());
                }
                c.bus.write16(MASTER + PTS_NODE, (r.next_u32() % 8) as u16);
                c.bus.write32(MASTER + PTS_PLAT_TRACK, r.next_u32() % 4);
                if r.next_u32() % 4 == 0 {
                    c.bus.write32(MASTER + PTS_NEXT_NODE, 0);
                }

                c.g[A0][0] = sx(TRACK);
            },
        );
    }

    /// PATH_TrackQueueNode: a chain of 1-6 nodes (types 0, -1, -2, -3, -4
    /// ending in a playable one), each with one catch-all branch to the
    /// next; type-0 nodes with and without an event (flag bit 7 set or
    /// not) and the time flag, a node callback (fake) or none, repeat
    /// nodes on the voice's current node or another; real RemapNode
    /// (negative track, or a node with no remap table), SelectBranch,
    /// QueueAppend, copyevent, memset and AddEventToMaps (no maps).
    #[test]
    fn path_track_queue_node_matches() {
        const STATE: u32 = DATA + 0x2000;
        const EVENTS: u32 = DATA + 0x4000;
        const NODES: u32 = DATA + 0x5000;
        const INDEX: u32 = DATA + 0x6000;
        const BRANCHES: u32 = DATA + 0x6800;
        const VOICES: u32 = DATA + 0x7000;
        check(
            ee::s14::f_003d3900__generated,
            path_track_queue_node,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x3d_3900, 3);
                c.pc = 0x003d_3900;
                c.bus.write32(PATH_STATE_PTR, STATE);
                for off in (0..0xa00).step_by(4) {
                    c.bus.write32(STATE + off, 0);
                }
                c.bus.write32(STATE + PATH_NODES, NODES);
                c.bus.write32(STATE + PATH_NODE_INDEX, INDEX);
                c.bus.write32(STATE + PATH_BRANCH_INDEX, BRANCHES);
                c.bus.write32(STATE + PATH_EVENT_TABLE, EVENTS);
                for v in 0..4 {
                    let voice = VOICES + 0x40 * v;
                    c.bus.write32(STATE + PATH_VOICES + 4 * v, voice);
                    c.bus.write32(voice + PATH_VOICE_FLAGS, r.next_u32());
                    c.bus
                        .write16(voice + PATH_VOICE_NODE, (r.next_u32() % 4) as u16);
                }
                for i in 0..32 {
                    c.bus.write32(EVENTS + 4 * i, r.next_u32());
                }
                for i in 0..8 {
                    c.bus.write16(BRANCHES + 2 * i, (r.next_u32() % 8) as u16);
                }
                c.bus.write32(PATH_TRACK_TIME, r.next_u32() % 100_000);
                let callback = if seed % 3 == 0 { 0 } else { FAKE };
                c.bus.write32(PATH_NODE_CALLBACK, callback);
                c.bus.write32(PATH_NODE_CALLBACK_ARG, r.next_u32());
                let last = seed % 6;
                for k in 0..8u32 {
                    c.bus.write16(INDEX + 2 * k, (k * 8) as u16);
                    let node = NODES + 0x20 * k;
                    let ty: u16 = if k >= last {
                        1 + (r.next_u32() % 5) as u16
                    } else {
                        match r.next_u32() % 5 {
                            0 | 1 => 0,
                            2 => 0xffff,
                            3 => 0xfffe,
                            _ => {
                                if r.next_u32() % 2 == 0 {
                                    0xfffd
                                } else {
                                    0xfffc
                                }
                            }
                        }
                    };
                    c.bus.write16(node, ty);
                    let h2 = (r.next_u32() as u16 & 0xffe0) | (r.next_u32() % 4) as u16;
                    c.bus.write16(node + 2, h2);
                    let timed = if r.next_u32() % 2 == 0 {
                        0x20000
                    } else {
                        (r.next_u32() % 8) << 17
                    };
                    // One branch (count in bits 12..16); remap byte 0.
                    c.bus
                        .write32(node + 4, timed | 1 << 12 | (r.next_u32() & 0xfff0_0f00));
                    let event = if r.next_u32() % 2 == 0 {
                        0
                    } else {
                        r.next_u32() % 32
                    };
                    c.bus
                        .write32(node + 8, (r.next_u32() & !0x7c00) | event << 10);
                    c.bus.write32(node + 0xc, (r.next_u32() % 8) << 2);
                    // Catch-all branch to the next node.
                    c.bus.write8(node + 0x10, 0x80);
                    c.bus.write8(node + 0x11, 0x7f);
                    c.bus.write16(node + 0x12, (k + 1) as u16);
                }
                c.g[A0][0] = if seed % 2 == 0 {
                    u64::MAX
                } else {
                    (r.next_u32() % 4) as u64
                };
                c.g[A1][0] = 0;
                c.g[A2][0] = (r.next_u32() % 128) as u64;
            },
        );
    }

    /// PATH_TrackAdvance: an aligned or unaligned voice whose current node
    /// is none (-1) or 0-3; repeat counts off, below or within the node's
    /// rows * columns; SelectBranch to a node or to none (no branches);
    /// the target owned by another voice (PostNodeEvents) or, for "none",
    /// by the voice itself / nobody / another voice; real callees (the
    /// queue-node walk over playable nodes, SubmitQueue on its short path).
    /// Not reached: a failed submit (needs SubmitQueue's long path).
    #[test]
    fn path_track_advance_matches() {
        const STATE: u32 = DATA + 0x2000;
        const NODES: u32 = DATA + 0x5000;
        const INDEX: u32 = DATA + 0x6000;
        const VOICES: u32 = DATA + 0x7000;
        check(
            ee::s14::f_003d3d20__generated,
            path_track_advance,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x3d_3d20, 0);
                c.pc = 0x003d_3d20;
                c.bus.write32(PATH_STATE_PTR, STATE);
                for off in (0..0xa00).step_by(4) {
                    c.bus.write32(STATE + off, 0);
                }
                c.bus.write32(STATE, u32::MAX); // no current voice
                c.bus.write32(STATE + PATH_NODES, NODES);
                c.bus.write32(STATE + PATH_NODE_INDEX, INDEX);
                c.bus.write32(STATE + PATH_EVENT_WRITE, r.next_u32());
                let voice = VOICES + 4 * (seed / 2 % 2);
                let voices = [voice, VOICES + 0x200, VOICES + 0x400, 0];
                for (i, &v) in voices.iter().enumerate() {
                    c.bus.write32(STATE + PATH_VOICES + 4 * i as u32, v);
                }
                for off in (0..0x600).step_by(4) {
                    c.bus.write32(VOICES + off, r.next_u32());
                }
                let cur: u16 = if seed % 5 == 0 {
                    0xffff
                } else {
                    (r.next_u32() % 4) as u16
                };
                c.bus.write16(voice + PATH_VOICE_CUR_NODE, cur);
                let n = [0u32, 0x1f, 1, 2, 4, 9][(seed / 3 % 6) as usize];
                let flags = c.bus.read32(voice + PATH_VOICE_FLAGS) & !0x1f0 | n << 4;
                c.bus.write32(voice + PATH_VOICE_FLAGS, flags);
                let chord = if r.next_u32() % 2 == 0 {
                    0
                } else {
                    1 + r.next_u32() % 255
                };
                c.bus.write8(voice + PATH_VOICE_CHORD, chord as u8);
                c.bus
                    .write8(voice + PATH_VOICE_VEL, (r.next_u32() % 128) as u8);
                for k in 0..9u32 {
                    c.bus.write16(INDEX + 2 * k, (k * 8) as u16);
                    let node = NODES + 0x20 * k;
                    c.bus.write16(node, 1 + (r.next_u32() % 4) as u16);
                    let slot = if k < 8 {
                        1 + r.next_u32() % 2
                    } else {
                        [0, 1, 3][(seed % 3) as usize]
                    };
                    c.bus
                        .write16(node + 2, (r.next_u32() as u16 & 0xffe0) | slot as u16);
                    let branches = if r.next_u32() % 4 == 0 { 0 } else { 1 };
                    c.bus.write32(
                        node + 4,
                        (r.next_u32() & 0x0ff0_0000)
                            | branches << 12
                            | (r.next_u32() & 0xf000_0f00),
                    );
                    c.bus.write32(node + 8, r.next_u32());
                    c.bus.write32(node + 0xc, r.next_u32());
                    c.bus.write8(node + 0x10, 0x80);
                    c.bus.write8(node + 0x11, 0x7f);
                    c.bus.write16(node + 0x12, (r.next_u32() % 8) as u16);
                }
                // node -1 is node 8
                c.bus.write16(INDEX - 2, 8 * 8);
                c.g[A0][0] = 0;
            },
        );
    }

    pub(crate) use crate::game::fe::fememcard::tests::oc709_install_fakes;

    pub(crate) use crate::game::fe::fememcard::tests::OC709_CTRL;
    pub(crate) use crate::game::fe::fememcard::tests::OC709_MAGIC;
    pub(crate) use crate::game::fe::fememcard::tests::OC709_RES;

    pub(crate) const OC709_NAME: u32 = DATA + 0x0020_7000;

    pub(crate) const OC709_FILE: u32 = DATA + 0x0020_8000;

    #[test]
    fn speech_bank_load_matches() {
        oc709_install_fakes();
        check(
            ee::s08::f_002af960__generated,
            speech_bank_load,
            300,
            &|c, seed| {
                let mut r = Rng(0x002a_f960 ^ seed as u64);
                scramble(c, &mut r);
                let _ = fakes::machine(c, seed, 0x002a_f960, 0);
                c.pc = 0x002a_f960;
                c.bus.write32(OC709_CTRL, OC709_MAGIC);
                let name: &[u8] = if seed % 2 == 0 {
                    b"data\\bank.snd\0"
                } else {
                    b"bank.snd\0"
                };
                for (i, byte) in name.iter().enumerate() {
                    c.bus.write8(OC709_NAME + i as u32, *byte);
                }
                c.g[A0][0] = sx(OC709_NAME);
                c.g[A2][0] = if seed % 3 == 1 { sx(OC709_FILE) } else { 0 };
                let exists = (seed % 3 != 0) as u32;
                for i in 0..4 {
                    c.bus.write32(OC709_RES + 4 * i, exists);
                }
            },
        );
    }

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




    /// The word that arms oc789's callee fakes in a machine's RAM.
    pub(crate) const OC789_CTRL: u32 = DATA + 0x30_0000;

    pub(crate) const OC789_MAGIC: u32 = 0x0789_f4ce;

    /// Per-callee queues of forced results (`+0` next index, `+4..` values).
    pub(crate) const OC789_QUEUE: u32 = DATA + 0x31_0000;

    /// Arm the gated fakes in this machine.
    pub(crate) fn oc789_arm(c: &mut Cpu) {
        c.bus.write32(OC789_CTRL, OC789_MAGIC);
    }



    /// The fake callee: logs the call like `fakes::fake_call`, then returns the
    /// next queued result of its address unless it unwound.
    pub(crate) fn oc789_fake_call(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let q = OC789_QUEUE + (addr & 0xfff) * 0x40;
        let k = c.bus.read32(q);
        let word = if k < 8 {
            c.bus.read32(q + 4 + 4 * k)
        } else {
            0
        };
        c.bus.write32(q, k + 1);
        fakes::fake_call(c, addr);
        if c.pc == ra && word != 0 {
            c.g[V0][0] = sx(word.wrapping_sub(3));
        }
    }

    macro_rules! oc789_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC789_CTRL) != OC789_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc789_fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc789_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc789_fakes!(
        (
            oc789_fk_28b180,
            OC789_PREV_28B180,
            ee::s07::OVERRIDE_0028B180,
            ee::s07::f_0028b180__generated,
            0x0028_b180
        ),
        (
            oc789_fk_416210,
            OC789_PREV_416210,
            ee::s15::OVERRIDE_00416210,
            ee::s15::f_00416210__generated,
            0x0041_6210
        ),
        (
            oc789_fk_2ae230,
            OC789_PREV_2AE230,
            ee::s08::OVERRIDE_002AE230,
            ee::s08::f_002ae230__generated,
            0x002a_e230
        ),
        (
            oc789_fk_2ae1f0,
            OC789_PREV_2AE1F0,
            ee::s08::OVERRIDE_002AE1F0,
            ee::s08::f_002ae1f0__generated,
            0x002a_e1f0
        ),
        (
            oc789_fk_2ae188,
            OC789_PREV_2AE188,
            ee::s08::OVERRIDE_002AE188,
            ee::s08::f_002ae188__generated,
            0x002a_e188
        ),
        (
            oc789_fk_29f160,
            OC789_PREV_29F160,
            ee::s08::OVERRIDE_0029F160,
            ee::s08::f_0029f160__generated,
            0x0029_f160
        ),
        (
            oc789_fk_288ae0,
            OC789_PREV_288AE0,
            ee::s07::OVERRIDE_00288AE0,
            ee::s07::f_00288ae0__generated,
            0x0028_8ae0
        ),
        (
            oc789_fk_2b1458,
            OC789_PREV_2B1458,
            ee::s08::OVERRIDE_002B1458,
            ee::s08::f_002b1458__generated,
            0x002b_1458
        ),
        (
            oc789_fk_3d8008,
            OC789_PREV_3D8008,
            ee::s14::OVERRIDE_003D8008,
            ee::s14::f_003d8008__generated,
            0x003d_8008
        ),
        (
            oc789_fk_3e18c8,
            OC789_PREV_3E18C8,
            ee::s14::OVERRIDE_003E18C8,
            ee::s14::f_003e18c8__generated,
            0x003e_18c8
        ),
        (
            oc789_fk_231cd0,
            OC789_PREV_231CD0,
            ee::s06::OVERRIDE_00231CD0,
            ee::s06::f_00231cd0__generated,
            0x0023_1cd0
        ),
        (
            oc789_fk_2523a8,
            OC789_PREV_2523A8,
            ee::s06::OVERRIDE_002523A8,
            ee::s06::f_002523a8__generated,
            0x0025_23a8
        ),
        (
            oc789_fk_15d698,
            OC789_PREV_15D698,
            ee::s01::OVERRIDE_0015D698,
            ee::s01::f_0015d698__generated,
            0x0015_d698
        ),
        (
            oc789_fk_15d700,
            OC789_PREV_15D700,
            ee::s01::OVERRIDE_0015D700,
            ee::s01::f_0015d700__generated,
            0x0015_d700
        ),
        (
            oc789_fk_1a03c0,
            OC789_PREV_1A03C0,
            ee::s03::OVERRIDE_001A03C0,
            ee::s03::f_001a03c0__generated,
            0x001a_03c0
        ),
        (
            oc789_fk_19cdf0,
            OC789_PREV_19CDF0,
            ee::s03::OVERRIDE_0019CDF0,
            ee::s03::f_0019cdf0__generated,
            0x0019_cdf0
        ),
        (
            oc789_fk_317d70,
            OC789_PREV_317D70,
            ee::s10::OVERRIDE_00317D70,
            ee::s10::f_00317d70__generated,
            0x0031_7d70
        ),
        (
            oc789_fk_397b08,
            OC789_PREV_397B08,
            ee::s13::OVERRIDE_00397B08,
            ee::s13::f_00397b08__generated,
            0x0039_7b08
        ),
        (
            oc789_fk_3b3900,
            OC789_PREV_3B3900,
            ee::s13::OVERRIDE_003B3900,
            ee::s13::f_003b3900__generated,
            0x003b_3900
        ),
    );









    use crate::difftest::fresh;
    use crate::difftest::run_generated;
    pub(crate) use crate::game::sound::soundsys::tests::OC808_CTRL;
    pub(crate) use crate::game::sound::soundsys::tests::OC808_MAGIC;
    pub(crate) use crate::game::sound::soundsys::tests::OC808_OBJ;
    pub(crate) use crate::game::sound::soundsys::tests::OC808_QUEUE;
    use std::collections::BTreeSet;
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

    /// Gate word of the oc812 fakes: they act only on machines that hold the magic here.
    pub(crate) const OC812_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC812_MAGIC: u32 = 0x0c81_2a5a;

    /// Forced results of the fakes: one word per callee at `OC812_FORCE + (addr & 0xffffc)`.
    pub(crate) const OC812_FORCE: u32 = DATA + 0x30_0000;

    /// Bytes the `sprintf` fake writes at its destination (the track's name buffer).
    pub(crate) const OC812_TPL: u32 = DATA + 0x20_1000;

    /// The four path maps (players), 0x928 bytes each.
    pub(crate) const OC812_MAPS: u32 = 0x0051_7610;

    pub(crate) const OC812_MAP_SIZE: u32 = 0x928;


    pub(crate) const OC812_CUR: u32 = 0x0044_f420;


    pub(crate) const OC812_TIME: u32 = 0x0044_f438;

    pub(crate) const OC812_FLAGS: u32 = 0x0044_f43c;

    /// The 24 shared track structures (0x200 bytes each) the map slots point at.
    pub(crate) const OC812_TRACKS: u32 = DATA + 0x1_0000;

    /// Path data header (events, node table), event index tables, a node record.
    pub(crate) const OC812_HDR: u32 = DATA + 0x2000;

    pub(crate) const OC812_IDXA: u32 = DATA + 0x4000;

    pub(crate) const OC812_IDXB: u32 = DATA + 0x4800;

    pub(crate) const OC812_NODE: u32 = DATA + 0x5000;

    pub(crate) fn oc812_mail(addr: u32) -> u32 {
        OC812_FORCE + (addr & 0xf_fffc)
    }

    /// Make the fake for `addr` return `v` (sign-extended) in `v0`.
    pub(crate) fn oc812_force(c: &mut Cpu, addr: u32, v: i32) {
        c.bus.write32(oc812_mail(addr), (v as u32) ^ 0x8000_0000);
    }

    /// The fake callee: logs the call like `fakes::fake_call`, then returns the forced result of
    /// its mailbox (0 = the fake's pointer) unless it unwound. The `sprintf` fake first writes
    /// the template bytes into its destination.
    pub(crate) fn oc812_fake_call(c: &mut Cpu, addr: u32) {
        let a0 = c.g[A0][0] as u32;
        let ra = c.g[RA][0] as u32;
        let mail = c.bus.read32(oc812_mail(addr));
        if addr == 0x0041_7828 {
            for i in 0..0x20u32 {
                let b = c.bus.read8(OC812_TPL + i);
                c.bus.write8(a0.wrapping_add(i), b);
            }
        }
        fakes::fake_call(c, addr);
        if c.pc == ra && mail != 0 {
            c.g[V0][0] = (mail ^ 0x8000_0000) as i32 as i64 as u64;
        }
    }

    macro_rules! oc812_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC812_CTRL) != OC812_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc812_fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc812_install_fakes() {
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc812_fakes!(
        (
            oc812_fake_2af370,
            OC812_PREV_2AF370,
            ee::s08::OVERRIDE_002AF370,
            ee::s08::f_002af370__generated,
            0x002a_f370
        ),
        (
            oc812_fake_2ae048,
            OC812_PREV_2AE048,
            ee::s08::OVERRIDE_002AE048,
            ee::s08::f_002ae048__generated,
            0x002a_e048
        ),
        (
            oc812_fake_2ae100,
            OC812_PREV_2AE100,
            ee::s08::OVERRIDE_002AE100,
            ee::s08::f_002ae100__generated,
            0x002a_e100
        ),
        (
            oc812_fake_2ae4c0,
            OC812_PREV_2AE4C0,
            ee::s08::OVERRIDE_002AE4C0,
            ee::s08::f_002ae4c0__generated,
            0x002a_e4c0
        ),
        (
            oc812_fake_2ae690,
            OC812_PREV_2AE690,
            ee::s08::OVERRIDE_002AE690,
            ee::s08::f_002ae690__generated,
            0x002a_e690
        ),
        (
            oc812_fake_2aec28,
            OC812_PREV_2AEC28,
            ee::s08::OVERRIDE_002AEC28,
            ee::s08::f_002aec28__generated,
            0x002a_ec28
        ),
        (
            oc812_fake_2af428,
            OC812_PREV_2AF428,
            ee::s08::OVERRIDE_002AF428,
            ee::s08::f_002af428__generated,
            0x002a_f428
        ),
        (
            oc812_fake_2af4b0,
            OC812_PREV_2AF4B0,
            ee::s08::OVERRIDE_002AF4B0,
            ee::s08::f_002af4b0__generated,
            0x002a_f4b0
        ),
        (
            oc812_fake_2af580,
            OC812_PREV_2AF580,
            ee::s08::OVERRIDE_002AF580,
            ee::s08::f_002af580__generated,
            0x002a_f580
        ),
        (
            oc812_fake_2af7a0,
            OC812_PREV_2AF7A0,
            ee::s08::OVERRIDE_002AF7A0,
            ee::s08::f_002af7a0__generated,
            0x002a_f7a0
        ),
        (
            oc812_fake_3b58a0,
            OC812_PREV_3B58A0,
            ee::s13::OVERRIDE_003B58A0,
            ee::s13::f_003b58a0__generated,
            0x003b_58a0
        ),
        (
            oc812_fake_3d3900,
            OC812_PREV_3D3900,
            ee::s14::OVERRIDE_003D3900,
            ee::s14::f_003d3900__generated,
            0x003d_3900
        ),
        (
            oc812_fake_3d41a8,
            OC812_PREV_3D41A8,
            ee::s14::OVERRIDE_003D41A8,
            ee::s14::f_003d41a8__generated,
            0x003d_41a8
        ),
        (
            oc812_fake_3d62c8,
            OC812_PREV_3D62C8,
            ee::s14::OVERRIDE_003D62C8,
            ee::s14::f_003d62c8__generated,
            0x003d_62c8
        ),
        (
            oc812_fake_417828,
            OC812_PREV_417828,
            ee::s15::OVERRIDE_00417828,
            ee::s15::f_00417828__generated,
            0x0041_7828
        ),
    );

    /// Distinct total cycle counts of the generated body over the seeds (one per path taken).
    pub(crate) fn oc812_paths(
        generated: fn(&mut Cpu),
        seeds: u32,
        setup: &dyn Fn(&mut Cpu, u32),
    ) -> usize {
        let mut seen = BTreeSet::new();
        for seed in 0..seeds {
            let mut c = fresh();
            setup(&mut c, seed);
            let before = c.cycles;
            run_generated(&mut c, generated);
            seen.insert(c.cycles - before);
        }
        seen.len()
    }

    pub(crate) fn oc812_pick(r: &mut Rng, xs: &[u32]) -> u32 {
        xs[(r.next_u32() as usize) % xs.len()]
    }


    /// Random maps and tracks: pending lists empty (count 0..11), the 24 track slots of each map
    /// present one in `slot_one_in` (0 = none) and pointing at the shared track structures.
    pub(crate) fn oc812_world(c: &mut Cpu, r: &mut Rng, slot_one_in: u32) {
        for j in 0..24u32 {
            fill(c, r, OC812_TRACKS + 0x200 * j, 0x80);
        }
        for m in 0..4u32 {
            let map = OC812_MAPS + OC812_MAP_SIZE * m;
            fill(c, r, map, OC812_MAP_SIZE / 4);
            for k in 0..16u32 {
                c.bus.write32(map + 0xdc + 4 * k, 0);
            }
            c.bus.write32(map + 0x91c, r.next_u32() % 12);
            for j in 0..24u32 {
                let present = slot_one_in != 0 && r.next_u32() % slot_one_in == 0;
                let v = if present { OC812_TRACKS + 0x200 * j } else { 0 };
                c.bus.write32(map + 0x58 + 4 * j, v);
            }
        }
    }




    pub(crate) fn execute_action_setup(c: &mut Cpu, seed: u32) {
        oc812_install_fakes();
        let mut r = machine(c, seed, 0xfc30, 8);
        c.pc = 0x003c_fc30;
        c.bus.write32(OC812_CTRL, OC812_MAGIC);
        oc812_world(c, &mut r, 2);
        let ev = DATA + 0x1000;
        fill(c, &mut r, ev, 0x100);
        fill(c, &mut r, OC812_HDR, 0x440);
        for i in 0..0x300u32 {
            let a = (r.next_u32() & 0x3ff) as u16;
            let b = (r.next_u32() & 0x3ff) as u16;
            c.bus.write16(OC812_IDXA + 2 * i, a);
            c.bus.write16(OC812_IDXB + 2 * i, b);
        }
        fill(c, &mut r, OC812_NODE, 0x80);
        let count = (r.next_u32() % 10) as u16;
        c.bus.write16(OC812_HDR + 0x12, count);
        for j in 0..24u32 {
            let t = OC812_TRACKS + 0x200 * j;
            let node = if r.next_u32() % 4 == 0 { 0 } else { OC812_NODE };
            c.bus.write32(t + 0x30, node);
            c.bus.write16(t + 0x36, (r.next_u32() % 40) as u16);
            c.bus.write32(t + 0x54, r.next_u32() % 6);
            c.bus.write8(t + 0x2f, (r.next_u32() % 2) as u8);
            c.bus.write32(t + 0x4c, r.next_u32() % 2);
        }
        let tops = [0xffu32, 0xff, 0x11, 0x33, 0x0f, 0xf0, 0x01];
        for m in 0..4u32 {
            let map = OC812_MAPS + OC812_MAP_SIZE * m;
            let top = oc812_pick(&mut r, &tops) << 24;
            c.bus.write32(map + 0x30, top);
            let h = if r.next_u32() % 5 == 0 { 0 } else { OC812_HDR };
            c.bus.write32(map + 0x34, h);
            c.bus.write32(map + 0x38, OC812_IDXA + 0x200);
            c.bus.write32(map + 0x40, OC812_IDXB + 0x200);
        }
        let g = OC812_MAPS + OC812_MAP_SIZE * (r.next_u32() % 4);
        c.bus.write32(g + 0x34, OC812_HDR);
        c.bus.write32(OC812_CUR, g);
        c.bus.write32(OC812_TIME, r.next_u32() % 100);
        let flags = oc812_pick(&mut r, &[0, 0x20]);
        c.bus.write32(OC812_FLAGS, flags);
        // The event and its action list.
        let n = 2 + r.next_u32() % 12;
        let hi = (r.next_u32() & 0xffc0) as u16;
        c.bus.write16(ev + 0xe, hi | n as u16);
        c.bus.write32(ev + 8, r.next_u32() % 100);
        let act = ev + 0x10 + 0x10 * (r.next_u32() % (n - 1));
        let top = oc812_pick(&mut r, &[0xff, 0x11, 0x33, 0x01, 0x0f]) << 24;
        let rnd = r.next_u32();
        let bits = match seed % 4 {
            0 => 1u32 << (rnd % 24),
            1 => (1u32 << (rnd % 24)) | (1u32 << ((rnd >> 8) % 24)),
            2 => 0xff_ffff,
            _ => rnd & 0xff_ffff,
        };
        c.bus.write32(act, top | bits);
        c.bus.write32(act + 4, r.next_u32());
        let opcode = r.next_u32() % 18;
        let flags = (r.next_u32() & !0xff00) | (opcode << 8);
        c.bus.write32(act + 8, flags);
        let value = match r.next_u32() % 8 {
            0 => r.next_u32(),
            1 => 5,
            2 => 6,
            3 => 0xffff_ffdf,
            4 => 0xffff_ffe0,
            5 => ((r.next_u32() % 4) << 16) | (r.next_u32() % 40),
            6 => ((r.next_u32() % 3) << 16) | (r.next_u32() % 64),
            _ => (r.next_u32() % 64) | 0x100_0000,
        };
        c.bus.write32(act + 12, value);
        let submit = [0, 3, -1, -4, -9999][(r.next_u32() % 5) as usize];
        oc812_force(c, 0x003d_41a8, submit);
        let node = (r.next_u32() % 20) as i32;
        oc812_force(c, 0x003d_3900, node);
        let aux = (r.next_u32() % 10) as i32;
        oc812_force(c, 0x002a_f4b0, aux);
        c.g[A0][0] = ev as u64;
        c.g[A1][0] = act as u64;
    }

    /// `PATH_ExecuteAction`: runs the action of an event on every track its mask names, by opcode:
    /// conditions on the play state / node / volume / aux send (setting the "met" flag and
    /// skipping the rest of the action list or the conditional block), waits, beat positions,
    /// node jumps (saving and restoring the track record on a failed submit), pausing, volume,
    /// aux send and level, variable stores, fades, event posting and event mark bits.
    #[test]
    fn path_execute_action_matches() {
        check(
            ee::s14::f_003cfc30__generated,
            path_execute_action,
            400,
            &execute_action_setup,
        );
        assert!(oc812_paths(ee::s14::f_003cfc30__generated, 400, &execute_action_setup) >= 8);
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

    pub(crate) const OC1043_TRACK_TABLE: u32 = 0x004d_3e98;

    // 0x3b6670: stream position: header rate (u16) and sample count.
    oc1043_fake!(
        oc1043_fake_pos,
        OC1043_PREV_POS,
        ee::s13::f_003b6670__generated,
        |c, a| {
            let rate = oc1043_box_r(c, 1);
            let samples = oc1043_box_r(c, 2);
            let res = oc1043_box_r(c, 0);
            c.bus.write16(a[2], rate as u16);
            c.bus.write32(a[4], samples);
            c.g[V0][0] = sx(res);
        }
    );

    // 0x3b8ad8: time remaining of a sub-stream.
    oc1043_fake!(
        oc1043_fake_time,
        OC1043_PREV_TIME,
        ee::s13::f_003b8ad8__generated,
        |c, _a| {
            let v = oc1043_box_r(c, 4);
            c.g[V0][0] = sx(v);
        }
    );

    // 0x3b86c0: sub-stream volume.
    oc1043_fake!(
        oc1043_fake_vol,
        OC1043_PREV_VOL,
        ee::s13::f_003b86c0__generated,
        |c, _a| {
            let v = oc1043_box_r(c, 5);
            c.g[V0][0] = sx(v);
        }
    );

    // 0x3b7b48: stream info: the request count, status result.
    oc1043_fake!(
        oc1043_fake_info,
        OC1043_PREV_INFO,
        ee::s13::f_003b7b48__generated,
        |c, a| {
            let count = oc1043_box_r(c, 6);
            let res = oc1043_box_r(c, 7);
            c.bus.write32(a[1], count);
            c.g[V0][0] = sx(res);
        }
    );

    // 0x3b7c40: request status (state, a, b, c), alternating between two
    // prepared answers.
    oc1043_fake!(
        oc1043_fake_req,
        OC1043_PREV_REQ,
        ee::s13::f_003b7c40__generated,
        |c, a| {
            let n = oc1043_box_r(c, 0x20);
            oc1043_box_w(c, 0x20, n + 1);
            for k in 0..4 {
                let v = oc1043_box_r(c, 8 + 4 * (n % 2) + k);
                c.bus.write32(a[1] + 4 * k, v);
            }
        }
    );

    // 0x3b7f18: stream volume.
    oc1043_fake!(
        oc1043_fake_stvol,
        OC1043_PREV_STVOL,
        ee::s13::f_003b7f18__generated,
        |c, _a| {
            let v = oc1043_box_r(c, 0x10);
            c.g[V0][0] = sx(v);
        }
    );

    pub(crate) fn oc1043_install_track_fakes() {
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003B6670),
            oc1043_fake_pos,
            &OC1043_PREV_POS,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003B8AD8),
            oc1043_fake_time,
            &OC1043_PREV_TIME,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003B86C0),
            oc1043_fake_vol,
            &OC1043_PREV_VOL,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003B7B48),
            oc1043_fake_info,
            &OC1043_PREV_INFO,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003B7C40),
            oc1043_fake_req,
            &OC1043_PREV_REQ,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003B7F18),
            oc1043_fake_stvol,
            &OC1043_PREV_STVOL,
        );
    }

    /// A monitor slot of every shape: no slot, no handle, an in-memory stream
    /// (negative sub, gone sub, live sub with positive or negative sample
    /// counts, failing position or time) and streaming ones (no subs, subs
    /// that are gone, queued, playing, parsing or dead), with out pointers
    /// that are sometimes null.
    #[test]
    fn path_plat_get_track_status_matches() {
        oc1043_install_track_fakes();
        covered(
            ee::s08::f_002aec58__generated,
            path_plat_get_track_status,
            240,
            &|c, seed| {
                let mut r = machine(c, seed, 0x2a_ec58, 3);
                c.bus.write32(OC1043_CTRL, OC1043_MAGIC);
                let idx = seed % 24;
                for i in 0..24 {
                    c.bus.write32(OC1043_TRACK_TABLE + 4 * i, 0);
                }
                let m = DATA + 0x28_0000;
                let subs = DATA + 0x28_1000;
                let kind = seed % 12;
                let streaming = kind >= 8;
                c.g[A0][0] = idx as u64;
                c.g[A1][0] = if streaming && seed % 5 == 0 {
                    0
                } else {
                    (DATA + 0x28_2000) as u64
                };
                c.g[A2][0] = if streaming && seed % 7 == 0 {
                    0
                } else {
                    (DATA + 0x28_2010) as u64
                };
                if kind != 0 {
                    c.bus.write32(OC1043_TRACK_TABLE + 4 * idx, m);
                }
                // handle, sub index
                c.bus.write32(
                    m,
                    if kind == 1 {
                        u32::MAX
                    } else {
                        1 + r.next_u32() % 100
                    },
                );
                c.bus.write32(
                    m + 0x4,
                    if kind == 2 {
                        u32::MAX
                    } else {
                        r.next_u32() % 3
                    },
                );
                c.bus.write32(m + 0x50, r.next_u32() % 1000);
                c.bus.write32(m + 0x54, r.next_u32() % 1000);
                c.bus.write32(m + 0x6c, subs);
                c.bus.write8(m + 0x64, ((2..=7).contains(&kind)) as u8);
                let count = match kind {
                    8 => 0,
                    9 | 10 => 2,
                    11 => 1 + r.next_u32() % 3,
                    _ => 0,
                };
                c.bus.write8(m + 0x66, count as u8);
                for i in 0..3u32 {
                    let s = subs + 12 * i;
                    c.bus.write32(s, 1 + r.next_u32() % 1000);
                    let id = if (kind == 3 && i == 0) || (kind == 10 && i == 0) {
                        u32::MAX
                    } else {
                        5 + i
                    };
                    c.bus.write32(s + 4, id);
                    c.bus.write32(s + 8, r.next_u32() % 100);
                }
                // fakes' answers
                oc1043_box_w(
                    c,
                    0,
                    if kind == 6 {
                        u32::MAX
                    } else {
                        r.next_u32() % 3
                    },
                );
                oc1043_box_w(c, 1, r.next_u32() % 48000 + (seed % 9 != 0) as u32);
                oc1043_box_w(
                    c,
                    2,
                    if kind == 5 {
                        0x8000_0000 | r.next_u32()
                    } else {
                        r.next_u32() % 100_000
                    },
                );
                oc1043_box_w(
                    c,
                    4,
                    if kind == 7 {
                        u32::MAX - 4
                    } else {
                        r.next_u32() % 500
                    },
                );
                oc1043_box_w(c, 5, r.next_u32());
                oc1043_box_w(c, 6, r.next_u32() % 4);
                oc1043_box_w(
                    c,
                    7,
                    if r.next_u32() % 4 == 0 {
                        u32::MAX
                    } else {
                        r.next_u32() % 3
                    },
                );
                oc1043_box_w(c, 0x10, r.next_u32());
                let states = [0u32, 1, 2, 3, u32::MAX, 5];
                for k in 0..2 {
                    oc1043_box_w(c, 8 + 4 * k, states[(r.next_u32() % 6) as usize]);
                    for j in 1..4 {
                        let v = if r.next_u32() % 4 == 0 {
                            0
                        } else {
                            r.next_u32() % 100
                        };
                        oc1043_box_w(c, 8 + 4 * k + j, v);
                    }
                }
            },
        );
    }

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






    /// Gate word of this module's fakes (own address and magic in the
    /// machine's RAM: other tests' machines run the real bodies).
    pub(crate) const OC1048_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC1048_MAGIC: u32 = 0x1048_f00d;

    /// The value the leaf fakes return (Audio_Rand, IsPlaying, PATH_status).
    pub(crate) const OC1048_MAILBOX: u32 = DATA + 0x20_0008;









    /// Leaf stand-in for the speech sentence player (`0x3d8040`): returns 0.
    pub(crate) fn oc1048_fake_player(c: &mut Cpu) {
        if c.bus.read32(OC1048_CTRL) != OC1048_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1048_fake_player),
                ee::s14::f_003d8040__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    /// Leaf stand-in for `SpeechInstance_IsPlaying` (`0x2b07c0`): returns the mailbox.
    pub(crate) fn oc1048_fake_is_playing(c: &mut Cpu) {
        if c.bus.read32(OC1048_CTRL) != OC1048_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1048_fake_is_playing),
                ee::s08::f_002b07c0__generated,
            );
        }
        c.g[V0][0] = sx(c.bus.read32(OC1048_MAILBOX));
        c.pc = c.g[RA][0] as u32;
    }

    /// Leaf stand-in for `Audio_Rand` (`0x2adf60`): returns the mailbox.
    pub(crate) fn oc1048_fake_audio_rand(c: &mut Cpu) {
        if c.bus.read32(OC1048_CTRL) != OC1048_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1048_fake_audio_rand),
                ee::s08::f_002adf60__generated,
            );
        }
        c.g[V0][0] = sx(c.bus.read32(OC1048_MAILBOX));
        c.pc = c.g[RA][0] as u32;
    }

    /// Leaf stand-in for the path table's FindTrack (`0x3d15c8`): no effect.
    pub(crate) fn oc1048_fake_find_track(c: &mut Cpu) {
        if c.bus.read32(OC1048_CTRL) != OC1048_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1048_fake_find_track),
                ee::s14::f_003d15c8__generated,
            );
        }
        c.pc = c.g[RA][0] as u32;
    }

    /// Leaf stand-in for `PATH_status` (`0x3d11b8`): writes the mailbox at buf[9].
    pub(crate) fn oc1048_fake_path_status(c: &mut Cpu) {
        if c.bus.read32(OC1048_CTRL) != OC1048_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc1048_fake_path_status),
                ee::s14::f_003d11b8__generated,
            );
        }
        let buf = c.g[A1][0] as u32;
        let word = c.bus.read32(OC1048_MAILBOX);
        c.bus.write32(buf.wrapping_add(0x24), word);
        c.pc = c.g[RA][0] as u32;
    }

    /// Puts the gated fakes in their override slots (once per process).
    pub(crate) fn oc1048_hook() {
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003D8040),
            oc1048_fake_player,
            fakes::prev_cell(oc1048_fake_player),
        );
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002B07C0),
            oc1048_fake_is_playing,
            fakes::prev_cell(oc1048_fake_is_playing),
        );
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002ADF60),
            oc1048_fake_audio_rand,
            fakes::prev_cell(oc1048_fake_audio_rand),
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003D15C8),
            oc1048_fake_find_track,
            fakes::prev_cell(oc1048_fake_find_track),
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003D11B8),
            oc1048_fake_path_status,
            fakes::prev_cell(oc1048_fake_path_status),
        );
    }

    /// Hooked fakes, scrambled registers, the gate on, the mailbox random.
    pub(crate) fn oc1048_machine(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        oc1048_hook();
        let mut r = machine(c, seed, salt, 0);
        c.bus.write32(OC1048_CTRL, OC1048_MAGIC);
        c.bus.write32(OC1048_MAILBOX, r.next_u32());
        r
    }









    #[test]
    fn song_instance_get_path_status_field_matches() {
        check(
            ee::s08::f_002b2550__generated,
            song_instance_get_path_status_field,
            200,
            &|c, seed| {
                oc1048_machine(c, seed, 0x2550);
            },
        );
    }

    /// A song instance at `DATA + 0x200` whose first word points at its
    /// playback block (`DATA + 0x300`): a beat rate (`+0x90`, a non-zero
    /// float) and the two beat-count fields (`+0x64`, `+0x68`).
    pub(crate) fn oc1049_song_setup(c: &mut Cpu, seed: u32) {
        let song = DATA + 0x200;
        let block = DATA + 0x300;
        c.g[A0][0] = sx(song);
        c.bus.write32(song, block);
        c.bus.write32(block + 0x64, 0x1000 + 0x37 * seed);
        c.bus.write32(block + 0x68, 1 + seed % 5);
        c.bus
            .write32(block + 0x90, (0.5 + (seed % 7) as f32).to_bits());
    }



    #[test]
    fn song_instance_get_time_remaining_matches() {
        check(
            ee::s08::f_002b2640__generated,
            song_instance_get_time_remaining,
            120,
            &|c, seed| {
                let _ = machine(c, seed, 0x2b_2640, 0);
                oc1049_song_setup(c, seed);
            },
        );
    }




























    use crate::difftest::fakes::machine_rt;






    /// A path voice at `DATA+0x1000` with junk around its fields, a map at
    /// `DATA+0x3000` selected as the current map, and a start tick that is
    /// zero for a third of the seeds. The voice pointer is zero for every
    /// eleventh seed (the null return).
    pub(crate) fn track_status_setup(c: &mut Cpu, seed: u32, salt: u64) {
        let mut r = machine(c, seed, salt, 0);
        let voice = DATA + 0x1000;
        let map = DATA + 0x3000;
        fill(c, &mut r, voice, 0x44);
        fill(c, &mut r, map, 0x10);
        c.bus.write32(TICK_NOW_OC1104, r.next_u32() % 0x2000);
        c.bus.write32(CURRENT_MAP_OC1104, map);
        c.bus.write32(map + 0xc, r.next_u32() % 0x400);
        c.bus.write32(
            voice + 0x4c,
            if seed % 3 == 0 {
                0
            } else {
                r.next_u32() % 0x2000
            },
        );
        c.bus.write32(voice + 0x24, r.next_u32() % 0x400);
        let h = if seed % 5 == 0 { 0x8000u32 } else { 0x0100 };
        c.bus.write8(voice + 0x36, h as u8);
        c.bus.write8(voice + 0x37, (h >> 8) as u8);
        c.g[A0][0] = if seed % 11 == 0 { 0 } else { sx(voice) };
    }

    #[test]
    fn path_track_get_status_matches() {
        check(
            ee::s14::f_003d0cc8__generated,
            path_track_get_status,
            300,
            &|c, seed| track_status_setup(c, seed, 0x3d_0cc8),
        );
    }























    /// Beat position: pattern table lookup, loop-adjusted and plain arms, null and
    /// non-null `out`.
    #[test]
    fn path_track_get_beat_pos_matches() {
        check(
            ee::s14::f_003d32b8__generated,
            path_track_get_beat_pos,
            400,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x3d32b8, 1);
                let table = DATA + 0x1000;
                c.bus.write32(0x44f420, table);
                // +0x38: u16 index table, +0x34: entries (4 bytes), +0x50: u64 table
                c.bus.write32(table + 0x38, DATA + 0x2000);
                c.bus.write32(table + 0x34, DATA + 0x2100);
                c.bus.write32(table + 0x50, DATA + 0x2200);
                c.bus.write16(DATA + 0x36, 1);
                c.bus.write16(DATA + 0x2000 + 2, 3); // index -> entry 3
                c.bus.write16(DATA + 0x2100 + 12, 2); // entry -> u64 slot 2
                let beats = match seed % 4 {
                    0 => 0,
                    1 => 7,
                    2 => 0x8000_0001,
                    _ => r.next_u32(),
                };
                c.bus.write64(
                    DATA + 0x2200 + 8,
                    (beats as u64) << 32 | r.next_u32() as u64,
                );
                let sig = [0u32, 0x0400_0000, 0x0440_0000, 0x0f10_0000, 0x0220_0000]
                    [(seed / 4 % 5) as usize];
                c.bus
                    .write32(DATA + 0x2100 + 12 + 4, sig | (r.next_u32() & 0xf0f0_00ff));
                c.bus
                    .write32(DATA + 0x2100 + 12 + 12, if seed % 3 == 0 { 0 } else { 2 });
                c.bus
                    .write32(DATA + 0x20, [0u32, 3 << 4, 1 << 8][(seed % 3) as usize]);
                let spp = c.g[ssx3_ee_rt::cpu::reg::SP as usize][0] as u32 - 0x70;
                c.bus.write32(
                    spp + 0x10,
                    if seed % 7 == 0 {
                        0x8000_0005
                    } else {
                        r.next_u32() % 90
                    },
                );
                c.bus.write32(
                    spp + 0x14,
                    if seed % 5 == 0 {
                        0x8000_0009
                    } else {
                        r.next_u32() % 90
                    },
                );
                c.bus.write32(
                    DATA + 0x40,
                    if seed % 5 == 0 {
                        0x8000_0003
                    } else {
                        r.next_u32() % 50
                    },
                );
                c.g[A0][0] = DATA as u64;
                c.g[A1][0] = if seed % 6 == 0 {
                    0
                } else {
                    (DATA + 0x3000) as u64
                };
            },
        );
    }

    /// The path node table the lookups read through [`PATH_DATA_PTR`].
    pub(crate) const PATH_TEST_TBL: u32 = DATA + 0x2000;

    /// Lays out the path table: its fields (+0x34, +0x38, +0x50), the 32
    /// record words at +0x58, and the head word (`*tbl`, sign picks a branch).
    pub(crate) fn path_test_tables(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let tbl = PATH_TEST_TBL;
        c.bus.write32(PATH_DATA_PTR, tbl);
        let base1 = if seed % 5 == 0 { 0 } else { DATA + 0x3000 };
        c.bus.write32(tbl + 0x34, base1);
        c.bus.write32(tbl + 0x38, DATA + 0x4000);
        c.bus.write32(tbl + 0x50, DATA + 0x5000);
        for i in 0..32 {
            let word = if seed % 4 == 0 { 0 } else { r.next_u32() };
            c.bus.write32(tbl + 0x58 + 4 * i, word);
        }
        let head = r.next_u32() & 0x1f;
        c.bus.write32(
            tbl,
            if seed % 2 == 0 {
                0x8000_0000 | head
            } else {
                head
            },
        );
    }



    #[test]
    fn path_post_node_events_matches() {
        check(
            ssx3_ee::s14::f_003d4050__generated,
            path_post_node_events,
            300,
            &|c, seed| {
                let mut r = machine_rt(c, seed, 0x4050, 8);
                path_test_tables(c, &mut r, seed);
                let k = seed % 8;
                c.g[A0][0] = sx(k);
                c.bus.write16(DATA + 0x4000 + 2 * k, (seed % 6) as u16);
                let base1 = if seed % 5 == 0 { 0 } else { DATA + 0x3000 };
                let info = base1.wrapping_add(4 * (seed % 6));
                c.bus.write32(info, r.next_u32());
                c.bus
                    .write16(info.wrapping_add(2), (r.next_u32() & 0x1f) as u16);
                c.bus.write32(DATA + 0x7030, 1);
                c.bus.write32(DATA + 0x7000, r.next_u32());
            },
        );
    }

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
















    /// Gate of this module's callee fakes: they answer only while this word
    /// of the fixture's RAM holds `OC1137_MAGIC` (else the previous body runs).
    pub(crate) const OC1137_CTRL: u32 = DATA + 0x0002_0000;

    pub(crate) const OC1137_MAGIC: u32 = 0x1137_0271;

    /// One seeded word per fake call (indexed by the call number).
    pub(crate) const OC1137_RESULTS: u32 = DATA + 0x0002_0100;







    macro_rules! oc1137_fake {
        ($name:ident, $prev:ident, $gen:path, $addr:expr, $set:expr) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $name(c: &mut Cpu) {
                if c.bus.read32(OC1137_CTRL) != OC1137_MAGIC {
                    return fakes::fall_back(c, &$prev, $gen);
                }
                let n = c.bus.read32(fakes::LOG_COUNT);
                let w = c.bus.read32(OC1137_RESULTS + 4 * (n % 64));
                fakes::fake_call(c, $addr);
                let set: fn(&mut Cpu, u32, u32) = $set;
                set(c, w, n);
            }
        };
    }
    #[allow(unused_imports)]
    pub(crate) use oc1137_fake;

    // `PATH_SelectMap`: zero a quarter of the time.
    oc1137_fake!(
        oc1137_fake_select_map,
        OC1137_PREV_SELECT_MAP,
        ee::s14::f_003d5450__generated,
        0x003d_5450,
        |c, w, _n| c.g[V0][0] = (w % 4 != 0) as u64
    );

    oc1137_fake!(
        oc1137_fake_aux_send_fade,
        OC1137_PREV_AUX_SEND_FADE,
        ee::s14::f_003d6360__generated,
        0x003d_6360,
        |_c, _w, _n| {}
    );

    // `PATH_PlatGetTrackVolume`: equal to the caller's target (`s0`) a third
    // of the time, else something else.
    oc1137_fake!(
        oc1137_fake_get_track_volume,
        OC1137_PREV_GET_TRACK_VOLUME,
        ee::s08::f_002af428__generated,
        0x002a_f428,
        |c, w, _n| c.g[V0][0] = if w % 3 == 0 {
            c.g[S0][0]
        } else {
            (w | 1) as u64
        }
    );

    oc1137_fake!(
        oc1137_fake_set_volume,
        OC1137_PREV_SET_VOLUME,
        ee::s08::f_002af6c0__generated,
        0x002a_f6c0,
        |_c, _w, _n| {}
    );

    oc1137_fake!(
        oc1137_fake_stop_track_sound,
        OC1137_PREV_STOP_TRACK_SOUND,
        ee::s08::f_002af838__generated,
        0x002a_f838,
        |_c, _w, _n| {}
    );

    oc1137_fake!(
        oc1137_fake_ipu_wait_busy,
        OC1137_PREV_IPU_WAIT_BUSY,
        ee::s15::f_00406e20__generated,
        0x0040_6e20,
        |_c, _w, _n| {}
    );

    oc1137_fake!(
        oc1137_fake_flush_bits,
        OC1137_PREV_FLUSH_BITS,
        ee::s15::f_004071f8__generated,
        0x0040_71f8,
        |_c, _w, _n| {}
    );

    // `libmpeg_ShowBits`: the start-code prefix (1) a third of the time, and
    // always from the 20th call on, so the byte loop ends.
    oc1137_fake!(
        oc1137_fake_show_bits,
        OC1137_PREV_SHOW_BITS,
        ee::s15::f_004070f0__generated,
        0x0040_70f0,
        |c, w, n| c.g[V0][0] = if n >= 20 || w % 3 == 0 {
            1
        } else {
            0x00ab_cdef
        }
    );

    pub(crate) fn oc1137_install_fakes() {
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003D5450),
            oc1137_fake_select_map,
            &OC1137_PREV_SELECT_MAP,
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003D6360),
            oc1137_fake_aux_send_fade,
            &OC1137_PREV_AUX_SEND_FADE,
        );
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002AF428),
            oc1137_fake_get_track_volume,
            &OC1137_PREV_GET_TRACK_VOLUME,
        );
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002AF6C0),
            oc1137_fake_set_volume,
            &OC1137_PREV_SET_VOLUME,
        );
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002AF838),
            oc1137_fake_stop_track_sound,
            &OC1137_PREV_STOP_TRACK_SOUND,
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00406E20),
            oc1137_fake_ipu_wait_busy,
            &OC1137_PREV_IPU_WAIT_BUSY,
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_004071F8),
            oc1137_fake_flush_bits,
            &OC1137_PREV_FLUSH_BITS,
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_004070F0),
            oc1137_fake_show_bits,
            &OC1137_PREV_SHOW_BITS,
        );
    }

    /// Fakes armed, seeded per-call words, `pc` at the entry.
    pub(crate) fn oc1137_setup(c: &mut Cpu, seed: u32, entry: u32, calls: u32) -> Rng {
        oc1137_install_fakes();
        let mut r = fakes::machine(c, seed, 0x1137_0000 ^ entry as u64, calls);
        c.bus.write32(OC1137_CTRL, OC1137_MAGIC);
        for k in 0..64 {
            let w = r.next_u32();
            c.bus.write32(OC1137_RESULTS + 4 * k, w);
        }
        c.pc = entry;
        r
    }







    use crate::game::ui::uitext::tests::oc1569_install_fakes;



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



    /// Gate word of this module's callee fakes (0 = fall back to the real callee).
    pub(crate) const OC1569_CTRL: u32 = DATA + 0x36_0000;

    pub(crate) const OC1569_MAGIC: u32 = 0x1569_0a01;

    /// Forced-result mailboxes, one word per callee address (`addr & 0xfffc`).
    pub(crate) const OC1569_MAIL: u32 = DATA + 0x37_0000;

    pub(crate) fn oc1569_mail(addr: u32) -> u32 {
        OC1569_MAIL + (addr & 0xfffc)
    }

    /// Second mailbox of a callee: f0 result (`Font_GetCharWidthW`) or, for
    /// `PATH_PlatGetStatus`, the `off` (+4) and `len` (+8) it writes out.
    pub(crate) fn oc1569_mail2(addr: u32) -> u32 {
        oc1569_mail(addr) + 0x1_0000
    }

    /// Force the fake for `addr` to return `v` (sign-extended; 0 forces zero).
    pub(crate) fn oc1569_force(c: &mut Cpu, addr: u32, v: u32) {
        c.bus.write32(oc1569_mail(addr), v.wrapping_add(3));
    }




    /// The globals `PATH_status` reads (`0x44F42C` flag byte, `0x44F430` busy word,
    /// `0x44F420` the path player, `0x44F43C` debug flags).
    pub(crate) const PS_ON: u32 = 0x0044_f42c;

    pub(crate) const PS_BUSY: u32 = 0x0044_f430;

    pub(crate) const PS_PLAYER: u32 = 0x0044_f420;

    pub(crate) const PS_FLAGS: u32 = 0x0044_f43c;

    pub(crate) const PS_OUT: u32 = DATA + 0x1000;

    pub(crate) const PS_TRACK: u32 = DATA + 0x2000;

    pub(crate) const PS_TABLE: u32 = DATA + 0x3000;

    pub(crate) const PS_PLAYER_BLOCK: u32 = DATA + 0x5000;

    pub(crate) const PS_HDR: u32 = DATA + 0x6000;

    pub(crate) const PS_IDX: u32 = DATA + 0x7000;

    /// `PATH_status`: not ready / busy, no track or map, a failing status call,
    /// table with and without a matching key (node formats with zero and non-zero
    /// channel/byte nibbles), the debug print, and fakes that unwind.
    #[test]
    fn path_status_matches() {
        oc1569_install_fakes();
        covered(
            ee::s14::f_003d11b8__generated,
            path_status_port,
            400,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x3d11b8, 6);
                c.pc = 0x003d_11b8;
                c.bus.write32(OC1569_CTRL, OC1569_MAGIC);
                c.g[A0][0] = (0x0100_0000 | (r.next_u32() & 0xff_ffff)) as u64;
                c.g[A1][0] = PS_OUT as u64;
                c.bus.write8(PS_ON, (seed % 9 != 0) as u8);
                c.bus.write32(PS_BUSY, (seed % 10 == 1) as u32);
                c.bus.write32(PS_PLAYER, PS_PLAYER_BLOCK);
                c.bus
                    .write32(PS_FLAGS, if seed % 2 == 0 { 0x100 } else { 0 });
                // PATH_SelectMap, FindTrack, FindMap results.
                if seed % 17 == 2 {
                    oc1569_force(c, 0x003d_5450, 0);
                }
                oc1569_force(c, 0x003d_5290, if seed % 19 == 3 { 0 } else { PS_TRACK });
                if seed % 23 == 4 {
                    oc1569_force(c, 0x003d_4bb0, 0);
                }
                // The status call: a key in 0..4, sometimes negative.
                let key = r.next_u32() % 4;
                let status = if seed % 29 == 5 { 0xffff_fffe } else { key };
                oc1569_force(c, 0x002a_f2f0, status);
                let m2 = oc1569_mail2(0x002a_f2f0);
                c.bus.write32(m2 + 4, r.next_u32() & 0xffff);
                c.bus.write32(m2 + 8, r.next_u32() & 0xffff);
                // The track: node count n (0..3), table of {a, .., key}.
                let n = r.next_u32() % 4;
                c.bus.write32(
                    PS_TRACK + 0x20,
                    (n << 14) | (r.next_u32() & 0x3fff) | (r.next_u32() & 0x1fff) << 19,
                );
                c.bus.write32(PS_TRACK + 0x54, r.next_u32());
                c.bus.write16(PS_TRACK + 0x36, r.next_u32() as u16);
                c.bus.write32(PS_TRACK + 0xfc, PS_TABLE);
                for i in 0..n {
                    let e = PS_TABLE + 0x10 * i;
                    c.bus.write32(e, r.next_u32() % 4);
                    c.bus.write32(e + 8, r.next_u32());
                    let hit = seed % 3 != 0 && i == n - 1;
                    c.bus
                        .write32(e + 0xc, if hit { key } else { r.next_u32() % 4 });
                }
                // The path player: header base +0x34, index array +0x38.
                c.bus.write32(PS_PLAYER_BLOCK + 0x34, PS_HDR);
                c.bus.write32(PS_PLAYER_BLOCK + 0x38, PS_IDX);
                for i in 0..4 {
                    c.bus.write16(PS_IDX + 2 * i, (r.next_u32() % 4) as u16);
                    let chans = if r.next_u32() % 4 == 0 {
                        0
                    } else {
                        1 + r.next_u32() % 15
                    };
                    let bytes = if r.next_u32() % 3 == 0 {
                        0
                    } else {
                        1 + r.next_u32() % 15
                    };
                    c.bus.write32(
                        PS_HDR + 4 * i + 4,
                        (bytes << 24) | (chans << 20) | (r.next_u32() & 0xf_ffff),
                    );
                }
            },
        );
    }













    // Gated stand-ins for the callees of PATH_TrackPrepare: each returns its
    // mailbox word in v0 and goes back to ra. Off the gate they run the body
    // they replaced.














}
