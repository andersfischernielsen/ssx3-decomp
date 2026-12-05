//! `src/wscript/wscriptman.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;
use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;
use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;
use crate::events::back_edge_unwinds;
use crate::events::deliver_event_here;
use crate::events::event_due;
pub(crate) use crate::game::sound::bankmonitor::p;
use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x0030_b9a0,
        w_script_man_collect_item,
        "WScriptMan_CollectItem",
    ),
    (
        0x0030_a460,
        wscript_man_focus_leave,
        "WScriptMan_FocusLeave",
    ),
];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    pub const SET_FADE_GAIN: Callee = Callee {
        addr: 0x0028_7a10,
        f: ee::s07::SSXAudioSystem_SetFadeGain,
    };

    pub const SND_BANK_UNLOAD: Callee = Callee {
        addr: 0x0028_b528,
        f: ee::s07::SndBank_Unload,
    };

    pub const BANK_MONITOR_ADD_TIMER: Callee = Callee {
        addr: 0x002a_dca0,
        f: ee::s08::BankMonitor_AddTimer,
    };

    pub const CROWD_AUDIO_INSTANCE_STOP_SOUND: Callee = Callee {
        addr: 0x002a_6848,
        f: ee::s08::CrowdAudio_InstanceStopSound,
    };

    pub const CROWD_AUDIO_INSTANCE_REMOVE_ALL_SOURCES: Callee = Callee {
        addr: 0x002a_6430,
        f: ee::s08::CrowdAudio_InstanceRemoveAllSources,
    };

    pub const BANK_MONITOR_INSTANCE_POLL_FREE: Callee = Callee {
        addr: 0x002a_bb80,
        f: ee::s08::BankMonitorInstance_PollFree,
    };

    pub const BANK_MONITOR_INSTANCE_SET_PITCH: Callee = Callee {
        addr: 0x002a_be78,
        f: ee::s08::BankMonitorInstance_SetPitch,
    };

    pub const CPS2_MEMCARD_SET_STATE: Callee = Callee {
        addr: 0x002c_48c0,
        f: ee::s08::cPS2MemCard_SetState,
    };

    pub const AVALANCHE_BAKE_NODE_HISTORY: Callee = Callee {
        addr: 0x002d_66a0,
        f: ee::s09::Avalanche_BakeNodeHistory,
    };

    pub const CROWD_MAN3D_GROUP_FREE_MESHES: Callee = Callee {
        addr: 0x0034_4800,
        f: ee::s11::CrowdMan3d_GroupFreeMeshes,
    };

    pub const CROWD_MAN3D_GROUP_CREATE_MESHES_2: Callee = Callee {
        addr: 0x0034_43a8,
        f: ee::s11::CrowdMan3d_GroupCreateMeshes,
    };

    pub const FLEX_RAIL_UPDATE_SPACE_NODE: Callee = Callee {
        addr: 0x0034_8058,
        f: ee::s11::FlexRail_UpdateSpaceNode,
    };

    pub const C_FLAG_MANAGER_GROUP_LOAD: Callee = Callee {
        addr: 0x0034_c378,
        f: ee::s11::cFlagManager_GroupLoad,
    };

    pub const FLOATING_V49: Callee = Callee {
        addr: 0x0034_f048,
        f: ee::s11::Floating_v49,
    };

    pub const MOD_OBJ_DTOR: Callee = Callee {
        addr: 0x0035_53c0,
        f: ee::s11::ModObj_dtor,
    };

    pub const MODIFIER_LIST_UNLINK: Callee = Callee {
        addr: 0x0034_5760,
        f: ee::s11::ModifierList_Unlink,
    };

    pub const RAIL_MODIFIER_LIST_UNLINK: Callee = Callee {
        addr: 0x0035_b6d0,
        f: ee::s11::RailModifier_ListUnlink,
    };

    pub const DISABLE_INTC: Callee = Callee {
        addr: 0x0042_4880,
        f: ee::s15::DisableIntc,
    };

    pub const REMOVE_INTC_HANDLER: Callee = Callee {
        addr: 0x0042_3aa0,
        f: ee::s15::RemoveIntcHandler,
    };

    pub const TEX_MAN_LOAD_TEXTURE: Callee = Callee {
        addr: 0x0036_7440,
        f: ee::s12::TexMan_LoadTexture,
    };

    pub const LIGHT_MAN_EMPTY_HOOK_A: Callee = Callee {
        addr: 0x0038_dc50,
        f: ee::s12::LightMan_EmptyHookA,
    };

    pub const UI_OBJECT_GET_STATE_DATA: Callee = Callee {
        addr: 0x0039_ff50,
        f: ee::s13::UIObject_GetStateData,
    };

    pub const UI_LIST_NODE_DTOR_BODY: Callee = Callee {
        addr: 0x003a_4868,
        f: ee::s13::UIListNode_dtorBody,
    };

    pub const CPS2_CHUNK_RESOLVE_CTOR: Callee = Callee {
        addr: 0x003a_a2f0,
        f: ee::s13::cPS2ChunkResolve_ctor,
    };

    pub const AV_PLAYER_INIT: Callee = Callee {
        addr: 0x003a_dec8,
        f: ee::s13::AV_Player_Init,
    };

    pub const FOCUS_MAN_ADD_FOCUS_BOX: Callee = Callee {
        addr: 0x0010_33b0,
        f: ee::s00::FocusMan_AddFocusBox,
    };

    pub const APP_MODULE_UPDATE_FADE: Callee = Callee {
        addr: 0x0023_1d18,
        f: ee::s06::AppModule_UpdateFade,
    };

    pub const DEBUG_MENU_MODULE_UPDATE_CURSOR_TRAIL: Callee = Callee {
        addr: 0x0017_f2d0,
        f: ee::s02::DebugMenuModule_UpdateCursorTrail,
    };

    pub const UI_OBJECT_SHOW_CLAMP_ALPHA_HALF: Callee = Callee {
        addr: 0x0019_4498,
        f: ee::s02::UIObject_ShowClampAlphaHalf,
    };

    pub const C_SETUP_MAN_SEND_QUIT: Callee = Callee {
        addr: 0x0026_5768,
        f: ee::s07::cSetupMan_SendQuit,
    };

    pub const C_FE_STATE_ONLINE_CHARACTER_SELECT_EMPTY_CHILD_HANDLER: Callee = Callee {
        addr: 0x001a_94d8,
        f: ee::s03::cFEStateOnlineCharacterSelect_EmptyChildHandler,
    };

    pub const NET_FE_STATE_ON_CHILD_EVENT: Callee = Callee {
        addr: 0x001a_97b8,
        f: ee::s03::NetFEState_OnChildEvent,
    };

    pub const UI_OBJECT_SET_USER_DATA: Callee = Callee {
        addr: 0x003a_0330,
        f: ee::s13::UIObject_SetUserData,
    };

    pub const EA_FILE_MOUNT_BIG: Callee = Callee {
        addr: 0x003d_ed50,
        f: ee::s14::EAFile_MountBig,
    };

    pub const NET_FE_STATE_CTOR: Callee = Callee {
        addr: 0x001a_8500,
        f: ee::s03::NetFEState_ctor,
    };

    pub const EA_MEM_ALLOC_NAMED: Callee = Callee {
        addr: 0x0031_7d70,
        f: ee::s10::EA_MemAllocNamed,
    };
}

/// `gp`-relative globals used here.
pub(crate) mod g {}

/// Cross-shard direct calls the generator emitted as `call_indirect(c, addr)`.
pub(crate) mod table {

    pub const IS_REPLAY_PLAYING: u32 = 0x0028_8ae0;

    pub const GET_CHANNEL_VOLUME: u32 = 0x0028_7920;

    pub const SND_BANK_REMOVE: u32 = 0x003b_6300;

    pub const SND_MIDI_RESUME: u32 = 0x003b_9dc8;

    pub const SCE_MC_FLUSH: u32 = 0x0040_ab80;

    pub const BUILTIN_DELETE: u32 = 0x0031_7e50;

    pub const BUILTIN_VEC_DELETE: u32 = 0x0031_7e98;

    pub const MEM_FREE: u32 = 0x0025_23a8;

    pub const STR_HASH: u32 = 0x0031_7670;

    pub const SERIALIZE_READ_U32: u32 = 0x002d_2510;

    pub const SERIALIZE_READ_U32_2: u32 = 0x002d_2558;

    pub const BXFILE_EXISTS: u32 = 0x0031_7f38;

    pub const STREAM_FILE_DESTROY: u32 = 0x003e_0a28;

    pub const UI_SCREEN_FIND_OBJECT: u32 = 0x0039_d860;
}

/// Addresses the generator emitted as `call_indirect` (outside the shard's
/// own direct-call set, so no readable alias is needed here).
pub(crate) mod addr {}

// ---------------------------------------------------------------- wscript list

// ---------------------------------------------------------------------------
// WScript.

// ---------------------------------------------------------------------------
// WScriptMan_HasObjScript1.

// ---------------------------------------------------------------------------
// WScript collect-set lookups (single-entry tables).

/// `void WScriptMan_StartProcess(man, process)` (0x309750): make `process` the
/// manager's current process (`+0x2a4`), call its `start` slot (0x20/0x24),
/// and restore the previous current process.
pub fn w_script_man_start_process(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 18;
        let frame = Frame::open(c, 0x30);
        frame.save(c, S0, 0x20);
        frame.save_ra(c, 0);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S1, 0x10);
        let man = c.g[S0][0] as u32;
        c.g[S1][0] = Addr(man).off(0x2a4).lw(c);
        Addr(man).off(0x2a4).sw(c, c.g[A1][0]);
        let process = c.g[A1][0] as u32;
        c.g[V0][0] = Addr(process).off(0x5c).lw(c);
        let vt = c.g[V0][0] as u32;
        c.g[A0][0] = Addr(vt).off(0x20).lh(c);
        c.g[V1][0] = Addr(vt).off(0x24).lw(c);
        let target = c.g[V1][0] as u32;
        c.g[RA][0] = sx(0x0030_9780);
        c.g[A0][0] = sx(process.wrapping_add(c.g[A0][0] as u32));
        call_ptr(c, target, 0x0030_9780)?;
        Addr(man).off(0x2a4).sw(c, c.g[S1][0]);
        frame.restore(c, S0, 0x20);
        frame.restore(c, S1, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// WScript.

/// `gp`-relative global (`lw(gp + off)` / `sw(gp + off, v)`).
#[inline(always)]
pub(crate) fn gp(c: &Cpu, off: i32) -> u32 {
    r32(c, GP).wrapping_add(off as u32)
}

// ---------------------------------------------------------------------------
// Replay.

/// `sp + off` (a frame slot).
#[inline(always)]
pub(crate) fn frame_at(c: &Cpu, off: u32) -> u32 {
    r32(c, SP).wrapping_add(off)
}

/// `lw_4` (sign-extended).
#[inline(always)]
pub(crate) fn lw_4(c: &mut Cpu, a: u32) -> u64 {
    c.lw(a)
}

/// `sw`.
#[inline(always)]
pub(crate) fn sw(c: &mut Cpu, a: u32, v: u64) {
    c.sw(a, v);
}

// ---------------------------------------------------------------------------
// WScript process manager.

/// `void WScriptMan_RequestMissionEnd(WScriptMan* self, int rider)` (0x30b758)
/// (0x30b658 is the cancel variant): stop playback, clear its saved world
/// state, reset the replay to state 10, force-reset the rider and mark the
/// mission state as cancelled (3) or ended (4).
pub fn wscript_man_request_mission(c: &mut Cpu, state: u64) {
    guest(c, |c| {
        c.cycles += 39;
        let frame = Frame::open(c, 0x20);
        c.g[V1][0] = lw_4(c, gp(c, -0x848));
        frame.save(c, S0, 0x10);
        frame.save_ra(c, 0);
        c.g[S0][0] = c.g[A0][0];
        c.g[V0][0] = lw_4(c, p(c.g[V1][0] as u32, 0x84));
        c.g[A0][0] = lw_4(c, p(c.g[V0][0] as u32, 0x34));
        call_ptr(c, 0x0026_cdf8, 0x0030_b678)?; // PlaybackMan_Stop
        c.g[V0][0] = lw_4(c, gp(c, -0x848));
        c.g[V1][0] = lw_4(c, p(c.g[V0][0] as u32, 0x84));
        c.g[A0][0] = lw_4(c, p(c.g[V1][0] as u32, 0x34));
        call_ptr(c, 0x0026_cbb0, 0x0030_b688)?; // PlaybackMan_ClearWorldStateSaved
        c.g[V0][0] = lw_4(c, gp(c, -0x848));
        c.g[V1][0] = lw_4(c, p(c.g[V0][0] as u32, 0x84));
        c.g[A0][0] = lw_4(c, p(c.g[V1][0] as u32, 0x28));
        call_ptr(c, 0x0026_f228, 0x0030_b698)?; // Replay_Reset
        c.g[V0][0] = lw_4(c, gp(c, -0x848));
        c.g[V1][0] = lw_4(c, p(c.g[V0][0] as u32, 0x84));
        c.g[A0][0] = lw_4(c, p(c.g[V1][0] as u32, 0x28));
        call_ptr(c, 0x0026_f7b8, 0x0030_b6a8)?; // Replay_AdvanceFromState10
        c.g[V0][0] = lw_4(c, gp(c, -0x848));
        c.g[V1][0] = lw_4(c, c.g[S0][0] as u32);
        c.g[A0][0] = lw_4(c, p(c.g[V0][0] as u32, 0x84));
        c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
        c.g[V0][0] = lw_4(c, p(c.g[A0][0] as u32, 0xc));
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
        c.g[A0][0] = lw_4(c, p(c.g[V0][0] as u32, 0x28));
        call_ptr(c, 0x0012_35f8, 0x0030_b6c8)?; // Rider_ForceReset
        c.g[A0][0] = lw_4(c, p(c.g[S0][0] as u32, 0x2a0));
        c.g[V0][0] = 0xffff_ffff_ffff_0000;
        c.g[V1][0] = state;
        c.g[V0][0] |= 0xffff;
        sw(c, p(c.g[S0][0] as u32, 0x2a0), c.g[V0][0]);
        sw(c, p(c.g[S0][0] as u32, 0x2ac), c.g[V1][0]);
        sw(c, p(c.g[S0][0] as u32, 0x2b0), c.g[A0][0]);
        frame.restore(c, S0, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    });
}

// ---------------------------------------------------------------------------
// `WScriptMan_CreateMission` (0x309568): allocate and construct a mission
// script, push it on the front or back process list, and return it.

// ---------------------------------------------------------------------------
// WScript.

// ---------------------------------------------------------------------------
// WScriptMan_GetHudTargetHeight (0x0000309ba8).

// ---------------------------------------------------------------------------
// WScriptMan_CollectItem (0x000030b9a0).

/// `WScriptMan_CollectItem`: collect a world script item: add it to the inventory and fire its events.
pub fn w_script_man_collect_item(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 8;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x40));
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x2c0));
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[V1][0] = 0u64;
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.g[S2][0] = sx((c.g[A1][0] as u32) << 2);
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
        'l_30b9c0: loop {
            'b_30ba6c: {
                'b_30ba60: {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw(c.g[A0][0] as u32);
                    let t = c.g[V0][0] != c.g[A2][0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                    if t {
                        break 'b_30ba60;
                    } else {
                        c.cycles += 37;
                        c.g[A1][0] = c.g[A3][0];
                        call_ptr(c, 0x0030c3e0, 0x0030b9d4)?;
                        call_ptr(c, 0x0028b180, 0x0030b9dc)?;
                        c.g[AT][0] = 0x3f800000;
                        c.mtc1(1, 12);
                        c.g[A2][0] = 0u64;
                        c.g[A0][0] = c.g[V0][0];
                        c.g[A1][0] = 0x5;
                        call_ptr(c, 0x0029ced8, 0x0030b9f4)?;
                        call_ptr(c, 0x0014dc80, 0x0030b9fc)?;
                        c.g[A0][0] = c.g[V0][0];
                        c.g[A1][0] = 0u64;
                        call_ptr(c, 0x0014dd58, 0x0030ba08)?;
                        c.g[S0][0] = c.g[V0][0];
                        call_ptr(c, 0x0014dc80, 0x0030ba10)?;
                        c.g[A1][0] = 0xb;
                        c.g[A0][0] = c.g[V0][0];
                        call_ptr(c, 0x0014dd58, 0x0030ba1c)?;
                        c.g[A0][0] = c.g[S0][0];
                        c.g[S1][0] = c.g[V0][0];
                        call_ptr(c, 0x00144c98, 0x0030ba28)?;
                        c.g[S0][0] = c.g[V0][0];
                        c.g[A0][0] = c.g[S1][0];
                        c.g[A1][0] = c.g[S0][0];
                        call_ptr(c, 0x00151178, 0x0030ba38)?;
                        c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                        c.g[A2][0] = c.g[V0][0];
                        c.g[A1][0] = c.g[S0][0];
                        c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x84));
                        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc));
                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S2][0] as u32));
                        c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x28));
                        call_ptr(c, 0x0010f338, 0x0030ba58)?;
                        let t = true;
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                        if t {
                            break 'b_30ba6c;
                        } else {
                            break 'b_30ba60;
                        }
                    }
                }
                c.cycles += 2;
                let t = (c.g[V1][0] as i64) <= 0;
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x10c));
                if t {
                    if event_due(c) {
                        deliver_event_here(c, 0x0030b9c0);
                    }
                    continue 'l_30b9c0;
                } else {
                    c.cycles += 1;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                    break 'b_30ba6c;
                }
            }
            c.cycles += 5;
            c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
            c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x10));
            c.g[RA][0] = c.ld(c.g[SP][0] as u32);
            let t = c.g[RA][0] as u32;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
            c.pc = t;
            return Ok(());
        }
    });
}

// ---------------------------------------------------------------------------
// WScriptMan_CallFunc (0x309c88, wscriptman.cpp)

/// WScriptMan fields: the world (script cache owner), the per-section
/// script tables (`cLunoValue*[]`, indexed by the handle's low byte).
pub(crate) const WSM_WORLD: u32 = 0x28c;

pub(crate) const WSM_SECTION_TABLES: u32 = 0x3cc;

/// Callees (all through the function table).
pub(crate) const WSM_WORLD_GET_SECTION_SCRIPT_FUNC: u32 = 0x003a_6d18;

pub(crate) const WSM_LUNO_VM_REGISTER_SET_RAW: u32 = 0x0022_6600;

pub(crate) const WSM_LUNO_VM_PASS_THROUGH: u32 = 0x0022_24a8;

pub(crate) const WSM_LUNO_VM_CALL: u32 = 0x0022_24b8;

pub(crate) const WSM_LUNO_VM_REGISTER_DTOR: u32 = 0x0022_5b90;

/// `void WScriptMan_CallFunc(WScriptMan* self, ScriptHandle* handle)`
/// (0x309c88): looks up the scripted function `handle` names in the world's
/// script cache, wraps it in a Luno value and calls it on the section's
/// script table with an empty result value, which is destroyed afterwards.
pub fn wscript_man_call_func(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 37;
        let frame = Frame::open(c, 0x70);
        frame.save(c, S0, 0x60);
        frame.save(c, S1, 0x50);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S2, 0x40);
        c.g[S1][0] = c.g[A1][0];
        frame.save_ra(c, 0x30);
        // func = World_GetSectionScriptFunc(self->world, handle)
        c.g[A0][0] = Addr(r32(c, S0).wrapping_add(WSM_WORLD)).lw(c);
        call_ptr(c, WSM_WORLD_GET_SECTION_SCRIPT_FUNC, 0x0030_9cac)?;
        // arg = {func, 0} at sp
        c.g[A0][0] = c.g[SP][0];
        c.g[A1][0] = c.g[V0][0];
        c.g[A2][0] = 0;
        call_ptr(c, WSM_LUNO_VM_REGISTER_SET_RAW, 0x0030_9cbc)?;
        let section = Addr(r32(c, S1)).lbu(c);
        c.g[V0][0] = section;
        c.g[S2][0] = sx(sp(c).wrapping_add(0x20));
        Addr(sp(c).wrapping_add(0x18)).sw(c, 0);
        c.g[A0][0] = c.g[S2][0];
        Addr(sp(c).wrapping_add(0x10)).sw(c, 0);
        c.g[V0][0] = sx((section as u32) << 2);
        c.g[S0][0] = sx(r32(c, S0).wrapping_add(c.g[V0][0] as u32));
        c.g[S1][0] = Addr(r32(c, S0).wrapping_add(WSM_SECTION_TABLES)).lw(c);
        call_ptr(c, WSM_LUNO_VM_PASS_THROUGH, 0x0030_9ce0)?;
        // LunoVM_Call(&call, &arg, table, &result)
        c.g[S0][0] = sx(sp(c).wrapping_add(0x10));
        c.g[A0][0] = c.g[S2][0];
        c.g[A3][0] = c.g[S0][0];
        c.g[A2][0] = c.g[S1][0];
        c.g[A1][0] = c.g[SP][0];
        call_ptr(c, WSM_LUNO_VM_CALL, 0x0030_9cf8)?;
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = 2;
        call_ptr(c, WSM_LUNO_VM_REGISTER_DTOR, 0x0030_9d04)?;
        frame.restore(c, S0, 0x60);
        frame.restore(c, S1, 0x50);
        frame.restore(c, S2, 0x40);
        frame.restore_ra(c, 0x30);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// WScriptMan_FocusLeave (0x30a460, wscriptman.cpp)

/// World object: its script controller (or 0).
pub(crate) const OC264_WOBJ_CTL: u32 = 0xc;

/// Script controller: vtable, kind (6: no focus scripts), owner object.
pub(crate) const OC264_WCTL_VTABLE: u32 = 0xc;

pub(crate) const OC264_WCTL_KIND: u32 = 0x10;

pub(crate) const OC264_WCTL_OWNER: u32 = 0x18;

pub(crate) const OC264_WCTL_KIND_PASSIVE: u64 = 6;

/// Controller vtable entries (this-adjust halfword, method): v20 "handles
/// focus itself", v22 "focus leave", v35 "lost focus".
pub(crate) const OC264_WCTL_V20: u32 = 0xa0;

pub(crate) const OC264_WCTL_V22: u32 = 0xb0;

pub(crate) const OC264_WCTL_V35: u32 = 0x118;

pub(crate) const OC264_WSCRIPT_HAS_OBJ_SCRIPT3: Callee = Callee {
    addr: 0x0030_a2e8,
    f: ee::s10::WScriptMan_HasObjScript3,
};

pub(crate) const OC264_WSCRIPT_RUN_OBJ_SCRIPT3: Callee = Callee {
    addr: 0x0030_a548,
    f: ee::s10::WScriptMan_RunObjScript3,
};

/// Call virtual method `slot` (this-adjust halfword at `slot`, function
/// at `slot + 4`) of the controller in `ctl_reg`, loading the vtable into
/// `vt_reg` and the method into `fn_reg` as the original does.
pub(crate) fn oc264_wctl_call(
    c: &mut Cpu,
    ctl_reg: usize,
    vt_reg: usize,
    fn_reg: usize,
    slot: u32,
    ret: u32,
) -> crate::call::Flow {
    let ctl = r32(c, ctl_reg);
    let vtable = Addr(ctl.wrapping_add(OC264_WCTL_VTABLE)).lw(c);
    c.g[vt_reg][0] = vtable;
    let adjust = Addr((vtable as u32).wrapping_add(slot)).lh(c);
    let method = Addr((vtable as u32).wrapping_add(slot + 4)).lw(c);
    c.g[fn_reg][0] = method;
    c.g[A0][0] = sx(ctl.wrapping_add(adjust as u32));
    call_ptr(c, method as u32, ret)
}

/// `void WScriptMan_FocusLeave(WScriptMan* self, WorldObj* obj)` (0x30a460):
/// the camera/focus leaves `obj`. A scripted controller that handles focus
/// itself (v20) gets v22; a passive one (kind 6) nothing; otherwise the
/// controller's owner runs its "focus leave" object script (slot 3) if it
/// has one, else the controller's v35. Without a controller the object's
/// own slot-3 script runs if present.
pub fn wscript_man_focus_leave(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 8;
        let frame = Frame::open(c, 0x30);
        frame.save(c, S0, 0x20);
        frame.save(c, S1, 0x10);
        c.g[S0][0] = c.g[A1][0];
        frame.save_ra(c, 0);
        c.g[A1][0] = Addr(r32(c, S0).wrapping_add(OC264_WOBJ_CTL)).lw(c);
        c.g[S1][0] = c.g[A0][0];
        if c.g[A1][0] != 0 {
            c.cycles += 7;
            oc264_wctl_call(c, A1, V1, V0, OC264_WCTL_V20, 0x0030_a494)?;
            let handles = c.g[V0][0] != 0;
            c.g[A1][0] = c.g[S0][0];
            if handles {
                c.cycles += 8;
                c.g[A2][0] = Addr(r32(c, S0).wrapping_add(OC264_WOBJ_CTL)).lw(c);
                oc264_wctl_call(c, A2, V1, V0, OC264_WCTL_V22, 0x0030_a4b4)?;
                frame.restore(c, S0, 0x20);
            } else {
                c.cycles += 5;
                let ctl = Addr(r32(c, S0).wrapping_add(OC264_WOBJ_CTL)).lw(c);
                c.g[A1][0] = ctl;
                c.g[V1][0] = OC264_WCTL_KIND_PASSIVE;
                c.g[V0][0] = Addr((ctl as u32).wrapping_add(OC264_WCTL_KIND)).lh(c);
                let passive = c.g[V0][0] == c.g[V1][0];
                c.g[A0][0] = c.g[S1][0];
                if passive {
                    c.cycles += 1;
                    frame.restore(c, S0, 0x20);
                } else {
                    c.cycles += 5;
                    c.g[S0][0] = Addr((ctl as u32).wrapping_add(OC264_WCTL_OWNER)).lw(c);
                    c.g[A1][0] = c.g[S0][0];
                    OC264_WSCRIPT_HAS_OBJ_SCRIPT3.call(c, 0x0030_a4dc)?;
                    let has = c.g[V0][0] != 0;
                    c.g[A0][0] = c.g[S1][0];
                    if has {
                        c.cycles += 4;
                        c.g[A1][0] = c.g[S0][0];
                        OC264_WSCRIPT_RUN_OBJ_SCRIPT3.call(c, 0x0030_a4ec)?;
                    } else {
                        c.cycles += 8;
                        c.g[A1][0] = Addr(r32(c, S0).wrapping_add(OC264_WOBJ_CTL)).lw(c);
                        oc264_wctl_call(c, A1, V0, V1, OC264_WCTL_V35, 0x0030_a50c)?;
                    }
                    frame.restore(c, S0, 0x20);
                }
            }
        } else {
            c.cycles += 5;
            c.g[A0][0] = c.g[S1][0];
            c.g[A1][0] = c.g[S0][0];
            OC264_WSCRIPT_HAS_OBJ_SCRIPT3.call(c, 0x0030_a520)?;
            let has = c.g[V0][0] != 0;
            c.g[A0][0] = c.g[S1][0];
            if has {
                c.cycles += 2;
                c.g[A1][0] = c.g[S0][0];
                OC264_WSCRIPT_RUN_OBJ_SCRIPT3.call(c, 0x0030_a530)?;
            }
            c.cycles += 1;
            frame.restore(c, S0, 0x20);
        }
        c.cycles += 4;
        frame.restore(c, S1, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// WScriptMan_OnObjectTrigger (0x30a060)

// ---------------------------------------------------------------------------
// WScriptMan_FocusEnter (0x30a3a0)

pub(crate) mod wsm_save {}

// ---------------------------------------------------------------------------
// WScriptMan_SaveProcessList (0x30bc80)

// ---------------------------------------------------------------------------
// 0x0030a298 WScriptMan_RunObjScript1

// ---------------------------------------------------------------------------
// WScriptProcessList_Count (0x30b228)

// ---------------------------------------------------------------------------
// WScriptMan_PostAirEvent (0x3098b0)

// ---------------------------------------------------------------------------
// WScriptMan_CollectSetSave (0x30c6c8)

// ---------------------------------------------------------------------------
// WScriptMan_RunKillScript (0x30a5c0)

// ---------------------------------------------------------------------------
// WScriptMan_MissionCommand
// ---------------------------------------------------------------------------

/// The lookup at the top of each `WScriptMan_ProcessCommand` case:
/// `obj = FindById(self + list, id)`, except that `id == -1` keeps the current
/// process (`A1`).
pub(crate) fn oc557_command_lookup(c: &mut Cpu, list: u32, ret_addr: u32) -> Flow {
    c.cycles += 4;
    c.g[V0][0] = u64::MAX;
    if c.g[V1][0] != c.g[V0][0] {
        c.cycles += 4;
        c.g[A1][0] = c.g[V1][0];
        c.g[A0][0] = sx(r32(c, S0).wrapping_add(list));
        call_ptr(c, 0x0030_b320, ret_addr)?;
        c.g[A1][0] = c.g[V0][0];
    }
    Ok(())
}

/// `void WScriptMan_ProcessCommand(WScriptMan* self, u32 id, int kind)`
/// (0x30a728): kind 1 starts an idle process, 0 stops an active one, 2 ends
/// its task (`NextTask`), 18 terminates it. `id == -1` acts on the current
/// process.
pub fn wscript_man_process_command(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 8;
        let frame = Frame::open(c, 0x20);
        c.g[V1][0] = c.g[A1][0];
        frame.save(c, S0, 0x10);
        c.g[V0][0] = 1;
        frame.save_ra(c, 0);
        c.g[S0][0] = c.g[A0][0];
        let kind = c.g[A2][0];
        c.g[A1][0] = Addr(r32(c, S0).wrapping_add(0x2a4)).lw(c);
        if kind == 1 {
            // Start: the idle list, then WScriptMan_StartProcess.
            oc557_command_lookup(c, 0x2b4, 0x0030_a798)?;
            c.cycles += 2;
            if c.g[A1][0] == 0 {
                frame.restore(c, S0, 0x10);
            } else {
                c.cycles += 4;
                c.g[A0][0] = c.g[S0][0];
                call_ptr(c, 0x0030_9750, 0x0030_a7ac)?;
                frame.restore(c, S0, 0x10);
            }
        } else {
            c.cycles += 3;
            if (kind as i64) < 2 {
                c.g[V0][0] = 1;
                c.cycles += 2;
                if kind == 0 {
                    // Stop: the active list, then WScriptMan_StopProcess.
                    oc557_command_lookup(c, 0x2b8, 0x0030_a7d0)?;
                    c.cycles += 2;
                    if c.g[A1][0] == 0 {
                        frame.restore(c, S0, 0x10);
                    } else {
                        c.cycles += 4;
                        c.g[A0][0] = c.g[S0][0];
                        call_ptr(c, 0x0030_9798, 0x0030_a7e4)?;
                        frame.restore(c, S0, 0x10);
                    }
                } else {
                    c.cycles += 2;
                    frame.restore(c, S0, 0x10);
                }
            } else {
                c.g[V0][0] = 2;
                c.cycles += 2;
                let two = kind == 2;
                c.g[V0][0] = 0x12;
                if two {
                    // End task: the active list, then WScriptProcess_NextTask.
                    oc557_command_lookup(c, 0x2b8, 0x0030_a808)?;
                    c.cycles += 2;
                    frame.restore(c, S0, 0x10);
                    if c.g[A1][0] != 0 {
                        c.cycles += 4;
                        c.g[A0][0] = c.g[A1][0];
                        call_ptr(c, 0x0030_7e10, 0x0030_a81c)?;
                        frame.restore(c, S0, 0x10);
                    }
                } else {
                    c.cycles += 2;
                    if kind == 0x12 {
                        // Terminate: the active list, then WScriptProcess_Terminate.
                        oc557_command_lookup(c, 0x2b8, 0x0030_a840)?;
                        c.cycles += 2;
                        frame.restore(c, S0, 0x10);
                        if c.g[A1][0] != 0 {
                            c.cycles += 3;
                            c.g[A0][0] = c.g[A1][0];
                            call_ptr(c, 0x0030_7d78, 0x0030_a854)?;
                            frame.restore(c, S0, 0x10);
                        }
                    } else {
                        c.cycles += 2;
                        frame.restore(c, S0, 0x10);
                    }
                }
            }
        }
        c.cycles += 3;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// `WScriptMan_LoadState(self, stream)` (0x0030bd20): restore the script
/// manager from a replay frame. Reads the 652-byte header and the collect
/// pool (`CollectSetLoad`), moves every process of the active and add lists
/// back to the idle list (`PopFront` / `PushFront`), loads both process lists
/// from the stream, empties the global Luno tables, then reads `count`
/// `(id, table)` pairs (`cWScriptCache_GetData`, `cLunoTable_Read`) and clears
/// the current-call fields. Resumable body: the normal entry is hand-ported,
/// any other `pc` (resume after an unwound callee or event) runs the
/// generated body.
pub fn wscript_man_load_state(c: &mut Cpu) {
    if c.pc != 0x0030bd20 {
        return wscript_man_load_state_resume(c);
    }
    guest(c, |c| {
        let mut pc: u32 = 0x0030bd20;
        loop {
            match pc {
                0x0030bd20 => {
                    c.cycles += 20;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x80));
                    c.g[A2][0] = 0x28c;
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.g[S1][0] = c.g[A0][0];
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x2c0));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.g[S3][0] = c.g[A1][0];
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[A1][0] = c.g[S1][0];
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[RA][0]);
                    c.g[S2][0] = 0u64;
                    c.g[V1][0] = c.lw(c.g[S3][0] as u32);
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x14));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x0030bd6c);
                    c.g[A0][0] = sx((c.g[S3][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x0030bd6c)?;
                    pc = 0x0030bd70;
                    continue;
                }
                0x0030bd70 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0030bd7c);
                    c.g[A1][0] = c.g[S3][0];
                    Callee {
                        addr: 0x0030c700,
                        f: ee::s10::WScriptMan_CollectSetLoad,
                    }
                    .call(c, 0x0030bd7c)?;
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x1));
                    let t = (c.g[S2][0] as i64) >= 0;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x10c));
                    if t {
                        if back_edge_unwinds(c, 0x0030bd70) {
                            return Ok(());
                        }
                        pc = 0x0030bd70;
                        continue;
                    }
                    pc = 0x0030bd88;
                    continue;
                }
                0x0030bd88 => {
                    c.cycles += 4;
                    c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x2b8));
                    c.g[S4][0] = sx((c.g[S1][0] as u32).wrapping_add(0x2bc));
                    let t = true;
                    c.g[S5][0] = sx((c.g[S1][0] as u32).wrapping_add(0x3cc));
                    if t {
                        pc = 0x0030bda4;
                        continue;
                    }
                    pc = 0x0030bd98;
                    continue;
                }
                0x0030bd98 => {
                    c.cycles += 3;
                    c.sw(c.g[V0][0] as u32, 0u64);
                    c.g[RA][0] = sx(0x0030bda4);
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x2b4));
                    Callee {
                        addr: 0x0030b260,
                        f: ee::s10::WScriptProcessList_PushFront,
                    }
                    .call(c, 0x0030bda4)?;
                    pc = 0x0030bda4;
                    continue;
                }
                0x0030bda4 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0030bdac);
                    c.g[A0][0] = c.g[S0][0];
                    Callee {
                        addr: 0x0030b208,
                        f: ee::s10::WScriptProcessList_PopFront,
                    }
                    .call(c, 0x0030bdac)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A1][0] = c.g[V0][0];
                    if t {
                        if back_edge_unwinds(c, 0x0030bd98) {
                            return Ok(());
                        }
                        pc = 0x0030bd98;
                        continue;
                    }
                    pc = 0x0030bdb4;
                    continue;
                }
                0x0030bdb4 => {
                    c.cycles += 2;
                    let t = true;

                    if t {
                        pc = 0x0030bdcc;
                        continue;
                    }
                    pc = 0x0030bdbc;
                    continue;
                }
                0x0030bdbc => {
                    c.cycles += 1;
                    pc = 0x0030bdc0;
                    continue;
                }
                0x0030bdc0 => {
                    c.cycles += 3;
                    c.sw(c.g[V0][0] as u32, 0u64);
                    c.g[RA][0] = sx(0x0030bdcc);
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x2b4));
                    Callee {
                        addr: 0x0030b260,
                        f: ee::s10::WScriptProcessList_PushFront,
                    }
                    .call(c, 0x0030bdcc)?;
                    pc = 0x0030bdcc;
                    continue;
                }
                0x0030bdcc => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0030bdd4);
                    c.g[A0][0] = c.g[S4][0];
                    Callee {
                        addr: 0x0030b208,
                        f: ee::s10::WScriptProcessList_PopFront,
                    }
                    .call(c, 0x0030bdd4)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A1][0] = c.g[V0][0];
                    if t {
                        if back_edge_unwinds(c, 0x0030bdc0) {
                            return Ok(());
                        }
                        pc = 0x0030bdc0;
                        continue;
                    }
                    pc = 0x0030bddc;
                    continue;
                }
                0x0030bddc => {
                    c.cycles += 11;
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A0][0] = c.g[S1][0];
                    c.g[A2][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x0030bdf0);
                    c.g[S0][0] = c.g[S5][0];
                    Callee {
                        addr: 0x0030bee8,
                        f: ee::s10::WScriptMan_LoadProcessList,
                    }
                    .call(c, 0x0030bdf0)?;
                    c.g[S2][0] = 0x31;
                    c.g[A1][0] = c.g[S4][0];
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x0030be04);
                    c.g[A2][0] = c.g[S3][0];
                    Callee {
                        addr: 0x0030bee8,
                        f: ee::s10::WScriptMan_LoadProcessList,
                    }
                    .call(c, 0x0030be04)?;
                    pc = 0x0030be08;
                    continue;
                }
                0x0030be08 => {
                    c.cycles += 3;
                    c.g[A0][0] = c.lw(c.g[S0][0] as u32);
                    let t = c.g[A0][0] == 0u64;
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x1));
                    if t {
                        pc = 0x0030be1c;
                        continue;
                    }
                    pc = 0x0030be14;
                    continue;
                }
                0x0030be14 => {
                    c.cycles += 2;
                    c.g[RA][0] = sx(0x0030be1c);
                    call_ptr(c, 0x00224f68, 0x0030be1c)?;
                    pc = 0x0030be1c;
                    continue;
                }
                0x0030be1c => {
                    c.cycles += 2;
                    let t = (c.g[S2][0] as i64) >= 0;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x4));
                    if t {
                        if back_edge_unwinds(c, 0x0030be08) {
                            return Ok(());
                        }
                        pc = 0x0030be08;
                        continue;
                    }
                    pc = 0x0030be24;
                    continue;
                }
                0x0030be24 => {
                    c.cycles += 11;
                    c.g[V0][0] = c.lw(c.g[S3][0] as u32);
                    c.g[A1][0] = c.g[SP][0];
                    c.g[A2][0] = 0x4;
                    c.g[S0][0] = 0u64;
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x10));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x14));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x0030be44);
                    c.g[A0][0] = sx((c.g[S3][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x0030be44)?;
                    c.g[V0][0] = c.lw(c.g[SP][0] as u32);

                    if (c.g[V0][0] as i64) <= 0 {
                        c.sw((c.g[S1][0] as u32).wrapping_add(0x2a8), 0u64);
                        pc = 0x0030beb4;
                        continue;
                    }
                    pc = 0x0030be50;
                    continue;
                }
                0x0030be50 => {
                    c.cycles += 2;
                    c.g[V1][0] = c.lw(c.g[S3][0] as u32);
                    pc = 0x0030be58;
                    continue;
                }
                0x0030be58 => {
                    c.cycles += 22;
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x4));
                    c.g[A2][0] = 0x4;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x14));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x0030be74);
                    c.g[A0][0] = sx((c.g[S3][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x0030be74)?;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x28c));
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                    c.g[RA][0] = sx(0x0030be84);
                    c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    call_ptr(c, 0x003aca38, 0x0030be84)?;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                    c.g[A2][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[S3][0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S5][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[RA][0] = sx(0x0030bea0);
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    call_ptr(c, 0x002259a8, 0x0030bea0)?;
                    c.g[V0][0] = c.lw(c.g[SP][0] as u32);
                    c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[V0][0] as i64)) as u64;

                    if c.g[V0][0] != 0u64 {
                        c.g[V1][0] = c.lw(c.g[S3][0] as u32);
                        if back_edge_unwinds(c, 0x0030be58) {
                            return Ok(());
                        }
                        pc = 0x0030be58;
                        continue;
                    }
                    pc = 0x0030beb0;
                    continue;
                }
                0x0030beb0 => {
                    c.cycles += 1;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x2a8), 0u64);
                    pc = 0x0030beb4;
                    continue;
                }
                0x0030beb4 => {
                    c.cycles += 13;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x290), 0u64);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x294), 0u64);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x298), 0u64);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x2a4), 0u64);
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
                    c.jump_out(pc, 0x0030bd20, 0x0030bee8);
                    return Ok(());
                }
            }
        }
    });
}

/// Native resume of `wscript_man_load_state` (converted from the `generated` body): any entry
/// other than 0x0030bd20, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn wscript_man_load_state_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x0030bd20 => {
                    c.cycles += 20;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x80));
                    c.g[A2][0] = 0x28c;
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.g[S1][0] = c.g[A0][0];
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x2c0));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.g[S3][0] = c.g[A1][0];
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[A1][0] = c.g[S1][0];
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[RA][0]);
                    c.g[S2][0] = 0u64;
                    c.g[V1][0] = c.lw(c.g[S3][0] as u32);
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x14));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x0030bd6c);
                    c.g[A0][0] = sx((c.g[S3][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x0030bd6c)?;
                    pc = 0x0030bd70;
                    continue;
                }
                0x0030bd70 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0030bd7c);
                    c.g[A1][0] = c.g[S3][0];
                    Callee {
                        addr: 0x0030c700,
                        f: ee::s10::WScriptMan_CollectSetLoad,
                    }
                    .call(c, 0x0030bd7c)?;
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x1));
                    let t = (c.g[S2][0] as i64) >= 0;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x10c));
                    if t {
                        if back_edge_unwinds(c, 0x0030bd70) {
                            return Ok(());
                        }
                        pc = 0x0030bd70;
                        continue;
                    }
                    pc = 0x0030bd88;
                    continue;
                }
                0x0030bd88 => {
                    c.cycles += 4;
                    c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x2b8));
                    c.g[S4][0] = sx((c.g[S1][0] as u32).wrapping_add(0x2bc));
                    let t = true;
                    c.g[S5][0] = sx((c.g[S1][0] as u32).wrapping_add(0x3cc));
                    if t {
                        pc = 0x0030bda4;
                        continue;
                    }
                    pc = 0x0030bd98;
                    continue;
                }
                0x0030bd98 => {
                    c.cycles += 3;
                    c.sw(c.g[V0][0] as u32, 0u64);
                    c.g[RA][0] = sx(0x0030bda4);
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x2b4));
                    Callee {
                        addr: 0x0030b260,
                        f: ee::s10::WScriptProcessList_PushFront,
                    }
                    .call(c, 0x0030bda4)?;
                    pc = 0x0030bda4;
                    continue;
                }
                0x0030bda4 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0030bdac);
                    c.g[A0][0] = c.g[S0][0];
                    Callee {
                        addr: 0x0030b208,
                        f: ee::s10::WScriptProcessList_PopFront,
                    }
                    .call(c, 0x0030bdac)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A1][0] = c.g[V0][0];
                    if t {
                        if back_edge_unwinds(c, 0x0030bd98) {
                            return Ok(());
                        }
                        pc = 0x0030bd98;
                        continue;
                    }
                    pc = 0x0030bdb4;
                    continue;
                }
                0x0030bdb4 => {
                    c.cycles += 2;
                    let t = true;

                    if t {
                        pc = 0x0030bdcc;
                        continue;
                    }
                    pc = 0x0030bdbc;
                    continue;
                }
                0x0030bdbc => {
                    c.cycles += 1;
                    pc = 0x0030bdc0;
                    continue;
                }
                0x0030bdc0 => {
                    c.cycles += 3;
                    c.sw(c.g[V0][0] as u32, 0u64);
                    c.g[RA][0] = sx(0x0030bdcc);
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x2b4));
                    Callee {
                        addr: 0x0030b260,
                        f: ee::s10::WScriptProcessList_PushFront,
                    }
                    .call(c, 0x0030bdcc)?;
                    pc = 0x0030bdcc;
                    continue;
                }
                0x0030bdcc => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0030bdd4);
                    c.g[A0][0] = c.g[S4][0];
                    Callee {
                        addr: 0x0030b208,
                        f: ee::s10::WScriptProcessList_PopFront,
                    }
                    .call(c, 0x0030bdd4)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A1][0] = c.g[V0][0];
                    if t {
                        if back_edge_unwinds(c, 0x0030bdc0) {
                            return Ok(());
                        }
                        pc = 0x0030bdc0;
                        continue;
                    }
                    pc = 0x0030bddc;
                    continue;
                }
                0x0030bddc => {
                    c.cycles += 11;
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A0][0] = c.g[S1][0];
                    c.g[A2][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x0030bdf0);
                    c.g[S0][0] = c.g[S5][0];
                    Callee {
                        addr: 0x0030bee8,
                        f: ee::s10::WScriptMan_LoadProcessList,
                    }
                    .call(c, 0x0030bdf0)?;
                    c.g[S2][0] = 0x31;
                    c.g[A1][0] = c.g[S4][0];
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x0030be04);
                    c.g[A2][0] = c.g[S3][0];
                    Callee {
                        addr: 0x0030bee8,
                        f: ee::s10::WScriptMan_LoadProcessList,
                    }
                    .call(c, 0x0030be04)?;
                    pc = 0x0030be08;
                    continue;
                }
                0x0030be08 => {
                    c.cycles += 3;
                    c.g[A0][0] = c.lw(c.g[S0][0] as u32);
                    let t = c.g[A0][0] == 0u64;
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x1));
                    if t {
                        pc = 0x0030be1c;
                        continue;
                    }
                    pc = 0x0030be14;
                    continue;
                }
                0x0030be14 => {
                    c.cycles += 2;
                    c.g[RA][0] = sx(0x0030be1c);
                    call_ptr(c, 0x00224f68, 0x0030be1c)?;
                    pc = 0x0030be1c;
                    continue;
                }
                0x0030be1c => {
                    c.cycles += 2;
                    let t = (c.g[S2][0] as i64) >= 0;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x4));
                    if t {
                        if back_edge_unwinds(c, 0x0030be08) {
                            return Ok(());
                        }
                        pc = 0x0030be08;
                        continue;
                    }
                    pc = 0x0030be24;
                    continue;
                }
                0x0030be24 => {
                    c.cycles += 11;
                    c.g[V0][0] = c.lw(c.g[S3][0] as u32);
                    c.g[A1][0] = c.g[SP][0];
                    c.g[A2][0] = 0x4;
                    c.g[S0][0] = 0u64;
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x10));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x14));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x0030be44);
                    c.g[A0][0] = sx((c.g[S3][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x0030be44)?;
                    c.g[V0][0] = c.lw(c.g[SP][0] as u32);

                    if (c.g[V0][0] as i64) <= 0 {
                        c.sw((c.g[S1][0] as u32).wrapping_add(0x2a8), 0u64);
                        pc = 0x0030beb4;
                        continue;
                    }
                    pc = 0x0030be50;
                    continue;
                }
                0x0030be50 => {
                    c.cycles += 2;
                    c.g[V1][0] = c.lw(c.g[S3][0] as u32);
                    pc = 0x0030be58;
                    continue;
                }
                0x0030be58 => {
                    c.cycles += 22;
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x4));
                    c.g[A2][0] = 0x4;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x14));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x0030be74);
                    c.g[A0][0] = sx((c.g[S3][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x0030be74)?;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x28c));
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                    c.g[RA][0] = sx(0x0030be84);
                    c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    call_ptr(c, 0x003aca38, 0x0030be84)?;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                    c.g[A2][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[S3][0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S5][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[RA][0] = sx(0x0030bea0);
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    call_ptr(c, 0x002259a8, 0x0030bea0)?;
                    c.g[V0][0] = c.lw(c.g[SP][0] as u32);
                    c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[V0][0] as i64)) as u64;

                    if c.g[V0][0] != 0u64 {
                        c.g[V1][0] = c.lw(c.g[S3][0] as u32);
                        if back_edge_unwinds(c, 0x0030be58) {
                            return Ok(());
                        }
                        pc = 0x0030be58;
                        continue;
                    }
                    pc = 0x0030beb0;
                    continue;
                }
                0x0030beb0 => {
                    c.cycles += 1;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x2a8), 0u64);
                    pc = 0x0030beb4;
                    continue;
                }
                0x0030beb4 => {
                    c.cycles += 13;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x290), 0u64);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x294), 0u64);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x298), 0u64);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x2a4), 0u64);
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
                    c.jump_out(pc, 0x0030bd20, 0x0030bee8);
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

    use crate::difftest::fakes::covered;

    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::FAKE;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use crate::difftest::RA as TEST_RA;

    pub(crate) use crate::game::be::beprepoststate::tests::w;

    pub(crate) use crate::game::fe::feasyncfile::tests::diff;

    pub(crate) use crate::game::fe::feasyncfile::tests::fe_base;

    use ssx3_ee as ee;

    use ssx3_ee_rt::funcs::GuestFn;

    // ------------------------------------------------------- destructors (batch)

    // -----------------------------------------------------------------------
    // 0x309750 WScriptMan_StartProcess / 0x309798 WScriptMan_StopProcess.

    // ------------------------------------------------------------------
    // WScript.

    pub(crate) const SEEDS_6: u32 = 120;

    /// A `gp`-relative global address.
    pub(crate) fn gp_at(off: i32) -> u32 {
        GAME_GP.wrapping_add(off as u32)
    }

    /// Call a generated helper as a setup step (arguments in a0..t1).
    pub(crate) fn load(c: &mut Cpu, addr: u32, f: GuestFn, args: &[u64]) -> u64 {
        for (i, a) in args.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1][i]][0] = *a;
        }
        c.g[RA][0] = TEST_RA as u64;
        c.pc = addr;
        f(c);
        assert_eq!(c.pc, TEST_RA, "setup call {addr:#x} did not return");
        c.g[V0][0]
    }

    /// Zero `words` words at `at`.
    pub(crate) fn clear_3(c: &mut Cpu, at: u32, words: u32) {
        for i in 0..words {
            c.bus.write32(at + 4 * i, 0);
        }
    }

    /// The main heap's arena over 256 KiB of test RAM, so constructors and
    /// destructors that allocate or free take their normal path.
    pub(crate) fn alloc_ready(c: &mut Cpu) {
        const MEM_HEAP: u32 = 0x004f_f250;
        c.g[GP][0] = GAME_GP as u64;
        load(
            c,
            0x0031_ff60,
            ssx3_ee::s10::f_0031ff60,
            &[MEM_HEAP as u64, (DATA + 0x4_0000) as u64, 0x4_0000],
        );
        c.bus.write32(GAME_GP + 0xdd8, 1); // size-class pools ready
    }

    /// The dummy world at `world_at`: `+0x84` the game module, its `+0xc` the
    /// race manager. Returns the module address.
    pub(crate) fn dummy_world(c: &mut Cpu, world_at: u32) -> u32 {
        let module = DATA + 0x3000;
        let race = DATA + 0x3400;
        clear_3(c, world_at, 0x40);
        clear_3(c, module, 0x100);
        clear_3(c, race, 0x100);
        c.bus.write32(world_at + 0x84, module);
        c.bus.write32(module + 0xc, race);
        c.bus.write32(gp_at(-0x848), world_at);
        module
    }

    // ------------------------------------------------------------- replay

    // ----------------------------------------------------- script and riders

    pub(crate) fn clear_5(c: &mut Cpu, a: u32, len: u32) {
        for i in 0..len / 4 {
            c.bus.write32(a + 4 * i, 0);
        }
    }

    pub(crate) const BE_3: u32 = DATA + 0x10_0000;

    pub(crate) const WORLD_3: u32 = DATA + 0x11_0000;

    pub(crate) const GAME: u32 = WORLD_3 + 0x1000;

    /// The BELibrary singleton (`gp - 0x1f04`, a zeroed dummy so nothing reads
    /// the disc) and the world (`gp - 0x848`, with no riders).
    pub(crate) fn globals_3(c: &mut Cpu) {
        w(c, GAME_GP.wrapping_sub(0x1f04), BE_3);
        w(c, GAME_GP.wrapping_sub(0x848), WORLD_3);
        let game = GAME;
        w(c, WORLD_3 + 0x84, game);
        let race = WORLD_3 + 0x2000;
        w(c, game + 0xc, race);
        w(c, race + 0x7c, 0);
    }

    pub(crate) fn base_6(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = machine(c, seed, salt, 0);
        globals_3(c);
        r
    }

    // ------------------------------------------------------ WScript manager

    #[test]
    fn w_script_man_collect_item_matches() {
        diff(
            ee::s10::f_0030b9a0__generated,
            w_script_man_collect_item,
            30,
            &|c, seed| {
                let mut r = fe_base(c, seed, 0x30_b9a0);
                let item = (seed % 4) as u32;
                c.g[A0][0] = sx(DATA);
                c.g[A1][0] = (seed % 3) as u64;
                c.g[A2][0] = item as u64;
                c.g[A3][0] = sx(DATA + 0x2000);
                w(c, DATA + 0x2c0, if seed % 2 == 0 { item } else { item ^ 1 });
                for i in 0..4 {
                    w(c, DATA + 0x2c0 + 0x10c * i, r.next_u32());
                }
            },
        );
    }

    use crate::difftest::fakes::{self};

    /// WScriptMan_FocusLeave: no controller / a controller whose v20 is a
    /// fake (non-zero: v22) or the real zero leaf 0x1406c0, kinds 6 and
    /// other; the real HasObjScript3/RunObjScript3 and script cache lookup
    /// run. The "has script" path is reached by pointing the object's cache
    /// entry id at `man + 0x290`: RunObjScript3 stores the object there
    /// before its own lookup, which then finds -1 and skips the script call.
    #[test]
    fn wscript_man_focus_leave_matches() {
        const MAN: u32 = DATA;
        const TABLE: u32 = DATA + 0x400;
        const CACHE: u32 = DATA + 0xc00;
        const SECTION: u32 = DATA + 0x1200;
        const NO_SCRIPT: u32 = DATA + 0x1400;
        const OBJ: u32 = DATA + 0x800;
        const OWNER: u32 = DATA + 0x900;
        const CTL: u32 = DATA + 0xa00;
        const OWNER_CTL: u32 = DATA + 0xb00;
        const VTABLE: u32 = DATA + 0x1800;
        const FUNCS: u32 = DATA + 0x1_0000;
        const ZERO_LEAF: u32 = 0x0014_06c0;
        // Function entry `id` of slot 3.
        let func_at = |id: u32| FUNCS + (id >> 8) * 0x18 + 12;
        check(
            ee::s10::f_0030a460__generated,
            wscript_man_focus_leave,
            240,
            &|c, seed| {
                let mut r = machine(c, seed, 0x30_a460, 2);
                c.pc = 0x0030_a460;
                c.g[A0][0] = sx(MAN);
                c.g[A1][0] = sx(OBJ);
                // Script cache: man -> table -> cache -> section -> functions.
                c.bus.write32(MAN + 0x28c, TABLE);
                c.bus.write32(TABLE + 4, DATA + 0x600);
                c.bus.write32(DATA + 0x604, CACHE);
                c.bus.write32(CACHE + 8, SECTION);
                c.bus.write32(SECTION + 0x1c, FUNCS);
                c.bus.write32(NO_SCRIPT + 8, u32::MAX);
                c.bus.write32(MAN + 0x290, 0x100);
                c.bus.write32(func_at(0x100), r.next_u32() & 0x7fff_ffff);
                c.bus.write32(func_at(OBJ), u32::MAX);
                c.bus.write32(func_at(OWNER), u32::MAX);
                let has_script = seed % 2 == 0;
                for o in [OBJ, OWNER] {
                    c.bus.write8(o + 0x78, 0);
                    let entry = if has_script {
                        MAN + 0x290 - 8
                    } else {
                        NO_SCRIPT
                    };
                    c.bus.write32(o + 0x88, entry);
                }
                // Controllers.
                let has_ctl = seed % 6 >= 2;
                c.bus
                    .write32(OBJ + OC264_WOBJ_CTL, if has_ctl { CTL } else { 0 });
                c.bus.write32(OWNER + OC264_WOBJ_CTL, OWNER_CTL);
                for ctl in [CTL, OWNER_CTL] {
                    c.bus.write32(ctl + OC264_WCTL_VTABLE, VTABLE);
                }
                let kind = if seed % 6 == 4 { 6 } else { r.next_u32() % 6 };
                c.bus.write16(CTL + OC264_WCTL_KIND, kind as u16);
                c.bus.write32(CTL + OC264_WCTL_OWNER, OWNER);
                let v20 = if seed % 3 == 0 { FAKE } else { ZERO_LEAF };
                for (slot, f) in [
                    (OC264_WCTL_V20, v20),
                    (OC264_WCTL_V22, FAKE + 0x10),
                    (OC264_WCTL_V35, FAKE + 0x20),
                ] {
                    c.bus.write16(VTABLE + slot, (r.next_u32() % 0x20) as u16);
                    c.bus.write32(VTABLE + slot + 4, f);
                }
            },
        );
    }

    // ------------------------------------------------ WScriptMan_OnObjectTrigger

    // --------------------------------------- WScriptMan_CollectSetSave

    // -- 0x30a5c0 WScriptMan_RunKillScript ---------------------------------

    pub(crate) use crate::game::main::ssxapp::ssx_load_net_modules;
    pub(crate) use crate::game::main::ssxapp::tests::oc429_gp;

    pub(crate) use crate::game::main::ssxapp::tests::oc429_queue_base;
    pub(crate) use crate::game::main::ssxapp::tests::oc429_w;

    pub(crate) use crate::game::main::ssxapp::tests::OC429_CTRL;

    pub(crate) use crate::game::main::ssxapp::tests::OC429_MAGIC;

    use ssx3_ee_rt::funcs::register_functions;
    use ssx3_ee_rt::funcs::FnEntry;
    use std::ptr::addr_of_mut;

    pub(crate) fn oc429_pop(c: &mut Cpu, addr: u32) -> Option<u64> {
        let q = oc429_queue_base(addr);
        let head = c.bus.read32(q);
        if head < c.bus.read32(q + 4) {
            c.bus.write32(q, head + 1);
            Some(c.bus.read64(q + 8 + 8 * head))
        } else {
            None
        }
    }

    /// A gated callee fake: logs the call like `fakes::fake`, then returns the
    /// next queued value (if any) in v0.
    pub(crate) fn oc429_fake_call(c: &mut Cpu, addr: u32, ra: u32) {
        fakes::fake(c, addr, ra);
        if c.pc != ra {
            return;
        }
        if let Some(v) = oc429_pop(c, addr) {
            c.g[V0][0] = v;
        }
    }

    macro_rules! oc429_fakes {
        ($(($name:ident, $addr:expr, $shard:ident, $slot:ident, $gen:ident)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(OC429_CTRL) != OC429_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($name), ee::$shard::$gen);
                    }
                    let ra = c.g[RA][0] as u32;
                    oc429_fake_call(c, $addr, ra);
                }
            )*

            /// Hooks the gated fakes into the callees' override slots (once
            /// per process; with the gate off they run what the slots held).
            pub(crate) fn oc429_install_fakes() {
                $( fakes::hook(addr_of_mut!(ee::$shard::$slot), $name, fakes::prev_cell($name)); )*
            }
        };
    }

    oc429_fakes! {
        (oc429_fake_0010f1c0, 0x0010_f1c0, s00, OVERRIDE_0010F1C0, f_0010f1c0__generated),
        (oc429_fake_00144bc0, 0x0014_4bc0, s01, OVERRIDE_00144BC0, f_00144bc0__generated),
        (oc429_fake_0014dc80, 0x0014_dc80, s01, OVERRIDE_0014DC80, f_0014dc80__generated),
        (oc429_fake_0014dd58, 0x0014_dd58, s01, OVERRIDE_0014DD58, f_0014dd58__generated),
        (oc429_fake_00154278, 0x0015_4278, s01, OVERRIDE_00154278, f_00154278__generated),
        (oc429_fake_00154588, 0x0015_4588, s01, OVERRIDE_00154588, f_00154588__generated),
        (oc429_fake_00156a60, 0x0015_6a60, s01, OVERRIDE_00156A60, f_00156a60__generated),
        (oc429_fake_001589b0, 0x0015_89b0, s01, OVERRIDE_001589B0, f_001589b0__generated),
        (oc429_fake_00158a50, 0x0015_8a50, s01, OVERRIDE_00158A50, f_00158a50__generated),
        (oc429_fake_00169340, 0x0016_9340, s02, OVERRIDE_00169340, f_00169340__generated),
        (oc429_fake_001694a8, 0x0016_94a8, s02, OVERRIDE_001694A8, f_001694a8__generated),
        (oc429_fake_001694b8, 0x0016_94b8, s02, OVERRIDE_001694B8, f_001694b8__generated),
        (oc429_fake_00169cf8, 0x0016_9cf8, s02, OVERRIDE_00169CF8, f_00169cf8__generated),
        (oc429_fake_0016a458, 0x0016_a458, s02, OVERRIDE_0016A458, f_0016a458__generated),
        (oc429_fake_0016ad38, 0x0016_ad38, s02, OVERRIDE_0016AD38, f_0016ad38__generated),
        (oc429_fake_0026d628, 0x0026_d628, s07, OVERRIDE_0026D628, f_0026d628__generated),
        (oc429_fake_0026e950, 0x0026_e950, s07, OVERRIDE_0026E950, f_0026e950__generated),
        (oc429_fake_00272488, 0x0027_2488, s07, OVERRIDE_00272488, f_00272488__generated),
        (oc429_fake_002729a8, 0x0027_29a8, s07, OVERRIDE_002729A8, f_002729a8__generated),
        (oc429_fake_00273938, 0x0027_3938, s07, OVERRIDE_00273938, f_00273938__generated),
        (oc429_fake_002739b8, 0x0027_39b8, s07, OVERRIDE_002739B8, f_002739b8__generated),
        (oc429_fake_002743c8, 0x0027_43c8, s07, OVERRIDE_002743C8, f_002743c8__generated),
        (oc429_fake_00275718, 0x0027_5718, s07, OVERRIDE_00275718, f_00275718__generated),
        (oc429_fake_002757f0, 0x0027_57f0, s07, OVERRIDE_002757F0, f_002757f0__generated),
        (oc429_fake_00275b98, 0x0027_5b98, s07, OVERRIDE_00275B98, f_00275b98__generated),
        (oc429_fake_00275cf8, 0x0027_5cf8, s07, OVERRIDE_00275CF8, f_00275cf8__generated),
        (oc429_fake_00277450, 0x0027_7450, s07, OVERRIDE_00277450, f_00277450__generated),
        (oc429_fake_002776e0, 0x0027_76e0, s07, OVERRIDE_002776E0, f_002776e0__generated),
        (oc429_fake_00277dd8, 0x0027_7dd8, s07, OVERRIDE_00277DD8, f_00277dd8__generated),
        (oc429_fake_002797a0, 0x0027_97a0, s07, OVERRIDE_002797A0, f_002797a0__generated),
        (oc429_fake_00282338, 0x0028_2338, s07, OVERRIDE_00282338, f_00282338__generated),
        (oc429_fake_00282bf0, 0x0028_2bf0, s07, OVERRIDE_00282BF0, f_00282bf0__generated),
        (oc429_fake_00282c88, 0x0028_2c88, s07, OVERRIDE_00282C88, f_00282c88__generated),
        (oc429_fake_00282cb0, 0x0028_2cb0, s07, OVERRIDE_00282CB0, f_00282cb0__generated),
        (oc429_fake_00283bb8, 0x0028_3bb8, s07, OVERRIDE_00283BB8, f_00283bb8__generated),
        (oc429_fake_00283d28, 0x0028_3d28, s07, OVERRIDE_00283D28, f_00283d28__generated),
        (oc429_fake_00283d70, 0x0028_3d70, s07, OVERRIDE_00283D70, f_00283d70__generated),
        (oc429_fake_00309568, 0x0030_9568, s10, OVERRIDE_00309568, f_00309568__generated),
        (oc429_fake_00317d70, 0x0031_7d70, s10, OVERRIDE_00317D70, f_00317d70__generated),
        (oc429_fake_00317e30, 0x0031_7e30, s10, OVERRIDE_00317E30, f_00317e30__generated),
        (oc429_fake_00317e50, 0x0031_7e50, s10, OVERRIDE_00317E50, f_00317e50__generated),
        (oc429_fake_00317e98, 0x0031_7e98, s10, OVERRIDE_00317E98, f_00317e98__generated),
        (oc429_fake_00318260, 0x0031_8260, s10, OVERRIDE_00318260, f_00318260__generated),
        (oc429_fake_003182d8, 0x0031_82d8, s10, OVERRIDE_003182D8, f_003182d8__generated),
        (oc429_fake_00318448, 0x0031_8448, s10, OVERRIDE_00318448, f_00318448__generated),
        (oc429_fake_003184e8, 0x0031_84e8, s10, OVERRIDE_003184E8, f_003184e8__generated),
        (oc429_fake_00319028, 0x0031_9028, s10, OVERRIDE_00319028, f_00319028__generated),
        (oc429_fake_003190a8, 0x0031_90a8, s10, OVERRIDE_003190A8, f_003190a8__generated),
        (oc429_fake_003284b8, 0x0032_84b8, s10, OVERRIDE_003284B8, f_003284b8__generated),
        (oc429_fake_00328c20, 0x0032_8c20, s10, OVERRIDE_00328C20, f_00328c20__generated),
        (oc429_fake_00328f28, 0x0032_8f28, s10, OVERRIDE_00328F28, f_00328f28__generated),
        (oc429_fake_003581b8, 0x0035_81b8, s11, OVERRIDE_003581B8, f_003581b8__generated),
        (oc429_fake_003a6c68, 0x003a_6c68, s13, OVERRIDE_003A6C68, f_003a6c68__generated),
        (oc429_fake_003a6c98, 0x003a_6c98, s13, OVERRIDE_003A6C98, f_003a6c98__generated),
        (oc429_fake_003a9800, 0x003a_9800, s13, OVERRIDE_003A9800, f_003a9800__generated),
        (oc429_fake_003e2580, 0x003e_2580, s14, OVERRIDE_003E2580, f_003e2580__generated),
        (oc429_fake_003e6448, 0x003e_6448, s14, OVERRIDE_003E6448, f_003e6448__generated),
        (oc429_fake_004166f4, 0x0041_66f4, s15, OVERRIDE_004166F4, f_004166f4__generated),
        (oc429_fake_0041aa88, 0x0041_aa88, s15, OVERRIDE_0041AA88, f_0041aa88__generated),
    }

    /// Set in the child process of the tests that need an empty function
    /// table (every callee then lands in the logging fake).
    pub(crate) const OC429_CHILD_ENV: &str = "SSX3_OC429_CHILD";

    /// Result queue of the module-loader stub: `[head, len, values: u64 ...]`.
    pub(crate) const OC429_LOAD_Q: u32 = DATA + 0x20_1000;

    /// `0x319718` (the IOP module loader): logs the call, then returns the
    /// next queued result (negative = load failed).
    pub(crate) fn oc429_stub_load(c: &mut Cpu) {
        let ret = c.g[RA][0] as u32;
        fakes::fake(c, 0x0031_9718, ret);
        if c.pc != ret {
            return;
        }
        let head = c.bus.read32(OC429_LOAD_Q);
        if head < c.bus.read32(OC429_LOAD_Q + 4) {
            c.bus.write32(OC429_LOAD_Q, head + 1);
            c.g[V0][0] = c.bus.read64(OC429_LOAD_Q + 8 + 8 * head);
        }
    }

    pub(crate) static OC429_STUBS: [FnEntry; 1] = [FnEntry {
        start: 0x0031_9718,
        end: 0x0031_971c,
        f: oc429_stub_load,
    }];

    /// Run test `name` of this module in a child process (the same test
    /// binary, `--exact`) where `body` runs against the stub function table:
    /// a table swap in the shared test process would race with the other
    /// tests' `fresh()`.
    pub(crate) fn oc429_in_child(name: &str, body: fn()) {
        if std::env::var_os(OC429_CHILD_ENV).is_some() {
            return body();
        }
        let path = format!(
            "{}::{name}",
            module_path!().split_once("::").map_or("", |p| p.1)
        );
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([path.as_str(), "--exact", "--test-threads=1", "--nocapture"])
            .env(OC429_CHILD_ENV, "1")
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            out.status.success() && text.contains("1 passed"),
            "child failed:\n{text}"
        );
    }

    /// Queue `n` loader results, each failing (-1) with the given chance.
    pub(crate) fn oc429_load_results(c: &mut Cpu, r: &mut Rng, n: u32) {
        c.bus.write32(OC429_LOAD_Q, 0);
        c.bus.write32(OC429_LOAD_Q + 4, n);
        for i in 0..n {
            let v: u64 = if r.next_u32() % 3 == 0 { u64::MAX } else { 5 };
            c.bus.write64(OC429_LOAD_Q + 8 + 8 * i, v);
        }
    }

    pub(crate) fn oc429_lnm_checked() {
        covered(
            ee::s05::f_00228ee0__generated,
            ssx_load_net_modules,
            100,
            &|c, seed| {
                register_functions(&OC429_STUBS);
                let mut r = machine(c, seed, 0x228ee0, 30);
                c.pc = 0x0022_8ee0;
                oc429_w(c, oc429_gp(0xda4), r.next_u32());
                oc429_load_results(c, &mut r, 20);
            },
        );
    }

    /// `ssx_LoadNetModules`: every combination of failing SMAP / SPDUART
    /// loads (PPPOE, the voice modules and their start/stop), unwinds in any
    /// of the ~25 calls. Runs in a child process whose function table holds
    /// only the loader stub (all other callees are unported).
    #[test]
    fn ssx_load_net_modules_matches() {
        oc429_in_child("ssx_load_net_modules_matches", oc429_lnm_checked);
    }

    pub(crate) const OC1577_SEEDS: u32 = 150;
}
