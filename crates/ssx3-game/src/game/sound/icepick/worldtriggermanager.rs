//! `src/sound/icepick/worldtriggermanager.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;
use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;

use crate::events::back_edge_unwinds;
use crate::events::deliver_event;
use crate::events::deliver_event_here;
use crate::events::event_due;

pub(crate) use crate::game::dirtysock::tagsunk::gp_3;

pub(crate) use crate::game::fe::festatetrophyroom::r;

pub(crate) use crate::game::intersect::worldsphtree::p;

pub(crate) use crate::game::worldpainter::quadtree::oc1052_at;
use crate::guest::Addr;

use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[(
    0x002b_7410,
    world_sound_unlink_emitter,
    "cWorldSound_UnlinkEmitter",
)];

/// Direct-call targets (dossier callees, found by address in `generated/ee`).
pub(crate) mod callee {

    pub(crate) use crate::game::fe::feasyncfile::callee::AUDIO_GET_GAME_MODULE;

    pub(crate) use crate::game::fe::feasyncfile::callee::WORLD_SOUND_GET_TRIGGER_IDS;

    pub(crate) use crate::game::fe::feasyncfile::callee::WORLD_TRIGGER_IS_FLAG4;

    pub(crate) use crate::game::fe::festatetrophyroom::callee::WORLD_TRIGGER_MANAGER_GET_TRIGGER_INFO;
}

/// Cross-shard calls the generator emitted as `call_indirect(c, addr)`: they
/// resolve through the function table like the original's `jal`.
pub(crate) mod table_callee {}

// ---------------------------------------------------------------------------
// World triggers.

// ---------------------------------------------------------------------------
// World sound octree.

// ---------------------------------------------------------------------------
// Helpers.

/// A `gp_2`-relative global.
#[inline(always)]
pub(crate) fn gp_2(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
}

// ---------------------------------------------------------------------------
// World triggers.

// ---------------------------------------------------------------------------
// WorldTriggerManager_FlagAllActive.

// ---------------------------------------------------------------------------
// World trigger manager.

// ---------------------------------------------------------------------------
// World triggers.

// ---------------------------------------------------------------------------
// 0x002b63d0 WorldTriggerManager_GetTriggerInfo
// ---------------------------------------------------------------------------

pub(crate) mod emitter {}

// ---------------------------------------------------------------------------
// cWorldSound_RefreshNearbyEmitters (0x2b75d0)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// WorldTriggerManager_Update (0x2b5d78)

// ------------------------------------------------------- cWorldSound_Update

// ---------------------------------------------------------------------------
// WorldSound_ComputeFalloff (0x002b82b8)

// ---------------------------------------------------------------------------
// 0x002b5f60 WorldTriggerManager_PlayTriggerSound

/// `WorldTriggerManager.triggers` (+0x33c): 8-byte entries `{type, info}`;
/// type 3 is a trigger that never plays.
pub(crate) const WTM_PLAY_TRIGGERS: u32 = 0x33c;

/// `WorldTriggerManager.lastEvent` (+0x328): the last event that played.
pub(crate) const WTM_PLAY_LAST_EVENT: u32 = 0x328;

/// `WorldTriggerManager.triggerCount` (+0x340).
#[cfg(test)]
pub(crate) const WTM_PLAY_TRIGGER_COUNT: u32 = 0x340;

/// The trigger type that is never played.
pub(crate) const WTM_PLAY_TYPE_MUTED: u64 = 3;

// ---------------------------------------------------------------------------
// 0x002b8190 cWorldSound_GetTriggerIds

// ---------------------------------------------------------------------------
// WorldTriggerInstance_Update (0x2b4c38).

/// `WorldTriggerInstance` fields read by `WorldTriggerInstance_Update`.
/// Trigger id (CheckCrossing / WasPlayed key).
pub(crate) const WTI_UPD_ID: u32 = 0x4;

/// Second key of the duplicate check.
pub(crate) const WTI_UPD_KEY: u32 = 0x8;

/// Trigger index in the manager.
pub(crate) const WTI_UPD_INDEX: u32 = 0xc;

/// Volume, a float 0..1 (sent as `volume * 127`).
pub(crate) const WTI_UPD_VOLUME: u32 = 0x10;

/// Non-zero: the sound follows the position at `WTI_UPD_TARGET`.
pub(crate) const WTI_UPD_HAS_TARGET: u32 = 0x14;

/// The tracked position (its address is handed to the voice).
pub(crate) const WTI_UPD_TARGET: u32 = 0x20;

/// The playing handle: -1 = not started, -9999 = nothing playing.
pub(crate) const WTI_UPD_HANDLE: u32 = 0x30;

/// Non-zero: a crowd trigger (type 5), played through the crowd mixer.
pub(crate) const WTI_UPD_CROWD: u32 = 0x38;

/// The owning rider id.
pub(crate) const WTI_UPD_OWNER: u32 = 0x3c;

/// The trigger's sound-bank name (a C string).
pub(crate) const WTI_UPD_BANK_NAME: u32 = 0x40;

/// The sound's bank and sample, kept for restarts.
pub(crate) const WTI_UPD_BANK: u32 = 0x60;

pub(crate) const WTI_UPD_SAMPLE: u32 = 0x64;

/// Handle value: not started yet.
pub(crate) const WTI_UPD_IDLE: u64 = u64::MAX;

/// Handle value: nothing playing (-9999).
pub(crate) const WTI_UPD_NO_HANDLE: u64 = 0xffff_ffff_ffff_d8f1;

/// The world trigger manager pointer (gp-relative).
pub(crate) const WTI_UPD_GP_MANAGER: u32 = 0x21e4;

/// `.lit4` (gp - 0x4548): the fade time `BankMonitor_StopHandle` gets in f12.
pub(crate) const WTI_UPD_GP_FADE: u32 = 0x4548;

/// The empty bank name (`D_004A35A8`).
pub(crate) const WTI_UPD_EMPTY_NAME: u32 = 0x004a_35a8;

/// The trigger type whose bank is loaded on demand.
pub(crate) const WTI_UPD_BANKED_TYPE: u64 = 3;

pub(crate) const WTI_UPD_IS_TYPE5: Callee = Callee {
    addr: 0x002b_5838,
    f: ee::s08::WorldTrigger_IsType5,
};

pub(crate) const WTI_UPD_IS_DUPLICATE_ACTIVE: Callee = Callee {
    addr: 0x002b_66e8,
    f: ee::s08::WorldTriggerManager_IsDuplicateActive,
};

pub(crate) const WTI_UPD_GET_INFO: Callee = Callee {
    addr: 0x002b_5818,
    f: ee::s08::WorldTrigger_GetInfo,
};

pub(crate) const WTI_UPD_RESET: Callee = Callee {
    addr: 0x002b_5898,
    f: ee::s08::WorldTriggerInstance_Reset,
};

pub(crate) const WTI_UPD_COUNT_ACTIVE_OTHERS: Callee = Callee {
    addr: 0x002b_6630,
    f: ee::s08::WorldTriggerManager_CountActiveOthers,
};

pub(crate) const WTI_UPD_GET_NAME: Callee = Callee {
    addr: 0x002b_5878,
    f: ee::s08::WorldTrigger_GetName,
};

pub(crate) const WTI_UPD_LOAD_TRIGGER_BANK: Callee = Callee {
    addr: 0x0029_b818,
    f: ee::s08::SSXAudioSystem_LoadTriggerBank,
};

pub(crate) const WTI_UPD_IS_FLAG4: Callee = Callee {
    addr: 0x002b_67d8,
    f: ee::s08::WorldTriggerManager_IsTriggerFlag4,
};

pub(crate) const WTI_UPD_WAS_PLAYED: Callee = Callee {
    addr: 0x002b_6808,
    f: ee::s08::WorldTriggerManager_WasPlayed,
};

pub(crate) const WTI_UPD_IS_FLAG8: Callee = Callee {
    addr: 0x002b_6988,
    f: ee::s08::WorldTriggerManager_IsTriggerFlag8,
};

pub(crate) const WTI_UPD_CHECK_CROSSING: Callee = Callee {
    addr: 0x002b_69b8,
    f: ee::s08::WorldTriggerManager_CheckCrossing,
};

pub(crate) const WTI_UPD_PUSH_PLAY_PARAMS: Callee = Callee {
    addr: 0x002a_7468,
    f: ee::s08::CrowdAudio_PushPlayParams,
};

pub(crate) const WTI_UPD_ADD_SOURCE: Callee = Callee {
    addr: 0x002a_7678,
    f: ee::s08::CrowdAudio_AddSource,
};

pub(crate) const WTI_UPD_STOP_HANDLE: Callee = Callee {
    addr: 0x002a_d5f0,
    f: ee::s08::BankMonitor_StopHandle,
};

pub(crate) const WTI_UPD_SET_SOURCE_PARAM: Callee = Callee {
    addr: 0x002a_7340,
    f: ee::s08::CrowdAudio_SetSourceParam,
};

pub(crate) const WTI_UPD_FIND_INSTANCE: Callee = Callee {
    addr: 0x002a_d550,
    f: ee::s08::BankMonitor_FindInstance,
};

/// Called through the function table.
pub(crate) const WTI_UPD_GET_AUDIO: u32 = 0x0028_b180;

// SSXAudioSystem_GetInstance
pub(crate) const WTI_UPD_FIND_RIDER: u32 = 0x0028_5d98;

// SSXAudioSystem_FindRider
pub(crate) const WTI_UPD_STRCMP: u32 = 0x0041_65a8;

pub(crate) const WTI_UPD_GAIN_PTR: u32 = 0x0028_7968;

// SSXAudioSystem_GetChannelGainPtr
pub(crate) const WTI_UPD_MEMSET: u32 = 0x0041_6210;

pub(crate) const WTI_UPD_PLAY_PUSHED: u32 = 0x0029_06b8;

// Audio_PlayPushedSound

// ---------------------------------------------------------------------------
// cWorldSound_InsertEmitter (0x2b7318)

pub(crate) const INSERT_EMITTER_BOUNDS: Callee = Callee {
    addr: 0x002b_6cf8,
    f: ee::s08::cWorldSound_ComputeRegionBounds,
};

/// Entry of `cWorldSound_UnlinkEmitter` (the dispatcher's entry `pc`).
pub(crate) const UNLINK_EMITTER_ENTRY: u32 = 0x002b_7410;

/// `cWorldSound_ComputeRegionBounds` (0x2b6cf8).
pub(crate) const WS_COMPUTE_REGION_BOUNDS: Callee = Callee {
    addr: 0x002b_6cf8,
    f: ee::s08::cWorldSound_ComputeRegionBounds,
};

/// `cWorldSound_RemoveEmitter` (0x2b77c0).
pub(crate) const WS_REMOVE_EMITTER: Callee = Callee {
    addr: 0x002b_77c0,
    f: ee::s08::cWorldSound_RemoveEmitter,
};

/// `void cWorldSound_UnlinkEmitter(self, e)` (0x2b7410): takes emitter `e` out of
/// the world-sound grid cell (and frees the cell's list when `e` was its last
/// instance) and removes it from the overlap list. A null `e` does nothing.
/// Written as the generated dispatcher's normal entry; any other `pc` (a resume
/// after an unwound callee or event) runs the generated body.
pub fn world_sound_unlink_emitter(c: &mut Cpu) {
    if c.pc != UNLINK_EMITTER_ENTRY {
        return world_sound_unlink_emitter_resume(c);
    }
    guest(c, unlink_emitter_body);
}

/// Native resume of `world_sound_unlink_emitter` (converted from the `generated` body): any entry
/// other than 0x002b7410, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn world_sound_unlink_emitter_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x002b7410 => {
                    c.cycles += 8;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x90));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.g[S1][0] = c.g[A1][0];
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.g[S2][0] = c.g[A0][0];
                    let t = c.g[S1][0] == 0u64;
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x50), c.g[RA][0]);
                    if t {
                        pc = 0x002b75b4;
                        continue;
                    }
                    pc = 0x002b7430;
                    continue;
                }
                0x002b7430 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
                    let t = c.g[V0][0] == 0u64;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
                    if t {
                        pc = 0x002b75b8;
                        continue;
                    }
                    pc = 0x002b743c;
                    continue;
                }
                0x002b743c => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
                    let t = c.g[V1][0] == 0u64;
                    c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    if t {
                        pc = 0x002b75b8;
                        continue;
                    }
                    pc = 0x002b744c;
                    continue;
                }
                0x002b744c => {
                    c.cycles += 50;
                    c.g[RA][0] = sx(0x002b7454);
                    c.g[A2][0] = c.g[SP][0];
                    Callee {
                        addr: 0x002b6cf8,
                        f: ee::s08::cWorldSound_ComputeRegionBounds,
                    }
                    .call(c, 0x002b7454)?;
                    c.g[RA][0] = sx(0x002b745c);
                    call_ptr(c, 0x0028b1c8, 0x002b745c)?;
                    c.lwc1(6, c.g[SP][0] as u32);
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
                    c.lwc1(5, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0x14));
                    c.lwc1(4, (c.g[SP][0] as u32).wrapping_add(0x18));
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 0);
                    c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x20));
                    c.swc1(6, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x24));
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x28));
                    c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x34));
                    c.swc1(4, (c.g[SP][0] as u32).wrapping_add(0x38));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x3c));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x2c));
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xa0));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.g[RA][0] = sx(0x002b74b8);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0xa0), c.g[V0][0]);
                    call_ptr(c, 0x00328f28, 0x002b74b8)?;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x44));
                    c.g[A3][0] = 0xffffffffffffffff;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x50));
                    c.g[V0][0] = ((c.g[A3][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4c));
                    if c.g[V0][0] != 0 {
                        c.g[V1][0] = c.g[S0][0];
                    }
                    c.g[A0][0] = ((c.g[A3][0] as i64) < (c.g[A0][0] as i64)) as u64;
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x28));
                    c.g[A3][0] = ((c.g[A3][0] as i64) < (c.g[A1][0] as i64)) as u64;
                    if c.g[A0][0] != 0 {
                        c.g[V0][0] = c.g[V1][0];
                    }
                    c.g[A1][0] = 0x2;
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x14));
                    c.g[A2][0] = c.g[S1][0];
                    if c.g[A3][0] != 0 {
                        c.g[S0][0] = c.g[V0][0];
                    }
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x002b7504);
                    c.g[T0][0] = c.g[S0][0];
                    call_ptr(c, 0x003284b8, 0x002b7504)?;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x002b7594;
                        continue;
                    }
                    pc = 0x002b7514;
                    continue;
                }
                0x002b7514 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x002b7594;
                        continue;
                    }
                    pc = 0x002b7520;
                    continue;
                }
                0x002b7520 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x002b7594;
                        continue;
                    }
                    pc = 0x002b752c;
                    continue;
                }
                0x002b752c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc));
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x002b7594;
                        continue;
                    }
                    pc = 0x002b7538;
                    continue;
                }
                0x002b7538 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x10));
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x002b7594;
                        continue;
                    }
                    pc = 0x002b7544;
                    continue;
                }
                0x002b7544 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x14));
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x002b7594;
                        continue;
                    }
                    pc = 0x002b7550;
                    continue;
                }
                0x002b7550 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x18));
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x002b7594;
                        continue;
                    }
                    pc = 0x002b755c;
                    continue;
                }
                0x002b755c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1c));
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                    if t {
                        pc = 0x002b7570;
                        continue;
                    }
                    pc = 0x002b7568;
                    continue;
                }
                0x002b7568 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x002b7594;
                        continue;
                    }
                    pc = 0x002b7570;
                    continue;
                }
                0x002b7570 => {
                    c.cycles += 2;
                    c.g[A0][0] = 0u64;
                    pc = 0x002b7578;
                    continue;
                }
                0x002b7578 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[V0][0] != 0u64;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    if t {
                        if back_edge_unwinds(c, 0x002b7568) {
                            return Ok(());
                        }
                        pc = 0x002b7568;
                        continue;
                    }
                    pc = 0x002b7584;
                    continue;
                }
                0x002b7584 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[A0][0] as i64) < 3i64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4));
                    if t {
                        if back_edge_unwinds(c, 0x002b7578) {
                            return Ok(());
                        }
                        pc = 0x002b7578;
                        continue;
                    }
                    pc = 0x002b7590;
                    continue;
                }
                0x002b7590 => {
                    c.cycles += 1;
                    c.g[V0][0] = 0x1;
                    pc = 0x002b7594;
                    continue;
                }
                0x002b7594 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = c.g[S2][0];
                    if t {
                        pc = 0x002b75ac;
                        continue;
                    }
                    pc = 0x002b759c;
                    continue;
                }
                0x002b759c => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002b75a4);
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    call_ptr(c, 0x00317e50, 0x002b75a4)?;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x10), 0u64);
                    c.g[A0][0] = c.g[S2][0];
                    pc = 0x002b75ac;
                    continue;
                }
                0x002b75ac => {
                    c.cycles += 2;
                    c.g[RA][0] = sx(0x002b75b4);
                    c.g[A1][0] = c.g[S1][0];
                    Callee {
                        addr: 0x002b77c0,
                        f: ee::s08::cWorldSound_RemoveEmitter,
                    }
                    .call(c, 0x002b75b4)?;
                    pc = 0x002b75b4;
                    continue;
                }
                0x002b75b4 => {
                    c.cycles += 1;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
                    pc = 0x002b75b8;
                    continue;
                }
                0x002b75b8 => {
                    c.cycles += 5;
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x50));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x002b7410, 0x002b75cc);
                    return Ok(());
                }
            }
        }
    });
}

pub(crate) fn unlink_emitter_body(c: &mut Cpu) -> Flow {
    c.cycles += 8;
    let f = Frame::open(c, 0x90);
    f.save(c, S1, 0x70);
    f.save(c, S2, 0x60);
    c.g[S1][0] = c.g[A1][0];
    f.save(c, S0, 0x80);
    c.g[S2][0] = c.g[A0][0];
    let null_e = c.g[S1][0] == 0;
    f.save_ra(c, 0x50);
    if null_e {
        return unlink_emitter_exit_full(c, f);
    }
    // 0x2b7430: the grid cell of the emitter.
    c.cycles += 3;
    let cell = oc1052_at(c, S1, 0xc).lw(c);
    c.g[V0][0] = cell;
    let no_cell = cell == 0;
    f.restore(c, S0, 0x80);
    if no_cell {
        return unlink_emitter_exit(c, f);
    }
    // 0x2b743c: the cell's first list entry.
    c.cycles += 4;
    let first = oc1052_at(c, S1, 0x10).lw(c);
    c.g[V0][0] = first;
    c.g[V1][0] = oc1052_at(c, V0, 4).lw(c);
    let no_entry = c.g[V1][0] == 0;
    c.g[A3][0] = sx(sp(c).wrapping_add(0x10));
    if no_entry {
        return unlink_emitter_exit(c, f);
    }
    // 0x2b744c: bounds of the emitter, then the audio and world calls.
    c.cycles += 50;
    c.g[A2][0] = c.g[SP][0];
    WS_COMPUTE_REGION_BOUNDS.call(c, 0x002b_7454)?;
    call_ptr(c, 0x0028_b1c8, 0x002b_745c)?;
    c.lwc1(6, sp(c));
    c.g[A0][0] = sx(sp(c).wrapping_add(0x40));
    c.lwc1(5, sp(c).wrapping_add(4));
    c.g[A1][0] = sx(sp(c).wrapping_add(0x20));
    c.lwc1(1, sp(c).wrapping_add(8));
    c.lwc1(2, sp(c).wrapping_add(0x10));
    c.lwc1(3, sp(c).wrapping_add(0x14));
    c.lwc1(4, sp(c).wrapping_add(0x18));
    c.g[AT][0] = 0x3f80_0000;
    c.mtc1(AT, 0);
    c.g[S0][0] = oc1052_at(c, V0, 0x20).lw(c);
    c.swc1(6, sp(c).wrapping_add(0x20));
    c.swc1(5, sp(c).wrapping_add(0x24));
    c.swc1(1, sp(c).wrapping_add(0x28));
    c.swc1(2, sp(c).wrapping_add(0x30));
    c.swc1(3, sp(c).wrapping_add(0x34));
    c.swc1(4, sp(c).wrapping_add(0x38));
    c.swc1(0, sp(c).wrapping_add(0x3c));
    c.swc1(0, sp(c).wrapping_add(0x2c));
    let count = oc1052_at(c, S0, 0xa0).lw(c);
    let count = sx((count as u32).wrapping_add(1));
    c.g[V0][0] = count;
    oc1052_at(c, S0, 0xa0).sw(c, count);
    call_ptr(c, 0x0032_8f28, 0x002b_74b8)?;
    // 0x2b74b8: which of the two candidate cells the emitter belongs to.
    c.g[V0][0] = oc1052_at(c, SP, 0x44).lw(c);
    c.g[A3][0] = u64::MAX;
    c.g[A0][0] = oc1052_at(c, SP, 0x48).lw(c);
    c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x50));
    c.g[V0][0] = ((c.g[A3][0] as i64) < (c.g[V0][0] as i64)) as u64;
    c.g[A1][0] = oc1052_at(c, SP, 0x4c).lw(c);
    if c.g[V0][0] != 0 {
        c.g[V1][0] = c.g[S0][0];
    }
    c.g[A0][0] = ((c.g[A3][0] as i64) < (c.g[A0][0] as i64)) as u64;
    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x28));
    c.g[A3][0] = ((c.g[A3][0] as i64) < (c.g[A1][0] as i64)) as u64;
    if c.g[A0][0] != 0 {
        c.g[V0][0] = c.g[V1][0];
    }
    c.g[A1][0] = 2;
    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x14));
    c.g[A2][0] = c.g[S1][0];
    if c.g[A3][0] != 0 {
        c.g[S0][0] = c.g[V0][0];
    }
    c.g[A0][0] = oc1052_at(c, S0, 0x10).lw(c);
    c.g[A3][0] = sx(sp(c).wrapping_add(0x40));
    c.g[T0][0] = c.g[S0][0];
    call_ptr(c, 0x0032_84b8, 0x002b_7504)?;
    // 0x2b7504 .. 0x2b755c: is any of the cell's six slots in use?
    c.g[V1][0] = oc1052_at(c, S0, 0x10).lw(c);
    c.g[V0][0] = oc1052_at(c, V1, 0).lw(c);
    let mut busy = c.g[V0][0] != 0;
    c.g[V0][0] = 0;
    if !busy {
        for off in [4u32, 8, 0xc, 0x10, 0x14, 0x18] {
            c.cycles += 3;
            c.g[V0][0] = oc1052_at(c, V1, off).lw(c);
            busy = c.g[V0][0] != 0;
            c.g[V0][0] = 0;
            if busy {
                break;
            }
        }
    }
    // Slot-scan tail: 0x2b755c (the last slot, then the walk over the rest).
    let mut walk = false;
    if !busy {
        c.cycles += 3;
        c.g[V0][0] = oc1052_at(c, V1, 0x1c).lw(c);
        let last_empty = c.g[V0][0] == 0;
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
        if last_empty {
            walk = true;
        } else {
            c.cycles += 2;
            c.g[V0][0] = 0;
        }
    }
    // 0x2b7570 .. 0x2b7590: walk the remaining slots, four at a time.
    if walk {
        c.cycles += 2;
        c.g[A0][0] = 0;
        loop {
            c.cycles += 3;
            c.g[V0][0] = oc1052_at(c, V1, 0).lw(c);
            let used = c.g[V0][0] != 0;
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(1));
            if used {
                if event_due(c) && deliver_event(c, 0x002b_7568) {
                    return Ok(());
                }
                c.cycles += 2;
                c.g[V0][0] = 0;
                break;
            }
            c.cycles += 3;
            c.g[V0][0] = ((c.g[A0][0] as i64) < 3) as u64;
            let more = c.g[V0][0] != 0;
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(4));
            if more {
                if event_due(c) && deliver_event(c, 0x002b_7578) {
                    return Ok(());
                }
                continue;
            }
            c.cycles += 1;
            c.g[V0][0] = 1;
            break;
        }
    }
    // 0x2b7594: the cell is empty when V0 is 1: free its list.
    c.cycles += 2;
    let cell_empty = c.g[V0][0] != 0;
    c.g[A0][0] = c.g[S2][0];
    if cell_empty {
        c.cycles += 4;
        c.g[A0][0] = oc1052_at(c, S0, 0x10).lw(c);
        call_ptr(c, 0x0031_7e50, 0x002b_75a4)?;
        oc1052_at(c, S0, 0x10).sw(c, 0);
        c.g[A0][0] = c.g[S2][0];
    }
    // 0x2b75ac: unlink the emitter from the overlap list.
    c.cycles += 2;
    c.g[A1][0] = c.g[S1][0];
    WS_REMOVE_EMITTER.call(c, 0x002b_75b4)?;
    unlink_emitter_exit_full(c, f)
}

/// 0x2b75b4: restore `s0`, then the common epilogue.
pub(crate) fn unlink_emitter_exit_full(c: &mut Cpu, f: Frame) -> Flow {
    c.cycles += 1;
    f.restore(c, S0, 0x80);
    unlink_emitter_exit(c, f)
}

/// 0x2b75b8: restore `s1`, `s2` and `ra`, pop the frame.
pub(crate) fn unlink_emitter_exit(c: &mut Cpu, f: Frame) -> Flow {
    c.cycles += 5;
    f.restore(c, S1, 0x70);
    f.restore(c, S2, 0x60);
    f.restore_ra(c, 0x50);
    f.close(c);
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::events::driven;

    use crate::difftest::fakes;

    use crate::difftest::fakes::machine;

    use crate::difftest::scramble;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    pub(crate) use crate::game::fe::feasyncfile::tests::alloc_base_setup;

    pub(crate) use crate::game::fe::feasyncfile::tests::SEEDS_13 as SEEDS_7;

    pub(crate) use crate::game::fe::festatetrophyroom::tests::belib;
    pub(crate) use crate::game::fe::festatetrophyroom::tests::w;

    pub(crate) use crate::game::movie::movieplayer::tests::W;

    use ssx3_ee as ee;

    // -----------------------------------------------------------------------
    // Looping helpers.

    driven!(gen_flag_all_active, ssx3_ee::s08::f_002b6a68__generated);

    // ----------------------------------------------------------- triggers

    // -- 0x002b63d0 WorldTriggerManager_GetTriggerInfo ------------------

    // -- 0x002b8190 cWorldSound_GetTriggerIds --------------------------------

    driven!(oc325_gen_trigger_ids, ee::s08::f_002b8190__generated);

    use crate::difftest::fakes::fake;
    use crate::difftest::fakes::fall_back;
    use crate::difftest::fakes::hook;
    use crate::difftest::fakes::LOG_UNWIND_AT;
    use crate::game::sound::soundsys::tests::audio;
    use std::sync::atomic::AtomicUsize;

    /// Fake control block: gate word, strcmp call count, results per callee
    /// (`+0x10 + 4 k`), the info record GetInfo writes (`+0x80`).
    pub(crate) const OC359_CTRL: u32 = DATA + 0x28_3000;

    pub(crate) const OC359_MAGIC: u32 = 0x0c35_9a11;

    pub(crate) const OC359_SELF: u32 = DATA + 0x28_0000;

    pub(crate) const OC359_RIDER: u32 = DATA + 0x28_1000;

    pub(crate) const OC359_SOUND: u32 = DATA + 0x28_2000;

    pub(crate) const OC359_MGR: u32 = DATA + 0x28_4000;

    pub(crate) const OC359_IS_TYPE5: u32 = 0;

    pub(crate) const OC359_IS_DUPLICATE: u32 = 1;

    pub(crate) const OC359_GET_INFO: u32 = 2;

    pub(crate) const OC359_FIND_RIDER: u32 = 3;

    pub(crate) const OC359_COUNT_OTHERS: u32 = 4;

    pub(crate) const OC359_STRCMP: u32 = 5;

    pub(crate) const OC359_GET_NAME: u32 = 6;

    pub(crate) const OC359_FLAG4: u32 = 7;

    pub(crate) const OC359_WAS_PLAYED: u32 = 8;

    pub(crate) const OC359_FLAG8: u32 = 9;

    pub(crate) const OC359_CROSSING: u32 = 10;

    pub(crate) const OC359_PUSH_PARAMS: u32 = 11;

    pub(crate) const OC359_STOP_HANDLE: u32 = 12;

    pub(crate) const OC359_SET_PARAM: u32 = 13;

    pub(crate) const OC359_FIND_INSTANCE: u32 = 14;

    /// strcmp after the first call (inside LoadTriggerBank and below).
    pub(crate) const OC359_STRCMP_LATER: u32 = 15;

    /// A gated fake: logs the call (`fakes::fake`), then returns the result
    /// the fixture scripted for this callee; GetInfo also writes the info
    /// record through its three pointer arguments.
    pub(crate) fn oc359_fake_call(c: &mut Cpu, addr: u32, slot: u32) {
        let record = [c.g[A2][0] as u32, c.g[A3][0] as u32, c.g[T0][0] as u32];
        let ra = c.g[RA][0] as u32;
        fake(c, addr, ra);
        if c.pc != ra {
            return;
        }
        let mut slot = slot;
        if slot == OC359_STRCMP {
            let n = c.bus.read32(OC359_CTRL + 4);
            c.bus.write32(OC359_CTRL + 4, n + 1);
            if n > 0 {
                slot = OC359_STRCMP_LATER;
            }
        }
        c.g[V0][0] = sx(c.bus.read32(OC359_CTRL + 0x10 + 4 * slot));
        if slot == OC359_GET_INFO {
            for (i, p) in record.into_iter().enumerate() {
                let v = c.bus.read32(OC359_CTRL + 0x80 + 4 * i as u32);
                c.bus.write32(p, v);
            }
        }
    }

    macro_rules! oc359_fake {
        ($name:ident, $prev:ident, $addr:expr, $slot:expr, $gen:path) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $name(c: &mut Cpu) {
                if c.bus.read32(OC359_CTRL) != OC359_MAGIC {
                    return fall_back(c, &$prev, $gen);
                }
                oc359_fake_call(c, $addr, $slot);
            }
        };
    }

    oc359_fake!(
        oc359_fake_is_type5,
        OC359_PREV_IS_TYPE5,
        0x002b_5838,
        OC359_IS_TYPE5,
        ee::s08::f_002b5838__generated
    );

    oc359_fake!(
        oc359_fake_is_duplicate,
        OC359_PREV_IS_DUPLICATE,
        0x002b_66e8,
        OC359_IS_DUPLICATE,
        ee::s08::f_002b66e8__generated
    );

    oc359_fake!(
        oc359_fake_get_info,
        OC359_PREV_GET_INFO,
        0x002b_5818,
        OC359_GET_INFO,
        ee::s08::f_002b5818__generated
    );

    oc359_fake!(
        oc359_fake_find_rider,
        OC359_PREV_FIND_RIDER,
        0x0028_5d98,
        OC359_FIND_RIDER,
        ee::s07::f_00285d98__generated
    );

    oc359_fake!(
        oc359_fake_count_others,
        OC359_PREV_COUNT_OTHERS,
        0x002b_6630,
        OC359_COUNT_OTHERS,
        ee::s08::f_002b6630__generated
    );

    oc359_fake!(
        oc359_fake_strcmp,
        OC359_PREV_STRCMP,
        0x0041_65a8,
        OC359_STRCMP,
        ee::s15::f_004165a8__generated
    );

    oc359_fake!(
        oc359_fake_get_name,
        OC359_PREV_GET_NAME,
        0x002b_5878,
        OC359_GET_NAME,
        ee::s08::f_002b5878__generated
    );

    oc359_fake!(
        oc359_fake_flag4,
        OC359_PREV_FLAG4,
        0x002b_67d8,
        OC359_FLAG4,
        ee::s08::f_002b67d8__generated
    );

    oc359_fake!(
        oc359_fake_was_played,
        OC359_PREV_WAS_PLAYED,
        0x002b_6808,
        OC359_WAS_PLAYED,
        ee::s08::f_002b6808__generated
    );

    oc359_fake!(
        oc359_fake_flag8,
        OC359_PREV_FLAG8,
        0x002b_6988,
        OC359_FLAG8,
        ee::s08::f_002b6988__generated
    );

    oc359_fake!(
        oc359_fake_crossing,
        OC359_PREV_CROSSING,
        0x002b_69b8,
        OC359_CROSSING,
        ee::s08::f_002b69b8__generated
    );

    oc359_fake!(
        oc359_fake_push_params,
        OC359_PREV_PUSH_PARAMS,
        0x002a_7468,
        OC359_PUSH_PARAMS,
        ee::s08::f_002a7468__generated
    );

    oc359_fake!(
        oc359_fake_stop_handle,
        OC359_PREV_STOP_HANDLE,
        0x002a_d5f0,
        OC359_STOP_HANDLE,
        ee::s08::f_002ad5f0__generated
    );

    oc359_fake!(
        oc359_fake_set_param,
        OC359_PREV_SET_PARAM,
        0x002a_7340,
        OC359_SET_PARAM,
        ee::s08::f_002a7340__generated
    );

    oc359_fake!(
        oc359_fake_find_instance,
        OC359_PREV_FIND_INSTANCE,
        0x002a_d550,
        OC359_FIND_INSTANCE,
        ee::s08::f_002ad550__generated
    );

    pub(crate) fn oc359_hook_all() {
        use std::ptr::addr_of_mut;
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002B5838),
            oc359_fake_is_type5,
            &OC359_PREV_IS_TYPE5,
        );
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002B66E8),
            oc359_fake_is_duplicate,
            &OC359_PREV_IS_DUPLICATE,
        );
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002B5818),
            oc359_fake_get_info,
            &OC359_PREV_GET_INFO,
        );
        hook(
            addr_of_mut!(ee::s07::OVERRIDE_00285D98),
            oc359_fake_find_rider,
            &OC359_PREV_FIND_RIDER,
        );
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002B6630),
            oc359_fake_count_others,
            &OC359_PREV_COUNT_OTHERS,
        );
        hook(
            addr_of_mut!(ee::s15::OVERRIDE_004165A8),
            oc359_fake_strcmp,
            &OC359_PREV_STRCMP,
        );
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002B5878),
            oc359_fake_get_name,
            &OC359_PREV_GET_NAME,
        );
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002B67D8),
            oc359_fake_flag4,
            &OC359_PREV_FLAG4,
        );
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002B6808),
            oc359_fake_was_played,
            &OC359_PREV_WAS_PLAYED,
        );
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002B6988),
            oc359_fake_flag8,
            &OC359_PREV_FLAG8,
        );
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002B69B8),
            oc359_fake_crossing,
            &OC359_PREV_CROSSING,
        );
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002A7468),
            oc359_fake_push_params,
            &OC359_PREV_PUSH_PARAMS,
        );
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002AD5F0),
            oc359_fake_stop_handle,
            &OC359_PREV_STOP_HANDLE,
        );
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002A7340),
            oc359_fake_set_param,
            &OC359_PREV_SET_PARAM,
        );
        hook(
            addr_of_mut!(ee::s08::OVERRIDE_002AD550),
            oc359_fake_find_instance,
            &OC359_PREV_FIND_INSTANCE,
        );
    }

    /// The audio test world (real `GetInstance`, memset, gain lookup,
    /// `LoadTriggerBank` on its bank-state path, `CrowdAudio_AddSource` with
    /// no crowd mixer, `Audio_PlayPushedSound` with no bank), the trigger
    /// manager queries and the crowd/bank-monitor calls faked with scripted
    /// results, and an instance not started (half the seeds), silent
    /// (-9999) or playing.
    pub(crate) fn oc359_update_setup(c: &mut Cpu, seed: u32) {
        let mut r = audio::world(c, seed, 0x2b_4c38, 0x002b_4c38);
        c.bus.write32(GAME_GP + 0x410, audio::SYS); // SSXAudioSystem_GetInstance
        c.bus.write32(GAME_GP + WTI_UPD_GP_MANAGER, OC359_MGR);
        c.bus.write32(audio::SYS + 0x18, 0); // no crowd mixer: AddSource returns -1
        if seed % 5 == 0 {
            c.bus.write32(LOG_UNWIND_AT, r.next_u32() % 12);
        }
        // Scripted callee results.
        c.bus.write32(OC359_CTRL, OC359_MAGIC);
        c.bus.write32(OC359_CTRL + 4, 0);
        let owner = r.next_u32() % 4;
        let results: [u32; 16] = [
            r.next_u32() % 2,                                       // IsType5
            (r.next_u32() % 5 == 0) as u32,                         // IsDuplicateActive
            (r.next_u32() % 8 != 0) as u32,                         // GetInfo
            OC359_RIDER,                                            // FindRider
            [0, 0, 0, u32::MAX, 1, 5][(r.next_u32() % 6) as usize], // CountActiveOthers
            r.next_u32() % 2,                                       // strcmp (bank name vs "")
            (r.next_u32() % 5 != 0) as u32,                         // GetName
            r.next_u32() % 2,                                       // IsTriggerFlag4
            (r.next_u32() % 4 != 0) as u32,                         // WasPlayed
            (r.next_u32() % 3 != 0) as u32,                         // IsTriggerFlag8
            (r.next_u32() % 4 != 0) as u32,                         // CheckCrossing
            r.next_u32(),                                           // PushPlayParams
            r.next_u32(),                                           // StopHandle
            r.next_u32(),                                           // SetSourceParam
            if r.next_u32() % 3 == 0 {
                0
            } else {
                OC359_SOUND
            }, // FindInstance
            0,                                                      // strcmp later: same bank
        ];
        for (k, v) in results.into_iter().enumerate() {
            c.bus.write32(OC359_CTRL + 0x10 + 4 * k as u32, v);
        }
        // The info record: type (3 = bank-loaded), sample, deferred flag.
        let kind = if r.next_u32() % 2 == 0 {
            3
        } else {
            r.next_u32() % 3
        };
        c.bus.write32(OC359_CTRL + 0x80, kind);
        c.bus.write32(OC359_CTRL + 0x84, r.next_u32() % 0x100);
        c.bus.write32(
            OC359_CTRL + 0x88,
            if r.next_u32() % 6 == 0 {
                r.next_u32() | 1
            } else {
                0
            },
        );
        // LoadTriggerBank's bank state for type 3: loaded (1), failed (2, -1).
        c.bus.write32(
            audio::TABLES + 0x1180 + 3 * 0x60,
            [1, 1, 1, 2, u32::MAX][(r.next_u32() % 5) as usize],
        );
        // The owning rider.
        c.bus.write32(
            OC359_RIDER + 0x870,
            if r.next_u32() % 5 == 0 {
                owner ^ 1
            } else {
                owner
            },
        );
        // The instance.
        let s = OC359_SELF;
        c.bus.write32(s + WTI_UPD_ID, r.next_u32() % 16);
        c.bus.write32(s + WTI_UPD_KEY, r.next_u32() % 16);
        c.bus.write32(s + WTI_UPD_INDEX, r.next_u32() % 16);
        let volume = match r.next_u32() % 6 {
            0 => 0xbf00_0000, // -0.5
            1 => 0x3f80_0000, // 1.0
            2 => 0x3fc0_0000, // 1.5
            3 => 0,
            _ => r.f32(1.0),
        };
        c.bus.write32(s + WTI_UPD_VOLUME, volume);
        c.bus.write32(s + WTI_UPD_HAS_TARGET, r.next_u32() % 2);
        let handle = if seed % 2 == 0 {
            u32::MAX
        } else if (seed / 2) % 3 == 0 {
            WTI_UPD_NO_HANDLE as u32
        } else {
            r.next_u32() % 0x40
        };
        c.bus.write32(s + WTI_UPD_HANDLE, handle);
        c.bus.write32(s + WTI_UPD_CROWD, r.next_u32() % 2);
        c.bus.write32(s + WTI_UPD_OWNER, owner);
        c.bus.write32(s + WTI_UPD_BANK_NAME, 0x6b6e_6162); // "bank"
        c.bus.write32(s + WTI_UPD_BANK_NAME + 4, 0);
        c.bus.write32(s + WTI_UPD_BANK, r.next_u32() % 4);
        c.bus.write32(s + WTI_UPD_SAMPLE, r.next_u32() % 0x100);
        c.g[A0][0] = sx(s);
    }

    use crate::difftest::fakes::covered;

    pub(crate) use crate::game::ai::rider::tests::OC396_CTRL;
    pub(crate) use crate::game::ai::rider::tests::OC396_MAGIC;
    use std::ptr::addr_of_mut;

    pub(crate) use crate::game::ai::rider::tests::oc396_fake;
    pub(crate) use crate::game::ai::rider::tests::oc396_fake_call;

    oc396_fake!(
        oc396_fake_spatial_key,
        OC396_PREV_SPATIAL_KEY,
        0x0032_8f28,
        ee::s10::f_00328f28__generated
    );

    oc396_fake!(
        oc396_fake_spatial_insert,
        OC396_PREV_SPATIAL_INSERT,
        0x0032_8c20,
        ee::s10::f_00328c20__generated
    );

    pub(crate) use crate::game::fe::festatetrophyroom::tests::OC784_CTRL;
    pub(crate) use crate::game::fe::festatetrophyroom::tests::OC784_MAGIC;

    pub(crate) use crate::game::fe::ovtemplatedialog::tests::oc784_mail;

    /// The "first n calls return 1" counter of the fake for `addr`.
    pub(crate) fn oc784_count(addr: u32) -> u32 {
        DATA + 0x30_4000 + (addr & 0xffc)
    }

    /// The fake callee: logs the call like `fakes::fake_call`, then returns the
    /// forced result of its mailbox (or 1 while its counter runs) unless it
    /// unwound.
    pub(crate) fn oc784_fake_call(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let mail = c.bus.read32(oc784_mail(addr));
        let count = c.bus.read32(oc784_count(addr));
        if count > 0 {
            c.bus.write32(oc784_count(addr), count - 1);
        }
        fakes::fake_call(c, addr);
        if c.pc == ra {
            if count > 0 {
                c.g[V0][0] = 1;
            } else if mail != 0 {
                c.g[V0][0] = match mail {
                    1 => 0,
                    m => (m - 3) as u64,
                };
            }
        }
    }

    macro_rules! oc784_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC784_CTRL) != OC784_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc784_fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc784_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc784_fakes!(
        (
            oc784_fk_14dc80,
            OC784_PREV_0014DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            oc784_fk_14dd58,
            OC784_PREV_0014DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            oc784_fk_227f80,
            OC784_PREV_00227F80,
            ee::s05::OVERRIDE_00227F80,
            ee::s05::f_00227f80__generated,
            0x0022_7f80
        ),
        (
            oc784_fk_152948,
            OC784_PREV_00152948,
            ee::s01::OVERRIDE_00152948,
            ee::s01::f_00152948__generated,
            0x0015_2948
        ),
        (
            oc784_fk_1d9948,
            OC784_PREV_001D9948,
            ee::s04::OVERRIDE_001D9948,
            ee::s04::f_001d9948__generated,
            0x001d_9948
        ),
        (
            oc784_fk_23ca28,
            OC784_PREV_0023CA28,
            ee::s06::OVERRIDE_0023CA28,
            ee::s06::f_0023ca28__generated,
            0x0023_ca28
        ),
        (
            oc784_fk_152688,
            OC784_PREV_00152688,
            ee::s01::OVERRIDE_00152688,
            ee::s01::f_00152688__generated,
            0x0015_2688
        ),
        (
            oc784_fk_14e048,
            OC784_PREV_0014E048,
            ee::s01::OVERRIDE_0014E048,
            ee::s01::f_0014e048__generated,
            0x0014_e048
        ),
        (
            oc784_fk_152ba8,
            OC784_PREV_00152BA8,
            ee::s01::OVERRIDE_00152BA8,
            ee::s01::f_00152ba8__generated,
            0x0015_2ba8
        ),
        (
            oc784_fk_2ade88,
            OC784_PREV_002ADE88,
            ee::s08::OVERRIDE_002ADE88,
            ee::s08::f_002ade88__generated,
            0x002a_de88
        ),
        (
            oc784_fk_317e30,
            OC784_PREV_00317E30,
            ee::s10::OVERRIDE_00317E30,
            ee::s10::f_00317e30__generated,
            0x0031_7e30
        ),
        (
            oc784_fk_2ab9e0,
            OC784_PREV_002AB9E0,
            ee::s08::OVERRIDE_002AB9E0,
            ee::s08::f_002ab9e0__generated,
            0x002a_b9e0
        ),
        (
            oc784_fk_2ad848,
            OC784_PREV_002AD848,
            ee::s08::OVERRIDE_002AD848,
            ee::s08::f_002ad848__generated,
            0x002a_d848
        ),
        (
            oc784_fk_39fe00,
            OC784_PREV_0039FE00,
            ee::s13::OVERRIDE_0039FE00,
            ee::s13::f_0039fe00__generated,
            0x0039_fe00
        ),
        (
            oc784_fk_2b3eb0,
            OC784_PREV_002B3EB0,
            ee::s08::OVERRIDE_002B3EB0,
            ee::s08::f_002b3eb0__generated,
            0x002b_3eb0
        ),
        (
            oc784_fk_2a77f8,
            OC784_PREV_002A77F8,
            ee::s08::OVERRIDE_002A77F8,
            ee::s08::f_002a77f8__generated,
            0x002a_77f8
        ),
        (
            oc784_fk_2a7c68,
            OC784_PREV_002A7C68,
            ee::s08::OVERRIDE_002A7C68,
            ee::s08::f_002a7c68__generated,
            0x002a_7c68
        ),
        (
            oc784_fk_2a7a20,
            OC784_PREV_002A7A20,
            ee::s08::OVERRIDE_002A7A20,
            ee::s08::f_002a7a20__generated,
            0x002a_7a20
        ),
        (
            oc784_fk_41aa88,
            OC784_PREV_0041AA88,
            ee::s15::OVERRIDE_0041AA88,
            ee::s15::f_0041aa88__generated,
            0x0041_aa88
        ),
        (
            oc784_fk_2a7ff8,
            OC784_PREV_002A7FF8,
            ee::s08::OVERRIDE_002A7FF8,
            ee::s08::f_002a7ff8__generated,
            0x002a_7ff8
        ),
        (
            oc784_fk_2b3ee8,
            OC784_PREV_002B3EE8,
            ee::s08::OVERRIDE_002B3EE8,
            ee::s08::f_002b3ee8__generated,
            0x002b_3ee8
        ),
        (
            oc784_fk_2a7f90,
            OC784_PREV_002A7F90,
            ee::s08::OVERRIDE_002A7F90,
            ee::s08::f_002a7f90__generated,
            0x002a_7f90
        ),
        (
            oc784_fk_4165a8,
            OC784_PREV_004165A8,
            ee::s15::OVERRIDE_004165A8,
            ee::s15::f_004165a8__generated,
            0x0041_65a8
        ),
        (
            oc784_fk_2a7890,
            OC784_PREV_002A7890,
            ee::s08::OVERRIDE_002A7890,
            ee::s08::f_002a7890__generated,
            0x002a_7890
        ),
        (
            oc784_fk_20a380,
            OC784_PREV_0020A380,
            ee::s05::OVERRIDE_0020A380,
            ee::s05::f_0020a380__generated,
            0x0020_a380
        ),
        (
            oc784_fk_317670,
            OC784_PREV_00317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670
        ),
        (
            oc784_fk_39d860,
            OC784_PREV_0039D860,
            ee::s13::OVERRIDE_0039D860,
            ee::s13::f_0039d860__generated,
            0x0039_d860
        ),
        (
            oc784_fk_417828,
            OC784_PREV_00417828,
            ee::s15::OVERRIDE_00417828,
            ee::s15::f_00417828__generated,
            0x0041_7828
        ),
        (
            oc784_fk_3a1000,
            OC784_PREV_003A1000,
            ee::s13::OVERRIDE_003A1000,
            ee::s13::f_003a1000__generated,
            0x003a_1000
        ),
        (
            oc784_fk_317f38,
            OC784_PREV_00317F38,
            ee::s10::OVERRIDE_00317F38,
            ee::s10::f_00317f38__generated,
            0x0031_7f38
        ),
        (
            oc784_fk_3e22f0,
            OC784_PREV_003E22F0,
            ee::s14::OVERRIDE_003E22F0,
            ee::s14::f_003e22f0__generated,
            0x003e_22f0
        ),
    );

    pub(crate) use crate::game::worldpainter::quadtree::tests::oc1052_machine;

    /// Gate word of this module's callee fakes: the fakes only record the
    /// call while [`OC1051_MAGIC`] is in RAM here, otherwise they run the body
    /// they replaced (so other tests see the real callees).
    pub(crate) const OC1051_GATE: u32 = DATA + 0x20_0000;

    pub(crate) const OC1051_MAGIC: u32 = 0x1051_0a0a;

    pub(crate) fn gate_on(c: &mut Cpu) {
        c.bus.write32(OC1051_GATE, OC1051_MAGIC);
    }

    /// A gated fake for one callee: logs the call and returns to `ra` (or
    /// unwinds when the machine asks for it).
    macro_rules! oc1051_fake {
        ($fake:ident, $prev:ident, $addr:expr, $generated:path) => {
            pub(crate) static $prev: AtomicUsize = AtomicUsize::new(0);
            pub(crate) fn $fake(c: &mut Cpu) {
                if c.bus.read32(OC1051_GATE) != OC1051_MAGIC {
                    return fakes::fall_back(c, &$prev, $generated);
                }
                fakes::fake_call(c, $addr)
            }
        };
    }

    oc1051_fake!(
        oc1051_fake_003b58a0,
        OC1051_PREV_003B58A0,
        0x003b_58a0,
        ssx3_ee::s13::f_003b58a0__generated
    );

    oc1051_fake!(
        oc1051_fake_003b58d8,
        OC1051_PREV_003B58D8,
        0x003b_58d8,
        ssx3_ee::s13::f_003b58d8__generated
    );

    oc1051_fake!(
        oc1051_fake_003b65d0,
        OC1051_PREV_003B65D0,
        0x003b_65d0,
        ssx3_ee::s13::f_003b65d0__generated
    );

    oc1051_fake!(
        oc1051_fake_002b9f88,
        OC1051_PREV_002B9F88,
        0x002b_9f88,
        ssx3_ee::s08::f_002b9f88__generated
    );

    oc1051_fake!(
        oc1051_fake_002b4be0,
        OC1051_PREV_002B4BE0,
        0x002b_4be0,
        ssx3_ee::s08::f_002b4be0__generated
    );

    oc1051_fake!(
        oc1051_fake_002b5758,
        OC1051_PREV_002B5758,
        0x002b_5758,
        ssx3_ee::s08::f_002b5758__generated
    );

    oc1051_fake!(
        oc1051_fake_002b7410,
        OC1051_PREV_002B7410,
        0x002b_7410,
        ssx3_ee::s08::f_002b7410__generated
    );

    oc1051_fake!(
        oc1051_fake_00317e98,
        OC1051_PREV_00317E98,
        0x0031_7e98,
        ssx3_ee::s10::f_00317e98__generated
    );

    oc1051_fake!(
        oc1051_fake_00317e50,
        OC1051_PREV_00317E50,
        0x0031_7e50,
        ssx3_ee::s10::f_00317e50__generated
    );

    oc1051_fake!(
        oc1051_fake_002523a8,
        OC1051_PREV_002523A8,
        0x0025_23a8,
        ssx3_ee::s06::f_002523a8__generated
    );

    /// `GetTriggerInfo` also writes the trigger type through its out pointer
    /// (`a2`, the frame slot the caller reads back); the type comes from the
    /// gate block at `OC1051_GATE + 4`.
    pub(crate) static OC1051_PREV_002B63D0: AtomicUsize = AtomicUsize::new(0);

    pub(crate) fn oc1051_fake_002b63d0(c: &mut Cpu) {
        if c.bus.read32(OC1051_GATE) != OC1051_MAGIC {
            return fakes::fall_back(
                c,
                &OC1051_PREV_002B63D0,
                ssx3_ee::s08::f_002b63d0__generated,
            );
        }
        let out = c.g[A2][0] as u32;
        let ty = c.bus.read32(OC1051_GATE + 4);
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, 0x002b_63d0);
        if c.pc == ra {
            c.bus.write32(out, ty);
        }
    }

    /// Hook every callee fake into its override slot (once per process).
    pub(crate) fn oc1051_install() {
        use std::ptr::addr_of_mut;
        fakes::hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B58A0),
            oc1051_fake_003b58a0,
            &OC1051_PREV_003B58A0,
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B58D8),
            oc1051_fake_003b58d8,
            &OC1051_PREV_003B58D8,
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B65D0),
            oc1051_fake_003b65d0,
            &OC1051_PREV_003B65D0,
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B9F88),
            oc1051_fake_002b9f88,
            &OC1051_PREV_002B9F88,
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B4BE0),
            oc1051_fake_002b4be0,
            &OC1051_PREV_002B4BE0,
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B5758),
            oc1051_fake_002b5758,
            &OC1051_PREV_002B5758,
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B7410),
            oc1051_fake_002b7410,
            &OC1051_PREV_002B7410,
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B63D0),
            oc1051_fake_002b63d0,
            &OC1051_PREV_002B63D0,
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
            oc1051_fake_00317e98,
            &OC1051_PREV_00317E98,
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
            oc1051_fake_00317e50,
            &OC1051_PREV_00317E50,
        );
        fakes::hook(
            addr_of_mut!(ssx3_ee::s06::OVERRIDE_002523A8),
            oc1051_fake_002523a8,
            &OC1051_PREV_002523A8,
        );
    }

    #[test]
    fn world_sound_unlink_emitter_matches() {
        check(
            ee::s08::f_002b7410__generated,
            world_sound_unlink_emitter,
            300,
            &|c, seed| {
                oc1052_machine(c, seed, 0x1052_0001);
                c.pc = UNLINK_EMITTER_ENTRY;
                let emitter = DATA + 0x1000;
                c.g[A0][0] = sx(DATA + 0x2000);
                // Null emitter, a missing cell, a cell with no first entry, and the full path.
                c.g[A1][0] = if seed % 7 == 0 { 0 } else { sx(emitter) };
                c.bus
                    .write32(emitter + 0xc, if seed % 3 == 1 { 0 } else { DATA + 0x1100 });
                c.bus.write32(emitter + 0x10, DATA + 0x1200);
                c.bus
                    .write32(DATA + 0x1204, if seed % 3 == 2 { 0 } else { DATA + 0x1300 });
                c.bus.write32(DATA + 0x1300, seed);
                c.bus.write32(DATA + 0x1320, seed.wrapping_mul(3));
            },
        );
    }

    /// Gated fakes of the callees (hooked once per process; with the gate off
    /// they run the body they replaced).
    macro_rules! oc1548_fakes {
        ($($fake:ident, $prev:ident, $addr:literal, $slot:path, $gen:path;)*) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC1548_CTRL) != OC1548_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    fakes::fake_call(c, $addr)
                }
            )*

        };
    }

    oc1548_fakes! {}

    // WorldPainter_StaticInit's callee cWorldSound_StaticInit.
}
