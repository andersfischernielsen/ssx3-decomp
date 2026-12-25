//! `src/wscript/wscriptman.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

pub(crate) use crate::game::sound::bankmonitor::p;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

/// `gp`-relative globals used here.
pub(crate) mod g {}

/// Cross-shard direct calls the generator emitted as `call_indirect(c, addr)`.
pub(crate) mod table {}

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

// ---------------------------------------------------------------------------
// WScript.

// ---------------------------------------------------------------------------
// Replay.

/// `lw_4` (sign-extended).
#[inline(always)]
pub(crate) fn lw_4(c: &mut Cpu, a: u32) -> u64 {
    c.lw(a)
}

// ---------------------------------------------------------------------------
// WScript process manager.

// ---------------------------------------------------------------------------
// `WScriptMan_CreateMission` (0x309568): allocate and construct a mission
// script, push it on the front or back process list, and return it.

// ---------------------------------------------------------------------------
// WScript.

// ---------------------------------------------------------------------------
// WScriptMan_GetHudTargetHeight (0x0000309ba8).

// ---------------------------------------------------------------------------
// WScriptMan_CollectItem (0x000030b9a0).

// ---------------------------------------------------------------------------
// WScriptMan_CallFunc (0x309c88, wscriptman.cpp)

// ---------------------------------------------------------------------------
// WScriptMan_FocusLeave (0x30a460, wscriptman.cpp)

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
