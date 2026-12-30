//! `bxstringctor` (BX library), native (`docs/plans/single-loop.md`, cluster n29, list
//! `list-n29-bx-bxstringctor-1`): the path-field copy helpers, `cChallenger_dtor`, the 34
//! LobbyMan/BuddyMan functor thunks, and the cSetupMan message-post helpers.
//!
//! The message and list nodes, the setup manager's list head (`*(gp - 0xc8) + 0xf0`) and the
//! functor table (`0x004a_0000 + slot`, sign-extended 16-bit `this` adjustment) stay in guest RAM
//! at their real layouts and are read through the named offsets below. Callees that are still
//! register-level stay calls by address with whole 64-bit lanes; the thunks return the handler's
//! whole `v0` and the message posters return the old body's final `sx(head)`.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the scratch
//! `v0`/`v1` register leftovers before calls, and the defensive `list + 8 == 0` skip (an
//! allocator never returns `0xffff_fff8`). Kernel services: none.

use crate::call::Unwound;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `MEM_copy` (0x3e6574).
const MEM_COPY: u32 = 0x003e_6574;
/// `cBXString::cBXString(cBXString* self, int flags)` (0x318260).
const CBXSTRING_CTOR: u32 = 0x0031_8260;
/// `operator delete(void* ptr)` (0x317e50).
const OBJECT_DELETE: u32 = 0x0031_7e50;
/// `operator new(size, name, flags, 0)` / `cMemMan_alloc` wrapper (0x317d70).
const OPERATOR_NEW: u32 = 0x0031_7d70;
/// `cSetupMan_SendCharacterMsg(self, 0xb, msg_type, 0)` (0x264e50).
const SEND_CHARACTER_MSG: u32 = 0x0026_4e50;

// --- Guest data and offsets. -------------------------------------------------------------------

/// Base of the lobby/message functor table (`0x4a0000 + slot`).
const LOBBY_CALLBACKS: u32 = 0x004a_0000;
/// `gp - 0xc8` holds the setup manager pointer (`D_004A3028`).
const GP_SETUP_MANAGER_NEG: u32 = 0xc8;
/// Setup manager list head (`manager + 0xf0`).
const MGR_LIST_HEAD: u32 = 0xf0;
/// Allocation flags passed to the message/list allocator.
const ALLOC_FLAGS: u32 = 0x2000_0000;
/// Allocation name tags.
const ALLOC_F7_NAME: u32 = 0x0048_0488;
const ALLOC_MSG_NAME: u32 = 0x0048_0f18;
const ALLOC_LIST_NAME: u32 = 0x0048_04a8;
/// Message vtables.
const VT_F7: u32 = 0x0048_12b0;
const VT_FB: u32 = 0x0048_1150;
const VT_FC: u32 = 0x0048_1130;
const VT_FD: u32 = 0x0048_13e0;
/// `cChallenger` vtable installed by the destructor at `+0x3c`.
const CCHALLENGER_VTABLE: u32 = 0x0048_10e0;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register lanes (`a0`..`a3`, `t0`..`t3`; unlisted lanes zero)
/// and return its whole 64-bit `v0`.
fn call_lanes(c: &mut Cpu, target: u32, lanes: &[u64]) -> R<u64> {
    Ok(icall(c, target, &Args::whole_zeroed(lanes, 8))?.v0)
}

// --- PathData_Read* (0x26ba48 / 0x26ba68 / 0x26ba88). -----------------------------------------

/// Shared body of the three `PathData_Read*` copies: copy `size` bytes unless `dst` and `src`
/// are the same whole 64-bit pointer.
fn path_data_copy(c: &mut Cpu, dst: u64, src: u64, size: u32) -> R<()> {
    if dst != src {
        call_lanes(c, MEM_COPY, &[dst, src, size as u64])?;
    }
    Ok(())
}

/// `void PathData_ReadVec3(Vec3* dst, const Vec3* src)` (0x26ba48): copy three floats unless the
/// pointers are equal.
pub fn path_data_read_vec3(c: &mut Cpu, dst: u64, src: u64) -> R<()> {
    path_data_copy(c, dst, src, 0xc)
}

/// `void PathData_ReadInt(int* dst, const int* src)` (0x26ba68): copy one word unless the
/// pointers are equal.
pub fn path_data_read_int(c: &mut Cpu, dst: u64, src: u64) -> R<()> {
    path_data_copy(c, dst, src, 4)
}

/// `void PathData_ReadFloat(float* dst, const float* src)` (0x26ba88): copy one float unless the
/// pointers are equal.
pub fn path_data_read_float(c: &mut Cpu, dst: u64, src: u64) -> R<()> {
    path_data_copy(c, dst, src, 4)
}

// --- cChallenger_dtor (0x268950). -------------------------------------------------------------

/// `void cChallenger_dtor(cChallenger* self, u64 flags)` (0x268950): install the challenger vtable
/// at `+0x3c`, destroy the two embedded strings (`cBXString(self+4, 2)` and `(self, 2)`), then
/// delete the object when bit 0 of `flags` is set.
pub fn c_challenger_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    let this_lo = this as u32;
    c.sw(this_lo.wrapping_add(0x3c), CCHALLENGER_VTABLE as u64);
    call_lanes(c, CBXSTRING_CTOR, &[sx(this_lo.wrapping_add(4)), 2])?;
    call_lanes(c, CBXSTRING_CTOR, &[this, 2])?;
    if flags & 1 != 0 {
        call_lanes(c, OBJECT_DELETE, &[this])?;
    }
    Ok(())
}

// --- LobbyMan / BuddyMan functor thunks. -------------------------------------------------------

/// Shared body of the 34 functor thunks: add the sign-extended 16-bit `this` adjustment
/// (`lh(0x4a0000 + slot)`) to `obj` (`a2`) in the low word and sign-extend it into `a0`, then
/// tail-call `handler` with the incoming `a1`..`a3` lanes forwarded whole; returns its whole `v0`.
fn functor_thunk(c: &mut Cpu, slot: u32, handler: u32, a1: u64, a2: u64, a3: u64) -> R<u64> {
    // The old body computes the table entry through v0 and leaves that scratch value in v0
    // when the handler does not write v0 (e.g. BuddyMan_OnSendMessageReply is an empty stub).
    c.g[V0][0] = LOBBY_CALLBACKS as u64;
    let delta = c.lh(LOBBY_CALLBACKS.wrapping_add(slot)) as u32;
    let adjusted = sx((a2 as u32).wrapping_add(delta));
    call_lanes(c, handler, &[adjusted, a1, a2, a3])
}

/// `void LobbyMan_OnUserListChanged_Thunk(void* self, void* msg, void* obj)` (0x0026_8a90): functor thunk through table entry
/// `0x4a0000 + 0x2fb0` into `0x0025d6c0`, forwarding the incoming `a1`..`a3` lanes and returning the
/// handler's whole `v0`.
pub fn lobby_man_on_user_list_changed_thunk(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    functor_thunk(c, 0x2fb0, 0x0025_d6c0, a1, a2, a3)
}
/// `void LobbyMan_OnRoomListChanged_Thunk(void* self, void* msg, void* obj)` (0x0026_8ab8): functor thunk through table entry
/// `0x4a0000 + 0x2fb8` into `0x002599b0`, forwarding the incoming `a1`..`a3` lanes and returning the
/// handler's whole `v0`.
pub fn lobby_man_on_room_list_changed_thunk(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    functor_thunk(c, 0x2fb8, 0x0025_99b0, a1, a2, a3)
}
/// `void LobbyMan_OnRankListChanged_Thunk(void* self, void* msg, void* obj)` (0x0026_8ae0): functor thunk through table entry
/// `0x4a0000 + 0x2fc0` into `0x00259a60`, forwarding the incoming `a1`..`a3` lanes and returning the
/// handler's whole `v0`.
pub fn lobby_man_on_rank_list_changed_thunk(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    functor_thunk(c, 0x2fc0, 0x0025_9a60, a1, a2, a3)
}
/// `void LobbyMan_OnRecvDebug_Thunk(void* self, void* msg, void* obj)` (0x0026_8b08): functor thunk through table entry
/// `0x4a0000 + 0x2ff0` into `0x002598a8`, forwarding the incoming `a1`..`a3` lanes and returning the
/// handler's whole `v0`.
pub fn lobby_man_on_recv_debug_thunk(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    functor_thunk(c, 0x2ff0, 0x0025_98a8, a1, a2, a3)
}
/// `void LobbyMan_OnMessage_Thunk(void* self, void* msg, void* obj)` (0x0026_8b30): functor thunk through table entry
/// `0x4a0000 + 0x2ff8` into `0x00259b10`, forwarding the incoming `a1`..`a3` lanes and returning the
/// handler's whole `v0`.
pub fn lobby_man_on_message_thunk(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    functor_thunk(c, 0x2ff8, 0x0025_9b10, a1, a2, a3)
}
/// `void LobbyMan_OnDisconnect_Thunk(void* self, void* msg, void* obj)` (0x0026_8b58): functor thunk through table entry
/// `0x4a0000 + 0x3000` into `0x002598c8`, forwarding the incoming `a1`..`a3` lanes and returning the
/// handler's whole `v0`.
pub fn lobby_man_on_disconnect_thunk(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    functor_thunk(c, 0x3000, 0x0025_98c8, a1, a2, a3)
}
/// `void LobbyMan_OnGameStart_Thunk(void* self, void* msg, void* obj)` (0x0026_8b80): functor thunk through table entry
/// `0x4a0000 + 0x3008` into `0x0025a1d0`, forwarding the incoming `a1`..`a3` lanes and returning the
/// handler's whole `v0`.
pub fn lobby_man_on_game_start_thunk(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    functor_thunk(c, 0x3008, 0x0025_a1d0, a1, a2, a3)
}
/// `void LobbyMan_OnConnectReply_Thunk(void* self, void* msg, void* obj)` (0x0026_8ba8): functor thunk through table entry
/// `0x4a0000 + 0x3020` into `0x0025b848`, forwarding the incoming `a1`..`a3` lanes and returning the
/// handler's whole `v0`.
pub fn lobby_man_on_connect_reply_thunk(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    functor_thunk(c, 0x3020, 0x0025_b848, a1, a2, a3)
}
/// `void LobbyMan_OnCreateAccountReply_Thunk(void* self, void* msg, void* obj)` (0x0026_8bd0): functor thunk through table entry
/// `0x4a0000 + 0x3088` into `0x0025bd30`, forwarding the incoming `a1`..`a3` lanes and returning the
/// handler's whole `v0`.
pub fn lobby_man_on_create_account_reply_thunk(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    functor_thunk(c, 0x3088, 0x0025_bd30, a1, a2, a3)
}
/// `void LobbyMan_OnEditAccountReply_Thunk(void* self, void* msg, void* obj)` (0x0026_8bf8): functor thunk through table entry
/// `0x4a0000 + 0x30a8` into `0x0025c0c0`, forwarding the incoming `a1`..`a3` lanes and returning the
/// handler's whole `v0`.
pub fn lobby_man_on_edit_account_reply_thunk(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    functor_thunk(c, 0x30a8, 0x0025_c0c0, a1, a2, a3)
}
/// `void LobbyMan_OnLostByEmailReply_Thunk(void* self, void* msg, void* obj)` (0x0026_8c20): functor thunk through table entry
/// `0x4a0000 + 0x30b0` into `0x0025c2d8`, forwarding the incoming `a1`..`a3` lanes and returning the
/// handler's whole `v0`.
pub fn lobby_man_on_lost_by_email_reply_thunk(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    functor_thunk(c, 0x30b0, 0x0025_c2d8, a1, a2, a3)
}
/// `void LobbyMan_OnLostByNameReply_Thunk(void* self, void* msg, void* obj)` (0x0026_8c48): functor thunk through table entry
/// `0x4a0000 + 0x30b8` into `0x0025c4f0`, forwarding the incoming `a1`..`a3` lanes and returning the
/// handler's whole `v0`.
pub fn lobby_man_on_lost_by_name_reply_thunk(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    functor_thunk(c, 0x30b8, 0x0025_c4f0, a1, a2, a3)
}
/// `void LobbyMan_OnLoginReply_Thunk(void* self, void* msg, void* obj)` (0x0026_8c70): functor thunk through table entry
/// `0x4a0000 + 0x30e8` into `0x0025c8a8`, forwarding the incoming `a1`..`a3` lanes and returning the
/// handler's whole `v0`.
pub fn lobby_man_on_login_reply_thunk(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    functor_thunk(c, 0x30e8, 0x0025_c8a8, a1, a2, a3)
}
/// `void LobbyMan_OnSelectPersonaReply_Thunk(void* self, void* msg, void* obj)` (0x0026_8c98): functor thunk through table entry
/// `0x4a0000 + 0x3118` into `0x0025ceb0`, forwarding the incoming `a1`..`a3` lanes and returning the
/// handler's whole `v0`.
pub fn lobby_man_on_select_persona_reply_thunk(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    functor_thunk(c, 0x3118, 0x0025_ceb0, a1, a2, a3)
}
/// `void LobbyMan_OnOwnStatsReply_Thunk(void* self, void* msg, void* obj)` (0x0026_8cc0): functor thunk through table entry
/// `0x4a0000 + 0x3120` into `0x0025d048`, forwarding the incoming `a1`..`a3` lanes and returning the
/// handler's whole `v0`.
pub fn lobby_man_on_own_stats_reply_thunk(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    functor_thunk(c, 0x3120, 0x0025_d048, a1, a2, a3)
}
/// `void LobbyMan_OnCreatePersonaReply_Thunk(void* self, void* msg, void* obj)` (0x0026_8ce8): functor thunk through table entry
/// `0x4a0000 + 0x3138` into `0x0025d2d8`, forwarding the incoming `a1`..`a3` lanes and returning the
/// handler's whole `v0`.
pub fn lobby_man_on_create_persona_reply_thunk(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    functor_thunk(c, 0x3138, 0x0025_d2d8, a1, a2, a3)
}
/// `void LobbyMan_OnDeletePersonaReply_Thunk(void* self, void* msg, void* obj)` (0x0026_8d10): functor thunk through table entry
/// `0x4a0000 + 0x3140` into `0x0025d538`, forwarding the incoming `a1`..`a3` lanes and returning the
/// handler's whole `v0`.
pub fn lobby_man_on_delete_persona_reply_thunk(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    functor_thunk(c, 0x3140, 0x0025_d538, a1, a2, a3)
}
/// `void LobbyMan_OnMoveToRoomReply_Thunk(void* self, void* msg, void* obj)` (0x0026_8d38): functor thunk through table entry
/// `0x4a0000 + 0x3148` into `0x0025d8f8`, forwarding the incoming `a1`..`a3` lanes and returning the
/// handler's whole `v0`.
pub fn lobby_man_on_move_to_room_reply_thunk(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    functor_thunk(c, 0x3148, 0x0025_d8f8, a1, a2, a3)
}
/// `void LobbyMan_OnCreateRoomReply_Thunk(void* self, void* msg, void* obj)` (0x0026_8d60): functor thunk through table entry
/// `0x4a0000 + 0x3158` into `0x0025db80`, forwarding the incoming `a1`..`a3` lanes and returning the
/// handler's whole `v0`.
pub fn lobby_man_on_create_room_reply_thunk(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    functor_thunk(c, 0x3158, 0x0025_db80, a1, a2, a3)
}
/// `void LobbyMan_OnPingReply_Thunk(void* self, void* msg, void* obj)` (0x0026_8d88): functor thunk through table entry
/// `0x4a0000 + 0x3160` into `0x0025dde0`, forwarding the incoming `a1`..`a3` lanes and returning the
/// handler's whole `v0`.
pub fn lobby_man_on_ping_reply_thunk(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    functor_thunk(c, 0x3160, 0x0025_dde0, a1, a2, a3)
}
/// `void LobbyMan_OnReportUserReply_Thunk(void* self, void* msg, void* obj)` (0x0026_8db0): functor thunk through table entry
/// `0x4a0000 + 0x3170` into `0x0025df98`, forwarding the incoming `a1`..`a3` lanes and returning the
/// handler's whole `v0`.
pub fn lobby_man_on_report_user_reply_thunk(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    functor_thunk(c, 0x3170, 0x0025_df98, a1, a2, a3)
}
/// `void LobbyMan_OnNewsReply_Thunk(void* self, void* msg, void* obj)` (0x0026_8dd8): functor thunk through table entry
/// `0x4a0000 + 0x3178` into `0x0025e138`, forwarding the incoming `a1`..`a3` lanes and returning the
/// handler's whole `v0`.
pub fn lobby_man_on_news_reply_thunk(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    functor_thunk(c, 0x3178, 0x0025_e138, a1, a2, a3)
}
/// `void LobbyMan_OnSnapshotReply_Thunk(void* self, void* msg, void* obj)` (0x0026_8e00): functor thunk through table entry
/// `0x4a0000 + 0x31b0` into `0x0025e590`, forwarding the incoming `a1`..`a3` lanes and returning the
/// handler's whole `v0`.
pub fn lobby_man_on_snapshot_reply_thunk(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    functor_thunk(c, 0x31b0, 0x0025_e590, a1, a2, a3)
}
/// `void LobbyMan_OnLookupUserReply_Thunk(void* self, void* msg, void* obj)` (0x0026_8e28): functor thunk through table entry
/// `0x4a0000 + 0x31b8` into `0x0025e7f0`, forwarding the incoming `a1`..`a3` lanes and returning the
/// handler's whole `v0`.
pub fn lobby_man_on_lookup_user_reply_thunk(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    functor_thunk(c, 0x31b8, 0x0025_e7f0, a1, a2, a3)
}
/// `void LobbyMan_OnQuickPlayReplyThunk(void* self, void* msg, void* obj)` (0x0026_8e78): functor thunk through table entry
/// `0x4a0000 + 0x3210` into `0x0025f030`, forwarding the incoming `a1`..`a3` lanes and returning the
/// handler's whole `v0`.
pub fn lobby_man_on_quick_play_reply_thunk(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    functor_thunk(c, 0x3210, 0x0025_f030, a1, a2, a3)
}
/// `void LobbyMan_OnChalReplyThunk(void* self, void* msg, void* obj)` (0x0026_8ea0): functor thunk through table entry
/// `0x4a0000 + 0x3248` into `0x0025f8a0`, forwarding the incoming `a1`..`a3` lanes and returning the
/// handler's whole `v0`.
pub fn lobby_man_on_chal_reply_thunk(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    functor_thunk(c, 0x3248, 0x0025_f8a0, a1, a2, a3)
}
/// `void LobbyMan_OnMesgReplyThunk(void* self, void* msg, void* obj)` (0x0026_8ec8): functor thunk through table entry
/// `0x4a0000 + 0x3268` into `0x0025fc20`, forwarding the incoming `a1`..`a3` lanes and returning the
/// handler's whole `v0`.
pub fn lobby_man_on_mesg_reply_thunk(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    functor_thunk(c, 0x3268, 0x0025_fc20, a1, a2, a3)
}
/// `void LobbyMan_OnRankReplyThunk(void* self, void* msg, void* obj)` (0x0026_8ef0): functor thunk through table entry
/// `0x4a0000 + 0x3318` into `0x00260c68`, forwarding the incoming `a1`..`a3` lanes and returning the
/// handler's whole `v0`.
pub fn lobby_man_on_rank_reply_thunk(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    functor_thunk(c, 0x3318, 0x0026_0c68, a1, a2, a3)
}
/// `void BuddyMan_OnConnectEventThunk(void* self, void* msg, void* obj)` (0x0026_8f18): functor thunk through table entry
/// `0x4a0000 + 0x3340` into `0x002615c8`, forwarding the incoming `a1`..`a3` lanes and returning the
/// handler's whole `v0`.
pub fn buddy_man_on_connect_event_thunk(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    functor_thunk(c, 0x3340, 0x0026_15c8, a1, a2, a3)
}
/// `void BuddyMan_OnMessageReceivedThunk(void* self, void* msg, void* obj)` (0x0026_8f40): functor thunk through table entry
/// `0x4a0000 + 0x3348` into `0x00261a28`, forwarding the incoming `a1`..`a3` lanes and returning the
/// handler's whole `v0`.
pub fn buddy_man_on_message_received_thunk(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    functor_thunk(c, 0x3348, 0x0026_1a28, a1, a2, a3)
}
/// `void BuddyMan_OnRosterEventThunk(void* self, void* msg, void* obj)` (0x0026_8f68): functor thunk through table entry
/// `0x4a0000 + 0x3350` into `0x00261770`, forwarding the incoming `a1`..`a3` lanes and returning the
/// handler's whole `v0`.
pub fn buddy_man_on_roster_event_thunk(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    functor_thunk(c, 0x3350, 0x0026_1770, a1, a2, a3)
}
/// `void BuddyMan_OnRosterRemoveReplyThunk(void* self, void* msg, void* obj)` (0x0026_8f90): functor thunk through table entry
/// `0x4a0000 + 0x3380` into `0x00261970`, forwarding the incoming `a1`..`a3` lanes and returning the
/// handler's whole `v0`.
pub fn buddy_man_on_roster_remove_reply_thunk(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    functor_thunk(c, 0x3380, 0x0026_1970, a1, a2, a3)
}
/// `void BuddyMan_OnRosterAddReplyThunk(void* self, void* msg, void* obj)` (0x0026_8fb8): functor thunk through table entry
/// `0x4a0000 + 0x3388` into `0x002618c0`, forwarding the incoming `a1`..`a3` lanes and returning the
/// handler's whole `v0`.
pub fn buddy_man_on_roster_add_reply_thunk(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    functor_thunk(c, 0x3388, 0x0026_18c0, a1, a2, a3)
}
/// `void BuddyMan_OnSendMessageReplyThunk(void* self, void* msg, void* obj)` (0x0026_8fe0): functor thunk through table entry
/// `0x4a0000 + 0x33a0` into `0x00261a20`, forwarding the incoming `a1`..`a3` lanes and returning the
/// handler's whole `v0`.
pub fn buddy_man_on_send_message_reply_thunk(c: &mut Cpu, a1: u64, a2: u64, a3: u64) -> R<u64> {
    functor_thunk(c, 0x33a0, 0x0026_1a20, a1, a2, a3)
}
// --- cSetupMan message posters (0x269188..0x269ae0). -------------------------------------------

/// `operator new` for a message payload node: `(size, name, 0x2000_0000, 0)`, returning the low
/// 32-bit pointer the old body keeps in `s0`/`s1`/`s2`.
fn new_node(c: &mut Cpu, size: u32, name: u32) -> R<u32> {
    let p = call_lanes(
        c,
        OPERATOR_NEW,
        &[size as u64, name as u64, ALLOC_FLAGS as u64, 0],
    )?;
    Ok(p as u32)
}

/// The common tail of a message poster: `if (list + 8 != 0) *(list + 8) = msg`, then splice
/// `list` after `head` in the doubly-linked list (keeping the old write and re-read order);
/// returns the old body's final `sx(head)` in `v0`.
fn splice_after_head(c: &mut Cpu, head: u32, msg: u32, list: u32) -> R<u64> {
    if list.wrapping_add(8) != 0 {
        c.sw(list.wrapping_add(8), msg as u64);
    }
    c.sw(list, head as u64);
    let next = c.lw(head.wrapping_add(4));
    c.sw(list.wrapping_add(4), next);
    let next_again = c.lw(head.wrapping_add(4)) as u32;
    c.sw(next_again, list as u64);
    c.sw(head.wrapping_add(4), list as u64);
    Ok(sx(head))
}

/// Shared body of `cSetupMan_ClientRecvMsg5` / `Msg4`: write `*self = payload`, then queue a
/// `0xF7` message node and its list node after the manager's head.
fn client_recv_msg_f7(c: &mut Cpu, self_ptr: u32, payload: u32) -> R<u64> {
    c.sw(self_ptr, payload as u64);
    let gp = c.g[GP][0] as u32;
    let mgr = c.lw(gp.wrapping_sub(GP_SETUP_MANAGER_NEG)) as u32;
    let msg = new_node(c, 8, ALLOC_F7_NAME)?;
    c.sw(msg, 0xf7);
    c.sw(msg.wrapping_add(4), VT_F7 as u64);
    let head = c.lw(mgr.wrapping_add(MGR_LIST_HEAD)) as u32;
    let list = new_node(c, 0xc, ALLOC_LIST_NAME)?;
    splice_after_head(c, head, msg, list)
}

/// `void cSetupMan_ClientRecvMsg5(void* self, int payload)` (0x269188): queue message `0xF7`.
pub fn setup_man_client_recv_msg5(c: &mut Cpu, self_ptr: u32, payload: u32) -> R<u64> {
    client_recv_msg_f7(c, self_ptr, payload)
}

/// `void cSetupMan_ClientRecvMsg4(void* self, int payload)` (0x2693c0): queue message `0xF7`.
pub fn setup_man_client_recv_msg4(c: &mut Cpu, self_ptr: u32, payload: u32) -> R<u64> {
    client_recv_msg_f7(c, self_ptr, payload)
}

/// `void cSetupMan_ClientRecvMsg7(void* q, int payload)` (0x269890): build a `0x10`-byte `0xFB`
/// message with the payload at `+0xc` and splice it after the manager's head.
pub fn setup_man_client_recv_msg7(c: &mut Cpu, payload: u32) -> R<u64> {
    let msg = new_node(c, 0x10, ALLOC_MSG_NAME)?;
    c.sw(msg.wrapping_add(4), VT_FB as u64);
    c.sw(msg, 0xfb);
    c.sw(msg.wrapping_add(0xc), payload as u64);
    c.sw(msg.wrapping_add(8), 0);
    let gp = c.g[GP][0] as u32;
    let mgr = c.lw(gp.wrapping_sub(GP_SETUP_MANAGER_NEG)) as u32;
    let head = c.lw(mgr.wrapping_add(MGR_LIST_HEAD)) as u32;
    let list = new_node(c, 0xc, ALLOC_LIST_NAME)?;
    splice_after_head(c, head, msg, list)
}

/// `void cSetupMan_ClientRecvMsg9(cSetupMan* self, u32 a1, u32 a2)` (0x269a18): build a `0x14`-byte
/// `0xFC` message (`+8 = 0`, `+0xc = a1`, `+0x10 = a2`) and splice it after the manager's head.
pub fn csetup_man_client_recv_msg9(c: &mut Cpu, a1: u32, a2: u32) -> R<u64> {
    let msg = new_node(c, 0x14, ALLOC_MSG_NAME)?;
    c.sw(msg, 0xfc);
    c.sw(msg.wrapping_add(4), VT_FC as u64);
    c.sw(msg.wrapping_add(0xc), a1 as u64);
    c.sw(msg.wrapping_add(0x10), a2 as u64);
    c.sw(msg.wrapping_add(8), 0);
    let gp = c.g[GP][0] as u32;
    let mgr = c.lw(gp.wrapping_sub(GP_SETUP_MANAGER_NEG)) as u32;
    let head = c.lw(mgr.wrapping_add(MGR_LIST_HEAD)) as u32;
    let list = new_node(c, 0xc, ALLOC_LIST_NAME)?;
    splice_after_head(c, head, msg, list)
}

/// Shared body of `cSetupMan_HostRecvMsg9` / `cSetupMan_ClientRecvMsg8`: a `0x14`-byte `0xFC`
/// message with `+8 = 1` and the two payload words at `+0xc`/`+0x10`.
fn recv_msg_fc_ones(c: &mut Cpu, a1: u32, a2: u32) -> R<u64> {
    let msg = new_node(c, 0x14, ALLOC_MSG_NAME)?;
    c.sw(msg, 0xfc);
    c.sw(msg.wrapping_add(8), 1);
    c.sw(msg.wrapping_add(4), VT_FC as u64);
    c.sw(msg.wrapping_add(0xc), a1 as u64);
    c.sw(msg.wrapping_add(0x10), a2 as u64);
    let gp = c.g[GP][0] as u32;
    let mgr = c.lw(gp.wrapping_sub(GP_SETUP_MANAGER_NEG)) as u32;
    let head = c.lw(mgr.wrapping_add(MGR_LIST_HEAD)) as u32;
    let list = new_node(c, 0xc, ALLOC_LIST_NAME)?;
    splice_after_head(c, head, msg, list)
}

/// `void cSetupMan_HostRecvMsg9(cSetupMan* self, u32 a1, u32 a2)` (0x269538): queue message `0xFC`
/// with `+8 = 1`.
pub fn csetup_man_host_recv_msg9(c: &mut Cpu, a1: u32, a2: u32) -> R<u64> {
    recv_msg_fc_ones(c, a1, a2)
}

/// `void cSetupMan_HostRecvMsg11(cSetupMan* self, int* msg)` (0x269608): normalise the message
/// type (`6..7 -> 8`, `9 -> 10`), forward it as message type 11 through
/// `cSetupMan_SendCharacterMsg`, then queue a `0xFD` message node with `+8 = 1`.
pub fn csetupman_host_recv_msg11(c: &mut Cpu, msg_full: u64) -> R<u64> {
    let msg = msg_full as u32;
    let v1 = c.lw(msg);
    let kind = if (v1 as i64) < 6 {
        c.lw(msg)
    } else if (v1 as i64) < 8 {
        c.sw(msg, 8);
        c.lw(msg)
    } else if (v1 as i64) == 9 {
        c.sw(msg, 10);
        c.lw(msg)
    } else {
        c.lw(msg)
    };
    call_lanes(c, SEND_CHARACTER_MSG, &[msg_full, 0xb, kind, 0])?;
    let node = new_node(c, 0xc, ALLOC_MSG_NAME)?;
    c.sw(node, 0xfd);
    c.sw(node.wrapping_add(8), 1);
    c.sw(node.wrapping_add(4), VT_FD as u64);
    let gp = c.g[GP][0] as u32;
    let mgr = c.lw(gp.wrapping_sub(GP_SETUP_MANAGER_NEG)) as u32;
    let head = c.lw(mgr.wrapping_add(MGR_LIST_HEAD)) as u32;
    let list = new_node(c, 0xc, ALLOC_LIST_NAME)?;
    splice_after_head(c, head, node, list)
}

/// `void cSetupMan_ClientRecvMsg8(cSetupMan* self, u32 a1, u32 a2)` (0x269948): queue message
/// `0xFC` with `+8 = 1`.
pub fn csetup_man_client_recv_msg8(c: &mut Cpu, a1: u32, a2: u32) -> R<u64> {
    recv_msg_fc_ones(c, a1, a2)
}

/// `void cSetupMan_ClientRecvMsg10(cSetupMan* self, int payload)` (0x269ae0): write
/// `*self = payload`, then queue a `0xFD` message node with `+8 = 1`.
pub fn csetup_man_client_recv_msg10(c: &mut Cpu, self_ptr: u32, payload: u32) -> R<u64> {
    c.sw(self_ptr, payload as u64);
    let msg = new_node(c, 0xc, ALLOC_MSG_NAME)?;
    c.sw(msg, 0xfd);
    c.sw(msg.wrapping_add(8), 1);
    c.sw(msg.wrapping_add(4), VT_FD as u64);
    let gp = c.g[GP][0] as u32;
    let mgr = c.lw(gp.wrapping_sub(GP_SETUP_MANAGER_NEG)) as u32;
    let head = c.lw(mgr.wrapping_add(MGR_LIST_HEAD)) as u32;
    let list = new_node(c, 0xc, ALLOC_LIST_NAME)?;
    splice_after_head(c, head, msg, list)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn finish_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_path_data_read_vec3(c: &mut Cpu) {
    adapt(c, e_path_data_read_vec3)
}

fn e_path_data_read_vec3(c: &mut Cpu, a: &Args) -> Done {
    path_data_read_vec3(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_path_data_read_int(c: &mut Cpu) {
    adapt(c, e_path_data_read_int)
}

fn e_path_data_read_int(c: &mut Cpu, a: &Args) -> Done {
    path_data_read_int(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_path_data_read_float(c: &mut Cpu) {
    adapt(c, e_path_data_read_float)
}

fn e_path_data_read_float(c: &mut Cpu, a: &Args) -> Done {
    path_data_read_float(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_c_challenger_dtor(c: &mut Cpu) {
    adapt(c, e_c_challenger_dtor)
}

fn e_c_challenger_dtor(c: &mut Cpu, a: &Args) -> Done {
    c_challenger_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_lobby_man_on_user_list_changed_thunk(c: &mut Cpu) {
    adapt(c, e_lobby_man_on_user_list_changed_thunk)
}

fn e_lobby_man_on_user_list_changed_thunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_on_user_list_changed_thunk(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_lobby_man_on_room_list_changed_thunk(c: &mut Cpu) {
    adapt(c, e_lobby_man_on_room_list_changed_thunk)
}

fn e_lobby_man_on_room_list_changed_thunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_on_room_list_changed_thunk(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_lobby_man_on_rank_list_changed_thunk(c: &mut Cpu) {
    adapt(c, e_lobby_man_on_rank_list_changed_thunk)
}

fn e_lobby_man_on_rank_list_changed_thunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_on_rank_list_changed_thunk(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_lobby_man_on_recv_debug_thunk(c: &mut Cpu) {
    adapt(c, e_lobby_man_on_recv_debug_thunk)
}

fn e_lobby_man_on_recv_debug_thunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_on_recv_debug_thunk(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_lobby_man_on_message_thunk(c: &mut Cpu) {
    adapt(c, e_lobby_man_on_message_thunk)
}

fn e_lobby_man_on_message_thunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_on_message_thunk(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_lobby_man_on_disconnect_thunk(c: &mut Cpu) {
    adapt(c, e_lobby_man_on_disconnect_thunk)
}

fn e_lobby_man_on_disconnect_thunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_on_disconnect_thunk(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_lobby_man_on_game_start_thunk(c: &mut Cpu) {
    adapt(c, e_lobby_man_on_game_start_thunk)
}

fn e_lobby_man_on_game_start_thunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_on_game_start_thunk(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_lobby_man_on_connect_reply_thunk(c: &mut Cpu) {
    adapt(c, e_lobby_man_on_connect_reply_thunk)
}

fn e_lobby_man_on_connect_reply_thunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_on_connect_reply_thunk(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_lobby_man_on_create_account_reply_thunk(c: &mut Cpu) {
    adapt(c, e_lobby_man_on_create_account_reply_thunk)
}

fn e_lobby_man_on_create_account_reply_thunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_on_create_account_reply_thunk(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_lobby_man_on_edit_account_reply_thunk(c: &mut Cpu) {
    adapt(c, e_lobby_man_on_edit_account_reply_thunk)
}

fn e_lobby_man_on_edit_account_reply_thunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_on_edit_account_reply_thunk(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_lobby_man_on_lost_by_email_reply_thunk(c: &mut Cpu) {
    adapt(c, e_lobby_man_on_lost_by_email_reply_thunk)
}

fn e_lobby_man_on_lost_by_email_reply_thunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_on_lost_by_email_reply_thunk(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_lobby_man_on_lost_by_name_reply_thunk(c: &mut Cpu) {
    adapt(c, e_lobby_man_on_lost_by_name_reply_thunk)
}

fn e_lobby_man_on_lost_by_name_reply_thunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_on_lost_by_name_reply_thunk(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_lobby_man_on_login_reply_thunk(c: &mut Cpu) {
    adapt(c, e_lobby_man_on_login_reply_thunk)
}

fn e_lobby_man_on_login_reply_thunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_on_login_reply_thunk(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_lobby_man_on_select_persona_reply_thunk(c: &mut Cpu) {
    adapt(c, e_lobby_man_on_select_persona_reply_thunk)
}

fn e_lobby_man_on_select_persona_reply_thunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_on_select_persona_reply_thunk(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_lobby_man_on_own_stats_reply_thunk(c: &mut Cpu) {
    adapt(c, e_lobby_man_on_own_stats_reply_thunk)
}

fn e_lobby_man_on_own_stats_reply_thunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_on_own_stats_reply_thunk(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_lobby_man_on_create_persona_reply_thunk(c: &mut Cpu) {
    adapt(c, e_lobby_man_on_create_persona_reply_thunk)
}

fn e_lobby_man_on_create_persona_reply_thunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_on_create_persona_reply_thunk(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_lobby_man_on_delete_persona_reply_thunk(c: &mut Cpu) {
    adapt(c, e_lobby_man_on_delete_persona_reply_thunk)
}

fn e_lobby_man_on_delete_persona_reply_thunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_on_delete_persona_reply_thunk(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_lobby_man_on_move_to_room_reply_thunk(c: &mut Cpu) {
    adapt(c, e_lobby_man_on_move_to_room_reply_thunk)
}

fn e_lobby_man_on_move_to_room_reply_thunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_on_move_to_room_reply_thunk(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_lobby_man_on_create_room_reply_thunk(c: &mut Cpu) {
    adapt(c, e_lobby_man_on_create_room_reply_thunk)
}

fn e_lobby_man_on_create_room_reply_thunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_on_create_room_reply_thunk(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_lobby_man_on_ping_reply_thunk(c: &mut Cpu) {
    adapt(c, e_lobby_man_on_ping_reply_thunk)
}

fn e_lobby_man_on_ping_reply_thunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_on_ping_reply_thunk(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_lobby_man_on_report_user_reply_thunk(c: &mut Cpu) {
    adapt(c, e_lobby_man_on_report_user_reply_thunk)
}

fn e_lobby_man_on_report_user_reply_thunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_on_report_user_reply_thunk(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_lobby_man_on_news_reply_thunk(c: &mut Cpu) {
    adapt(c, e_lobby_man_on_news_reply_thunk)
}

fn e_lobby_man_on_news_reply_thunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_on_news_reply_thunk(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_lobby_man_on_snapshot_reply_thunk(c: &mut Cpu) {
    adapt(c, e_lobby_man_on_snapshot_reply_thunk)
}

fn e_lobby_man_on_snapshot_reply_thunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_on_snapshot_reply_thunk(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_lobby_man_on_lookup_user_reply_thunk(c: &mut Cpu) {
    adapt(c, e_lobby_man_on_lookup_user_reply_thunk)
}

fn e_lobby_man_on_lookup_user_reply_thunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_on_lookup_user_reply_thunk(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_lobby_man_on_quick_play_reply_thunk(c: &mut Cpu) {
    adapt(c, e_lobby_man_on_quick_play_reply_thunk)
}

fn e_lobby_man_on_quick_play_reply_thunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_on_quick_play_reply_thunk(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_lobby_man_on_chal_reply_thunk(c: &mut Cpu) {
    adapt(c, e_lobby_man_on_chal_reply_thunk)
}

fn e_lobby_man_on_chal_reply_thunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_on_chal_reply_thunk(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_lobby_man_on_mesg_reply_thunk(c: &mut Cpu) {
    adapt(c, e_lobby_man_on_mesg_reply_thunk)
}

fn e_lobby_man_on_mesg_reply_thunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_on_mesg_reply_thunk(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_lobby_man_on_rank_reply_thunk(c: &mut Cpu) {
    adapt(c, e_lobby_man_on_rank_reply_thunk)
}

fn e_lobby_man_on_rank_reply_thunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_on_rank_reply_thunk(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_buddy_man_on_connect_event_thunk(c: &mut Cpu) {
    adapt(c, e_buddy_man_on_connect_event_thunk)
}

fn e_buddy_man_on_connect_event_thunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(buddy_man_on_connect_event_thunk(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_buddy_man_on_message_received_thunk(c: &mut Cpu) {
    adapt(c, e_buddy_man_on_message_received_thunk)
}

fn e_buddy_man_on_message_received_thunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(buddy_man_on_message_received_thunk(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_buddy_man_on_roster_event_thunk(c: &mut Cpu) {
    adapt(c, e_buddy_man_on_roster_event_thunk)
}

fn e_buddy_man_on_roster_event_thunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(buddy_man_on_roster_event_thunk(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_buddy_man_on_roster_remove_reply_thunk(c: &mut Cpu) {
    adapt(c, e_buddy_man_on_roster_remove_reply_thunk)
}

fn e_buddy_man_on_roster_remove_reply_thunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(buddy_man_on_roster_remove_reply_thunk(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_buddy_man_on_roster_add_reply_thunk(c: &mut Cpu) {
    adapt(c, e_buddy_man_on_roster_add_reply_thunk)
}

fn e_buddy_man_on_roster_add_reply_thunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(buddy_man_on_roster_add_reply_thunk(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_buddy_man_on_send_message_reply_thunk(c: &mut Cpu) {
    adapt(c, e_buddy_man_on_send_message_reply_thunk)
}

fn e_buddy_man_on_send_message_reply_thunk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(buddy_man_on_send_message_reply_thunk(
        c,
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_setup_man_client_recv_msg5(c: &mut Cpu) {
    adapt(c, e_setup_man_client_recv_msg5)
}

fn e_setup_man_client_recv_msg5(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(setup_man_client_recv_msg5(c, a.w(0), a.w(1))?))
}

fn a_setup_man_client_recv_msg4(c: &mut Cpu) {
    adapt(c, e_setup_man_client_recv_msg4)
}

fn e_setup_man_client_recv_msg4(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(setup_man_client_recv_msg4(c, a.w(0), a.w(1))?))
}

fn a_csetup_man_host_recv_msg9(c: &mut Cpu) {
    adapt(c, e_csetup_man_host_recv_msg9)
}

fn e_csetup_man_host_recv_msg9(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(csetup_man_host_recv_msg9(c, a.w(1), a.w(2))?))
}

fn a_csetupman_host_recv_msg11(c: &mut Cpu) {
    adapt(c, e_csetupman_host_recv_msg11)
}

fn e_csetupman_host_recv_msg11(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(csetupman_host_recv_msg11(c, a.d(0))?))
}

fn a_setup_man_client_recv_msg7(c: &mut Cpu) {
    adapt(c, e_setup_man_client_recv_msg7)
}

fn e_setup_man_client_recv_msg7(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(setup_man_client_recv_msg7(c, a.w(1))?))
}

fn a_csetup_man_client_recv_msg8(c: &mut Cpu) {
    adapt(c, e_csetup_man_client_recv_msg8)
}

fn e_csetup_man_client_recv_msg8(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(csetup_man_client_recv_msg8(c, a.w(1), a.w(2))?))
}

fn a_csetup_man_client_recv_msg9(c: &mut Cpu) {
    adapt(c, e_csetup_man_client_recv_msg9)
}

fn e_csetup_man_client_recv_msg9(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(csetup_man_client_recv_msg9(c, a.w(1), a.w(2))?))
}

fn a_csetup_man_client_recv_msg10(c: &mut Cpu) {
    adapt(c, e_csetup_man_client_recv_msg10)
}

fn e_csetup_man_client_recv_msg10(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(csetup_man_client_recv_msg10(c, a.w(0), a.w(1))?))
}

/// The replacements of this unit: (address, adapter, name).
/// PathData_ReadVec3 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_data_read_vec3(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026ba48;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_data_read_vec3)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = path_data_read_vec3(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        finish_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PathData_ReadInt called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_data_read_int(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026ba68;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_data_read_int)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = path_data_read_int(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        finish_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PathData_ReadFloat called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_data_read_float(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0026ba88;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_data_read_float)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = path_data_read_float(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        finish_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0026_ba48, a_path_data_read_vec3, "PathData_ReadVec3"),
    (0x0026_ba68, a_path_data_read_int, "PathData_ReadInt"),
    (0x0026_ba88, a_path_data_read_float, "PathData_ReadFloat"),
    (0x0026_8950, a_c_challenger_dtor, "cChallenger_dtor"),
    (
        0x0026_8a90,
        a_lobby_man_on_user_list_changed_thunk,
        "LobbyMan_OnUserListChanged_Thunk",
    ),
    (
        0x0026_8ab8,
        a_lobby_man_on_room_list_changed_thunk,
        "LobbyMan_OnRoomListChanged_Thunk",
    ),
    (
        0x0026_8ae0,
        a_lobby_man_on_rank_list_changed_thunk,
        "LobbyMan_OnRankListChanged_Thunk",
    ),
    (
        0x0026_8b08,
        a_lobby_man_on_recv_debug_thunk,
        "LobbyMan_OnRecvDebug_Thunk",
    ),
    (
        0x0026_8b30,
        a_lobby_man_on_message_thunk,
        "LobbyMan_OnMessage_Thunk",
    ),
    (
        0x0026_8b58,
        a_lobby_man_on_disconnect_thunk,
        "LobbyMan_OnDisconnect_Thunk",
    ),
    (
        0x0026_8b80,
        a_lobby_man_on_game_start_thunk,
        "LobbyMan_OnGameStart_Thunk",
    ),
    (
        0x0026_8ba8,
        a_lobby_man_on_connect_reply_thunk,
        "LobbyMan_OnConnectReply_Thunk",
    ),
    (
        0x0026_8bd0,
        a_lobby_man_on_create_account_reply_thunk,
        "LobbyMan_OnCreateAccountReply_Thunk",
    ),
    (
        0x0026_8bf8,
        a_lobby_man_on_edit_account_reply_thunk,
        "LobbyMan_OnEditAccountReply_Thunk",
    ),
    (
        0x0026_8c20,
        a_lobby_man_on_lost_by_email_reply_thunk,
        "LobbyMan_OnLostByEmailReply_Thunk",
    ),
    (
        0x0026_8c48,
        a_lobby_man_on_lost_by_name_reply_thunk,
        "LobbyMan_OnLostByNameReply_Thunk",
    ),
    (
        0x0026_8c70,
        a_lobby_man_on_login_reply_thunk,
        "LobbyMan_OnLoginReply_Thunk",
    ),
    (
        0x0026_8c98,
        a_lobby_man_on_select_persona_reply_thunk,
        "LobbyMan_OnSelectPersonaReply_Thunk",
    ),
    (
        0x0026_8cc0,
        a_lobby_man_on_own_stats_reply_thunk,
        "LobbyMan_OnOwnStatsReply_Thunk",
    ),
    (
        0x0026_8ce8,
        a_lobby_man_on_create_persona_reply_thunk,
        "LobbyMan_OnCreatePersonaReply_Thunk",
    ),
    (
        0x0026_8d10,
        a_lobby_man_on_delete_persona_reply_thunk,
        "LobbyMan_OnDeletePersonaReply_Thunk",
    ),
    (
        0x0026_8d38,
        a_lobby_man_on_move_to_room_reply_thunk,
        "LobbyMan_OnMoveToRoomReply_Thunk",
    ),
    (
        0x0026_8d60,
        a_lobby_man_on_create_room_reply_thunk,
        "LobbyMan_OnCreateRoomReply_Thunk",
    ),
    (
        0x0026_8d88,
        a_lobby_man_on_ping_reply_thunk,
        "LobbyMan_OnPingReply_Thunk",
    ),
    (
        0x0026_8db0,
        a_lobby_man_on_report_user_reply_thunk,
        "LobbyMan_OnReportUserReply_Thunk",
    ),
    (
        0x0026_8dd8,
        a_lobby_man_on_news_reply_thunk,
        "LobbyMan_OnNewsReply_Thunk",
    ),
    (
        0x0026_8e00,
        a_lobby_man_on_snapshot_reply_thunk,
        "LobbyMan_OnSnapshotReply_Thunk",
    ),
    (
        0x0026_8e28,
        a_lobby_man_on_lookup_user_reply_thunk,
        "LobbyMan_OnLookupUserReply_Thunk",
    ),
    (
        0x0026_8e78,
        a_lobby_man_on_quick_play_reply_thunk,
        "LobbyMan_OnQuickPlayReplyThunk",
    ),
    (
        0x0026_8ea0,
        a_lobby_man_on_chal_reply_thunk,
        "LobbyMan_OnChalReplyThunk",
    ),
    (
        0x0026_8ec8,
        a_lobby_man_on_mesg_reply_thunk,
        "LobbyMan_OnMesgReplyThunk",
    ),
    (
        0x0026_8ef0,
        a_lobby_man_on_rank_reply_thunk,
        "LobbyMan_OnRankReplyThunk",
    ),
    (
        0x0026_8f18,
        a_buddy_man_on_connect_event_thunk,
        "BuddyMan_OnConnectEventThunk",
    ),
    (
        0x0026_8f40,
        a_buddy_man_on_message_received_thunk,
        "BuddyMan_OnMessageReceivedThunk",
    ),
    (
        0x0026_8f68,
        a_buddy_man_on_roster_event_thunk,
        "BuddyMan_OnRosterEventThunk",
    ),
    (
        0x0026_8f90,
        a_buddy_man_on_roster_remove_reply_thunk,
        "BuddyMan_OnRosterRemoveReplyThunk",
    ),
    (
        0x0026_8fb8,
        a_buddy_man_on_roster_add_reply_thunk,
        "BuddyMan_OnRosterAddReplyThunk",
    ),
    (
        0x0026_8fe0,
        a_buddy_man_on_send_message_reply_thunk,
        "BuddyMan_OnSendMessageReplyThunk",
    ),
    (
        0x0026_9188,
        a_setup_man_client_recv_msg5,
        "cSetupMan_ClientRecvMsg5",
    ),
    (
        0x0026_93c0,
        a_setup_man_client_recv_msg4,
        "cSetupMan_ClientRecvMsg4",
    ),
    (
        0x0026_9538,
        a_csetup_man_host_recv_msg9,
        "cSetupMan_HostRecvMsg9",
    ),
    (
        0x0026_9608,
        a_csetupman_host_recv_msg11,
        "cSetupMan_HostRecvMsg11",
    ),
    (
        0x0026_9890,
        a_setup_man_client_recv_msg7,
        "cSetupMan_ClientRecvMsg7",
    ),
    (
        0x0026_9948,
        a_csetup_man_client_recv_msg8,
        "cSetupMan_ClientRecvMsg8",
    ),
    (
        0x0026_9a18,
        a_csetup_man_client_recv_msg9,
        "cSetupMan_ClientRecvMsg9",
    ),
    (
        0x0026_9ae0,
        a_csetup_man_client_recv_msg10,
        "cSetupMan_ClientRecvMsg10",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};

    /// This module's gate word and magic (`target/gate/native/n29/gates.tsv` row `bxstringctor`).
    const GATE: u32 = DATA + 0x41b0;
    const MAGIC: u32 = 0x5e29_0007;

    /// This module's fixture range (`DATA + 0x174_0000 .. DATA + 0x178_0000`).
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const RET_CELL: u32 = F + 0x40;
    const FAKE_TAG: u32 = F + 0x20;
    const CFG: u32 = F + 0x80;
    const SELF: u32 = F + 0x100;
    const MSG: u32 = F + 0x200;
    const SRC: u32 = F + 0x300;
    const DST: u32 = F + 0x340;
    const MGR: u32 = F + 0x400;
    const MGR2: u32 = F + 0x500;
    const HEAD: u32 = F + 0x700;
    const NEXT: u32 = F + 0x780;
    const HEAD2: u32 = F + 0x800;
    const NEXT2: u32 = F + 0x880;
    const HEAD3: u32 = F + 0x900;
    const NEXT3: u32 = F + 0x980;
    const ALLOC_COUNT: u32 = F + 0xa00;
    const NODES: u32 = F + 0x1000;

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng) -> u64 {
        (r.next_u32() as u64) << 32
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_alloc_body(c: &mut Cpu) {
        let n = c.bus.read32(ALLOC_COUNT);
        c.bus.write32(ALLOC_COUNT, n.wrapping_add(1));
        if n == 0 {
            let mode = c.bus.read32(CFG);
            if mode & 1 != 0 {
                let next_head = if mode & 2 != 0 { HEAD3 } else { HEAD2 };
                c.bus.write32(MGR.wrapping_add(MGR_LIST_HEAD), next_head);
            }
            if mode & 2 != 0 {
                c.bus
                    .write32(GAME_GP.wrapping_sub(GP_SETUP_MANAGER_NEG), MGR2);
            }
        }
        let base = NODES.wrapping_add(0x100 * (n & 7));
        c.g[V0][0] = sx(base);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $tag:literal |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    // Keep each fake's body distinct (an identical fallback body would let the
                    // compiler merge the functions, and `hook` would skip the second slot).
                    $c.bus.write32(FAKE_TAG, $tag);
                    $body
                }
            )*

            /// Hook the fakes into the override slots (once per process) and open the gate.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }
    gated_fakes! {
        fake_lobby_man_on_user_list_changed_thunk s06 OVERRIDE_0025D6C0 f_0025d6c0__generated 0x0025_d6c0 |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_lobby_man_on_room_list_changed_thunk s06 OVERRIDE_002599B0 f_002599b0__generated 0x0025_99b0 |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_lobby_man_on_rank_list_changed_thunk s06 OVERRIDE_00259A60 f_00259a60__generated 0x0025_9a60 |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_lobby_man_on_recv_debug_thunk s06 OVERRIDE_002598A8 f_002598a8__generated 0x0025_98a8 |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_lobby_man_on_message_thunk s06 OVERRIDE_00259B10 f_00259b10__generated 0x0025_9b10 |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_lobby_man_on_disconnect_thunk s06 OVERRIDE_002598C8 f_002598c8__generated 0x0025_98c8 |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_lobby_man_on_game_start_thunk s06 OVERRIDE_0025A1D0 f_0025a1d0__generated 0x0025_a1d0 |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_lobby_man_on_connect_reply_thunk s06 OVERRIDE_0025B848 f_0025b848__generated 0x0025_b848 |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_lobby_man_on_create_account_reply_thunk s06 OVERRIDE_0025BD30 f_0025bd30__generated 0x0025_bd30 |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_lobby_man_on_edit_account_reply_thunk s06 OVERRIDE_0025C0C0 f_0025c0c0__generated 0x0025_c0c0 |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_lobby_man_on_lost_by_email_reply_thunk s06 OVERRIDE_0025C2D8 f_0025c2d8__generated 0x0025_c2d8 |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_lobby_man_on_lost_by_name_reply_thunk s06 OVERRIDE_0025C4F0 f_0025c4f0__generated 0x0025_c4f0 |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_lobby_man_on_login_reply_thunk s06 OVERRIDE_0025C8A8 f_0025c8a8__generated 0x0025_c8a8 |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_lobby_man_on_select_persona_reply_thunk s06 OVERRIDE_0025CEB0 f_0025ceb0__generated 0x0025_ceb0 |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_lobby_man_on_own_stats_reply_thunk s06 OVERRIDE_0025D048 f_0025d048__generated 0x0025_d048 |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_lobby_man_on_create_persona_reply_thunk s06 OVERRIDE_0025D2D8 f_0025d2d8__generated 0x0025_d2d8 |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_lobby_man_on_delete_persona_reply_thunk s06 OVERRIDE_0025D538 f_0025d538__generated 0x0025_d538 |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_lobby_man_on_move_to_room_reply_thunk s06 OVERRIDE_0025D8F8 f_0025d8f8__generated 0x0025_d8f8 |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_lobby_man_on_create_room_reply_thunk s06 OVERRIDE_0025DB80 f_0025db80__generated 0x0025_db80 |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_lobby_man_on_ping_reply_thunk s06 OVERRIDE_0025DDE0 f_0025dde0__generated 0x0025_dde0 |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_lobby_man_on_report_user_reply_thunk s06 OVERRIDE_0025DF98 f_0025df98__generated 0x0025_df98 |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_lobby_man_on_news_reply_thunk s06 OVERRIDE_0025E138 f_0025e138__generated 0x0025_e138 |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_lobby_man_on_snapshot_reply_thunk s06 OVERRIDE_0025E590 f_0025e590__generated 0x0025_e590 |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_lobby_man_on_lookup_user_reply_thunk s06 OVERRIDE_0025E7F0 f_0025e7f0__generated 0x0025_e7f0 |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_lobby_man_on_quick_play_reply_thunk s06 OVERRIDE_0025F030 f_0025f030__generated 0x0025_f030 |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_lobby_man_on_chal_reply_thunk s06 OVERRIDE_0025F8A0 f_0025f8a0__generated 0x0025_f8a0 |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_lobby_man_on_mesg_reply_thunk s06 OVERRIDE_0025FC20 f_0025fc20__generated 0x0025_fc20 |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_lobby_man_on_rank_reply_thunk s06 OVERRIDE_00260C68 f_00260c68__generated 0x0026_0c68 |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_buddy_man_on_connect_event_thunk s06 OVERRIDE_002615C8 f_002615c8__generated 0x0026_15c8 |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_buddy_man_on_message_received_thunk s06 OVERRIDE_00261A28 f_00261a28__generated 0x0026_1a28 |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_buddy_man_on_roster_event_thunk s06 OVERRIDE_00261770 f_00261770__generated 0x0026_1770 |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_buddy_man_on_roster_remove_reply_thunk s06 OVERRIDE_00261970 f_00261970__generated 0x0026_1970 |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_buddy_man_on_roster_add_reply_thunk s06 OVERRIDE_002618C0 f_002618c0__generated 0x0026_18c0 |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_buddy_man_on_send_message_reply_thunk s06 OVERRIDE_00261A20 f_00261a20__generated 0x0026_1a20 |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_cbxstring_ctor s10 OVERRIDE_00318260 f_00318260__generated 0x0031_8260 |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_mem_free s10 OVERRIDE_00317E50 f_00317e50__generated 0x0031_7e50 |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_send_character_msg s07 OVERRIDE_00264E50 f_00264e50__generated 0x0026_4e50 |c| { let v = c.bus.read64(RET_CELL); answer(c, v) };
        fake_alloc s10 OVERRIDE_00317D70 f_00317d70__generated 0x0031_7d70 |c| fake_alloc_body(c);
    }

    macro_rules! pair {
        ($new:ident, $adapter:ident) => {
            fn $new(c: &mut Cpu) {
                $adapter(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    macro_rules! thunk_case {
        ($test:ident, $new:ident, $entry:expr, $adapter:ident, $slot:expr) => {
            fn $new(c: &mut Cpu) {
                $adapter(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }

            #[test]
            fn $test() {
                fakes::boundary($new, 48, &|c, seed| {
                    let mut r = fakes::machine(c, seed, MAGIC as u64 ^ $entry as u64, 0);
                    c.pc = $entry;
                    arm(c);
                    let table = LOBBY_CALLBACKS.wrapping_add($slot);
                    let delta: i16 = match seed % 7 {
                        0 => 0,
                        1 => 1,
                        2 => -1,
                        3 => 0x7ff0,
                        4 => -0x8000,
                        5 => 0x1234,
                        _ => r.next_u32() as u16 as i16,
                    };
                    c.bus.write16(table, delta as u16);
                    c.g[A0][0] = full64(&mut r);
                    c.g[A1][0] = full64(&mut r);
                    c.g[A2][0] = full64(&mut r);
                    c.g[A3][0] = full64(&mut r);
                    c.f[12] = r.next_u32();
                    c.f[13] = r.next_u32();
                    c.bus.write64(RET_CELL, full64(&mut r));
                });
            }
        };
    }

    fn setup_post_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, SELF, 0x1a00 / 4);
        c.bus
            .write32(GAME_GP.wrapping_sub(GP_SETUP_MANAGER_NEG), MGR);
        c.bus.write32(MGR.wrapping_add(MGR_LIST_HEAD), HEAD);
        c.bus.write32(MGR2.wrapping_add(MGR_LIST_HEAD), HEAD2);
        c.bus.write32(HEAD.wrapping_add(4), NEXT);
        c.bus.write32(HEAD2.wrapping_add(4), NEXT2);
        c.bus.write32(HEAD3.wrapping_add(4), NEXT3);
        c.bus.write32(ALLOC_COUNT, 0);
        c.bus.write32(CFG, seed % 4);
        c.bus.write64(RET_CELL, full64(r));
    }

    fn setup_fixture(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        arm(c);
        setup_post_fixture(c, &mut r, seed);
        r
    }

    fn path_copy_boundary(new: fn(&mut Cpu), entry: u32) {
        fakes::boundary(new, 64, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
            c.pc = entry;
            arm(c);
            fill(c, &mut r, SRC, 4);
            fill(c, &mut r, DST, 4);
            let h0 = high_bits(&mut r);
            let mut h1 = high_bits(&mut r);
            let (lo0, lo1) = match seed % 4 {
                0 | 1 => (DST, DST),
                2 => (DST, SRC),
                _ => (SRC, DST),
            };
            if seed % 4 == 0 {
                let p = h0 | lo0 as u64;
                c.g[A0][0] = p;
                c.g[A1][0] = p;
            } else {
                if lo0 == lo1 && h0 == h1 {
                    h1 ^= 1u64 << 63;
                }
                c.g[A0][0] = h0 | lo0 as u64;
                c.g[A1][0] = h1 | lo1 as u64;
            }
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
        });
    }

    // --- PathData_ReadVec3 (0x26ba48). --------------------------------------------------------
    // Branches: whole-64 equal pointers (no call), same low word with different high word (call),
    // and distinct fixture pointers both ways (call); RAM diff checks the copied bytes.

    pair!(new_path_data_read_vec3, a_path_data_read_vec3);

    #[test]
    fn path_data_read_vec3_boundary() {
        path_copy_boundary(new_path_data_read_vec3, 0x0026_ba48);
    }

    // --- PathData_ReadInt (0x26ba68). ---------------------------------------------------------
    // Branches: same as PathData_ReadVec3 (no copy when the whole pointers match, 4-byte copy
    // otherwise).

    pair!(new_path_data_read_int, a_path_data_read_int);

    #[test]
    fn path_data_read_int_boundary() {
        path_copy_boundary(new_path_data_read_int, 0x0026_ba68);
    }

    // --- PathData_ReadFloat (0x26ba88). -------------------------------------------------------
    // Branches: same as PathData_ReadVec3 (no copy when the whole pointers match, 4-byte copy
    // otherwise).

    pair!(new_path_data_read_float, a_path_data_read_float);

    #[test]
    fn path_data_read_float_boundary() {
        path_copy_boundary(new_path_data_read_float, 0x0026_ba88);
    }

    // --- cChallenger_dtor (0x268950). ---------------------------------------------------------
    // Branches: flags bit 0 clear (two string destructor calls, no delete) and set (delete call
    // after the two destructor calls), with canonical/random/edge low words in the 64-bit flags
    // lane, incoming high-word garbage on `this`, and the `+0x3c` vtable store checked in RAM.

    pair!(new_c_challenger_dtor, a_c_challenger_dtor);

    #[test]
    fn c_challenger_dtor_boundary() {
        fakes::boundary(new_c_challenger_dtor, 48, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_8950, 0);
            c.pc = 0x0026_8950;
            arm(c);
            fill(c, &mut r, SELF, 0x80 / 4);
            c.bus.write64(RET_CELL, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r) | SELF as u64;
            c.g[A1][0] = match seed % 4 {
                0 => 0,
                1 => 1,
                2 => full64(&mut r) & !1u64,
                _ => full64(&mut r) | 1u64,
            };
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
        });
    }

    // --- LobbyMan / BuddyMan functor thunks. --------------------------------------------------
    // Branches: straight-line thunks; the table delta covers zero, positive, negative and the
    // 16-bit sign-extension extremes (-1, -0x8000, 0x7ff0, 0x1234, random), the incoming `a1`..
    // `a3` lanes are random whole 64-bit words (including noncanonical highs), and the fake
    // handler answers a random whole 64-bit `v0` checked through RESULT.

    thunk_case!(
        lobby_man_on_user_list_changed_thunk_boundary,
        new_lobby_man_on_user_list_changed_thunk,
        0x0026_8a90,
        a_lobby_man_on_user_list_changed_thunk,
        0x2fb0
    );

    thunk_case!(
        lobby_man_on_room_list_changed_thunk_boundary,
        new_lobby_man_on_room_list_changed_thunk,
        0x0026_8ab8,
        a_lobby_man_on_room_list_changed_thunk,
        0x2fb8
    );

    thunk_case!(
        lobby_man_on_rank_list_changed_thunk_boundary,
        new_lobby_man_on_rank_list_changed_thunk,
        0x0026_8ae0,
        a_lobby_man_on_rank_list_changed_thunk,
        0x2fc0
    );

    thunk_case!(
        lobby_man_on_recv_debug_thunk_boundary,
        new_lobby_man_on_recv_debug_thunk,
        0x0026_8b08,
        a_lobby_man_on_recv_debug_thunk,
        0x2ff0
    );

    thunk_case!(
        lobby_man_on_message_thunk_boundary,
        new_lobby_man_on_message_thunk,
        0x0026_8b30,
        a_lobby_man_on_message_thunk,
        0x2ff8
    );

    thunk_case!(
        lobby_man_on_disconnect_thunk_boundary,
        new_lobby_man_on_disconnect_thunk,
        0x0026_8b58,
        a_lobby_man_on_disconnect_thunk,
        0x3000
    );

    thunk_case!(
        lobby_man_on_game_start_thunk_boundary,
        new_lobby_man_on_game_start_thunk,
        0x0026_8b80,
        a_lobby_man_on_game_start_thunk,
        0x3008
    );

    thunk_case!(
        lobby_man_on_connect_reply_thunk_boundary,
        new_lobby_man_on_connect_reply_thunk,
        0x0026_8ba8,
        a_lobby_man_on_connect_reply_thunk,
        0x3020
    );

    thunk_case!(
        lobby_man_on_create_account_reply_thunk_boundary,
        new_lobby_man_on_create_account_reply_thunk,
        0x0026_8bd0,
        a_lobby_man_on_create_account_reply_thunk,
        0x3088
    );

    thunk_case!(
        lobby_man_on_edit_account_reply_thunk_boundary,
        new_lobby_man_on_edit_account_reply_thunk,
        0x0026_8bf8,
        a_lobby_man_on_edit_account_reply_thunk,
        0x30a8
    );

    thunk_case!(
        lobby_man_on_lost_by_email_reply_thunk_boundary,
        new_lobby_man_on_lost_by_email_reply_thunk,
        0x0026_8c20,
        a_lobby_man_on_lost_by_email_reply_thunk,
        0x30b0
    );

    thunk_case!(
        lobby_man_on_lost_by_name_reply_thunk_boundary,
        new_lobby_man_on_lost_by_name_reply_thunk,
        0x0026_8c48,
        a_lobby_man_on_lost_by_name_reply_thunk,
        0x30b8
    );

    thunk_case!(
        lobby_man_on_login_reply_thunk_boundary,
        new_lobby_man_on_login_reply_thunk,
        0x0026_8c70,
        a_lobby_man_on_login_reply_thunk,
        0x30e8
    );

    thunk_case!(
        lobby_man_on_select_persona_reply_thunk_boundary,
        new_lobby_man_on_select_persona_reply_thunk,
        0x0026_8c98,
        a_lobby_man_on_select_persona_reply_thunk,
        0x3118
    );

    thunk_case!(
        lobby_man_on_own_stats_reply_thunk_boundary,
        new_lobby_man_on_own_stats_reply_thunk,
        0x0026_8cc0,
        a_lobby_man_on_own_stats_reply_thunk,
        0x3120
    );

    thunk_case!(
        lobby_man_on_create_persona_reply_thunk_boundary,
        new_lobby_man_on_create_persona_reply_thunk,
        0x0026_8ce8,
        a_lobby_man_on_create_persona_reply_thunk,
        0x3138
    );

    thunk_case!(
        lobby_man_on_delete_persona_reply_thunk_boundary,
        new_lobby_man_on_delete_persona_reply_thunk,
        0x0026_8d10,
        a_lobby_man_on_delete_persona_reply_thunk,
        0x3140
    );

    thunk_case!(
        lobby_man_on_move_to_room_reply_thunk_boundary,
        new_lobby_man_on_move_to_room_reply_thunk,
        0x0026_8d38,
        a_lobby_man_on_move_to_room_reply_thunk,
        0x3148
    );

    thunk_case!(
        lobby_man_on_create_room_reply_thunk_boundary,
        new_lobby_man_on_create_room_reply_thunk,
        0x0026_8d60,
        a_lobby_man_on_create_room_reply_thunk,
        0x3158
    );

    thunk_case!(
        lobby_man_on_ping_reply_thunk_boundary,
        new_lobby_man_on_ping_reply_thunk,
        0x0026_8d88,
        a_lobby_man_on_ping_reply_thunk,
        0x3160
    );

    thunk_case!(
        lobby_man_on_report_user_reply_thunk_boundary,
        new_lobby_man_on_report_user_reply_thunk,
        0x0026_8db0,
        a_lobby_man_on_report_user_reply_thunk,
        0x3170
    );

    thunk_case!(
        lobby_man_on_news_reply_thunk_boundary,
        new_lobby_man_on_news_reply_thunk,
        0x0026_8dd8,
        a_lobby_man_on_news_reply_thunk,
        0x3178
    );

    thunk_case!(
        lobby_man_on_snapshot_reply_thunk_boundary,
        new_lobby_man_on_snapshot_reply_thunk,
        0x0026_8e00,
        a_lobby_man_on_snapshot_reply_thunk,
        0x31b0
    );

    thunk_case!(
        lobby_man_on_lookup_user_reply_thunk_boundary,
        new_lobby_man_on_lookup_user_reply_thunk,
        0x0026_8e28,
        a_lobby_man_on_lookup_user_reply_thunk,
        0x31b8
    );

    thunk_case!(
        lobby_man_on_quick_play_reply_thunk_boundary,
        new_lobby_man_on_quick_play_reply_thunk,
        0x0026_8e78,
        a_lobby_man_on_quick_play_reply_thunk,
        0x3210
    );

    thunk_case!(
        lobby_man_on_chal_reply_thunk_boundary,
        new_lobby_man_on_chal_reply_thunk,
        0x0026_8ea0,
        a_lobby_man_on_chal_reply_thunk,
        0x3248
    );

    thunk_case!(
        lobby_man_on_mesg_reply_thunk_boundary,
        new_lobby_man_on_mesg_reply_thunk,
        0x0026_8ec8,
        a_lobby_man_on_mesg_reply_thunk,
        0x3268
    );

    thunk_case!(
        lobby_man_on_rank_reply_thunk_boundary,
        new_lobby_man_on_rank_reply_thunk,
        0x0026_8ef0,
        a_lobby_man_on_rank_reply_thunk,
        0x3318
    );

    thunk_case!(
        buddy_man_on_connect_event_thunk_boundary,
        new_buddy_man_on_connect_event_thunk,
        0x0026_8f18,
        a_buddy_man_on_connect_event_thunk,
        0x3340
    );

    thunk_case!(
        buddy_man_on_message_received_thunk_boundary,
        new_buddy_man_on_message_received_thunk,
        0x0026_8f40,
        a_buddy_man_on_message_received_thunk,
        0x3348
    );

    thunk_case!(
        buddy_man_on_roster_event_thunk_boundary,
        new_buddy_man_on_roster_event_thunk,
        0x0026_8f68,
        a_buddy_man_on_roster_event_thunk,
        0x3350
    );

    thunk_case!(
        buddy_man_on_roster_remove_reply_thunk_boundary,
        new_buddy_man_on_roster_remove_reply_thunk,
        0x0026_8f90,
        a_buddy_man_on_roster_remove_reply_thunk,
        0x3380
    );

    thunk_case!(
        buddy_man_on_roster_add_reply_thunk_boundary,
        new_buddy_man_on_roster_add_reply_thunk,
        0x0026_8fb8,
        a_buddy_man_on_roster_add_reply_thunk,
        0x3388
    );

    thunk_case!(
        buddy_man_on_send_message_reply_thunk_boundary,
        new_buddy_man_on_send_message_reply_thunk,
        0x0026_8fe0,
        a_buddy_man_on_send_message_reply_thunk,
        0x33a0
    );

    // --- setup_man_client_recv_msg5 (0x00269188). --------------------------------------------
    // Branches: straight-line poster; manager read before the first allocation and head read
    // after it. The fake allocator mutates the manager head and/or the gp manager slot on the
    // first allocation (CFG modes 0..3) so a wrong read order shows in RAM. The defensive
    // `list + 8 == 0` skip is unreachable with a real allocator.

    pair!(new_setup_man_client_recv_msg5, a_setup_man_client_recv_msg5);

    #[test]
    fn setup_man_client_recv_msg5_boundary() {
        fakes::boundary(new_setup_man_client_recv_msg5, 36, &|c, seed| {
            let mut r = setup_fixture(c, seed, 0x0026_9188);
            c.g[A0][0] = high_bits(&mut r) | SELF as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
        });
    }

    // --- setup_man_client_recv_msg4 (0x002693c0). --------------------------------------------
    // Branches: straight-line poster; manager read before the first allocation and head read
    // after it. The fake allocator mutates the manager head and/or the gp manager slot on the
    // first allocation (CFG modes 0..3) so a wrong read order shows in RAM. The defensive
    // `list + 8 == 0` skip is unreachable with a real allocator.

    pair!(new_setup_man_client_recv_msg4, a_setup_man_client_recv_msg4);

    #[test]
    fn setup_man_client_recv_msg4_boundary() {
        fakes::boundary(new_setup_man_client_recv_msg4, 36, &|c, seed| {
            let mut r = setup_fixture(c, seed, 0x0026_93c0);
            c.g[A0][0] = high_bits(&mut r) | SELF as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
        });
    }

    // --- csetup_man_host_recv_msg9 (0x00269538). ---------------------------------------------
    // Branches: straight-line poster; manager and head read after the first allocation (and its
    // message stores). CFG modes 0..3 mutate the manager head / gp slot on the first allocation
    // to check that order. The defensive `list + 8 == 0` skip is unreachable with a real allocator.

    pair!(new_csetup_man_host_recv_msg9, a_csetup_man_host_recv_msg9);

    #[test]
    fn csetup_man_host_recv_msg9_boundary() {
        fakes::boundary(new_csetup_man_host_recv_msg9, 36, &|c, seed| {
            let mut r = setup_fixture(c, seed, 0x0026_9538);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
        });
    }

    // --- csetupman_host_recv_msg11 (0x00269608). ---------------------------------------------
    // Branches: message type < 6 (no store), 6..7 -> store 8, 9 -> store 10, other (8, 10, 11)
    // no store, and negative 0xffff_ffff (signed < 6); plus CFG modes 0..3 mutating the manager
    // head / gp slot on the first allocation. The `list + 8 == 0` skip is unreachable.

    pair!(new_csetupman_host_recv_msg11, a_csetupman_host_recv_msg11);

    #[test]
    fn csetupman_host_recv_msg11_boundary() {
        fakes::boundary(new_csetupman_host_recv_msg11, 36, &|c, seed| {
            let mut r = setup_fixture(c, seed, 0x0026_9608);
            let kinds = [0u32, 5, 6, 7, 8, 9, 10, 11, 0xffff_ffff];
            c.bus.write32(MSG, kinds[(seed % 9) as usize]);
            c.g[A0][0] = high_bits(&mut r) | MSG as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
        });
    }

    // --- setup_man_client_recv_msg7 (0x00269890). --------------------------------------------
    // Branches: straight-line poster; manager and head read after the first allocation and its
    // message stores. CFG modes 0..3 mutate the manager head / gp slot on the first allocation.
    // The defensive `list + 8 == 0` skip is unreachable with a real allocator.

    pair!(new_setup_man_client_recv_msg7, a_setup_man_client_recv_msg7);

    #[test]
    fn setup_man_client_recv_msg7_boundary() {
        fakes::boundary(new_setup_man_client_recv_msg7, 36, &|c, seed| {
            let mut r = setup_fixture(c, seed, 0x0026_9890);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
        });
    }

    // --- csetup_man_client_recv_msg8 (0x00269948). -------------------------------------------
    // Branches: straight-line poster; manager and head read after the first allocation (and its
    // message stores). CFG modes 0..3 mutate the manager head / gp slot on the first allocation
    // to check that order. The defensive `list + 8 == 0` skip is unreachable with a real allocator.

    pair!(
        new_csetup_man_client_recv_msg8,
        a_csetup_man_client_recv_msg8
    );

    #[test]
    fn csetup_man_client_recv_msg8_boundary() {
        fakes::boundary(new_csetup_man_client_recv_msg8, 36, &|c, seed| {
            let mut r = setup_fixture(c, seed, 0x0026_9948);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
        });
    }

    // --- csetup_man_client_recv_msg9 (0x00269a18). --------------------------------------------
    // Branches: straight-line poster; manager and head read after the first allocation and its
    // message stores. CFG modes 0..3 mutate the manager head / gp slot on the first allocation.
    // The defensive `list + 8 == 0` skip is unreachable with a real allocator.

    pair!(
        new_csetup_man_client_recv_msg9,
        a_csetup_man_client_recv_msg9
    );

    #[test]
    fn csetup_man_client_recv_msg9_boundary() {
        fakes::boundary(new_csetup_man_client_recv_msg9, 36, &|c, seed| {
            let mut r = setup_fixture(c, seed, 0x0026_9a18);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
        });
    }

    // --- csetup_man_client_recv_msg10 (0x00269ae0). -------------------------------------------
    // Branches: straight-line poster; `*self` written before the first allocation, manager and
    // head read after it. CFG modes 0..3 mutate the manager head / gp slot on the first
    // allocation. The defensive `list + 8 == 0` skip is unreachable with a real allocator.

    pair!(
        new_csetup_man_client_recv_msg10,
        a_csetup_man_client_recv_msg10
    );

    #[test]
    fn csetup_man_client_recv_msg10_boundary() {
        fakes::boundary(new_csetup_man_client_recv_msg10, 36, &|c, seed| {
            let mut r = setup_fixture(c, seed, 0x0026_9ae0);
            c.g[A0][0] = high_bits(&mut r) | SELF as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
        });
    }
}
