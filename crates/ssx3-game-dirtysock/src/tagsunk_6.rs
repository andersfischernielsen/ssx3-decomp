//! `tagsunk_6` (dirtysock), native (`docs/plans/single-loop.md`, cluster n21, list
//! `list-n21-dirtysock-tagsunk-6`): the net-event clone/destructor pairs, the lobby and buddy
//! query/wrapper functions, the front-end connection-manager ctor wrappers, the shared-login
//! request/seek wrappers, the USB-keyboard and VOIP wrappers, the socket disconnect wrapper and
//! the connection-manager update (`Net_UpdateConnect`).
//!
//! Objects stay in guest RAM at their addresses and layouts, through the named offsets below.
//! Calls to every other function stay `gcall` by address (same-unit calls included) so the call
//! logs match the old bodies'. Clone/dtor results that the old twins leave in `v0` whole
//! (allocator pointers, callee answers, `lw` sign-extended words) are returned as `u64`; the
//! `v0`-less destructors and `Net_UpdateConnect` return `()`.
//!
//! Floats: `Net_UpdateConnect` uses `FpuF32` for the timer comparison (`c.lt.s` against `0.0`)
//! and the PS2 `sub.s` countdown (`timer - frame_time`). No other function touches the FPU.
//! Not reproduced on purpose: cycle charges, stack frames and saved registers, the private stack
//! words `Net_UpdateConnect` uses for the list-head spill and node spill (kept as Rust locals),
//! stale argument registers for callees that ignore them, and event delivery (none of these
//! functions loop). Kernel services: none.

use crate::abi::set_ret;
use crate::call::{Unwound, gcall};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const STRCASECMP: u32 = 0x0041_aa88;
const PS2_MEMCARD_START_SEEK_FILE: u32 = 0x002c_6a60;

// --- Guest data, tables and offsets. -----------------------------------------------------------

/// `gp`-relative globals.
const LOBBY_MAN_GP: i32 = -0xc8;
const NET_LOBBY_MAN_GP: i32 = -0xc8;
const NET_COMM_SYSTEM_GP: i32 = -0x238;
const APP_GP: i32 = -0x848;
const SHARED_LOGIN_MAN_GP: i32 = 0x2e0;
const SHARED_LOGIN_MEMCARD_GP: i32 = 0x2e8;
const SHARED_LOGIN_CARD_OP_GP: i32 = 0x2e4;
const USB_KEYBOARD_GP: i32 = 0x300;
const SHARED_LOGIN_MAN_CARD_OP: u32 = 0x5;

/// The allocator tag strings.
const ALLOC_TAG_EVENT: u32 = 0x0048_0488;
const ALLOC_TAG_NODE: u32 = 0x0048_04a8;
const ALLOC_TAG_LOBBY_MAN: u32 = 0x0048_0838;
const ALLOC_TAG_SHARED_LOGIN: u32 = 0x0048_0f30;
const ALLOC_TAG_USB_KEYBOARD: u32 = 0x0048_1090;
const ALLOC_FLAGS: u32 = 0x2000_0000;

/// Net-event vtables and four-character type tags.
const VT_NET_EVENT_BASE: u32 = 0x0048_12b0;
const VT_NET_EVENT_E2_CLONE: u32 = 0x0048_1210;
const VT_NET_EVENT_102_TOOY: u32 = 0x0048_11f0;
const VT_NET_EVENT_102_LOCK: u32 = 0x0048_11d0;
const VT_NET_EVENT_102_DOWN: u32 = 0x0048_11b0;
const VT_NET_EVENT_E3: u32 = 0x0048_1190;
const VT_NET_EVENT_E5: u32 = 0x0048_1170;
const VT_NET_EVENT_FB: u32 = 0x0048_1150;
const VT_NET_EVENT_FC: u32 = 0x0048_1130;
const NET_EVENT_TYPE_TOOY: u32 = 0x0000_0102;
const NET_EVENT_TYPE_E5: u32 = 0x0000_00e5;
const NET_EVENT_TYPE_FB: u32 = 0x0000_00fb;
const NET_EVENT_TYPE_FC: u32 = 0x0000_00fc;
const NET_EVENT_TYPE_E3: u32 = 0x0000_00e3;
const NET_EVENT_TYPE_E2: u32 = 0x0000_00e2;
const NET_EVENT_TAG_TOOY: u32 = 0x746f_6f79;
const NET_EVENT_TAG_LOCK: u32 = 0x6c6f_636b;
const NET_EVENT_TAG_DOWN: u32 = 0x646f_776e;
const NET_EVENT_TYPE_105: u32 = 0x0000_0105;

/// `NetEvent*` fields.
const NET_EVENT_TYPE: u32 = 0x0;
const NET_EVENT_VTABLE: u32 = 0x4;

/// `LobbyMan` fields used here.
const LOBBY_MAN_STATE: u32 = 0x0;
const LOBBY_MAN_REQUEST_ID: u32 = 0x40;
const LOBBY_MAN_API: u32 = 0x54;
const LOBBY_MAN_PERSONAS: u32 = 0x70;
const LOBBY_MAN_OPPONENT: u32 = 0x98;
const LOBBY_MAN_EVENT_HEAD: u32 = 0xf0;

/// Buddy roster entry flags word and the tested bits.
const ROSTER_ENTRY_FLAGS: u32 = 0xa8;
const ROSTER_BUDDY_FLAG: u32 = 0x4;
const ROSTER_BLOCKED_FLAG: u32 = 0x200;

/// `cVoipMan` fields.
const VOIP_MAN_ACTIVE: u32 = 0x4;

/// `LobbyApi` / `FENetHook` vtables.
const VT_FENET_HOOK: u32 = 0x0048_10c8;
const VT_FENET_HOOK2: u32 = 0x0048_10b0;

/// `LobbyMan` message/abort-challenge strings.
const STR_DECLINE: u32 = 0x004a_3270;
const STR_ABORT_CHAL: u32 = 0x0048_07f8;

/// `cCommSystem` / `SSXApp` fields and the connection-manager state/timer.
const COMM_SYSTEM_STATE: u32 = 0x20;
const COMM_SYSTEM_ERROR: u32 = 0x28;
const APP_TIMER_PERIOD: u32 = 0x14;
const CONN_STATE_CONNECTING: u32 = 1;
const CONN_STATE_CONNECTED: u32 = 2;
const COMM_STATE_CONNECTED: u32 = 5;
const COMM_STATE_FAILED: u32 = 6;
const NET_TIMEOUT_ERROR: u32 = 0x2d3f_3f3f;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn gp(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
}

// --- Net-event clones and destructors. --------------------------------------------------------

/// `NetEventE2* NetEventE2_Clone(NetEventE2* self)` (0x2681b0): allocate 0xc bytes, set the type
/// and vtable, construct the string at +8 from `self+8`, and return the clone.
pub fn net_event_e2_clone(c: &mut Cpu, this: u32) -> R<u64> {
    ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, 0xc, ALLOC_TAG_EVENT, ALLOC_FLAGS, 0)?;
    let clone_full = c.g[V0][0];
    let clone = clone_full as u32;
    let s = rd32(c, this.wrapping_add(0x8));
    wr32(
        c,
        clone.wrapping_add(NET_EVENT_VTABLE),
        VT_NET_EVENT_E2_CLONE,
    );
    wr32(c, clone.wrapping_add(NET_EVENT_TYPE), NET_EVENT_TYPE_E2);
    ssx3_game_bx::bxstring::call_bx_string_ctor_cstr(c, clone.wrapping_add(0x8), s)?;
    Ok(clone_full)
}

/// `void NetEvent102Tooy_dtor(NetEvent102Tooy* self, int flags)` (0x268210): republish the net
/// event vtable and delete `self` when bit 0 of `flags` is set.
pub fn net_event102_tooy_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    wr32(c, this.wrapping_add(NET_EVENT_VTABLE), VT_NET_EVENT_BASE);
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `NetEvent102Tooy* NetEvent102Tooy_Clone(NetEvent102Tooy* self)` (0x268240): allocate 0x10
/// bytes, fill type/vtable/tag and copy `self+0xc`.
pub fn net_event102_tooy_clone(c: &mut Cpu, this: u32) -> R<u64> {
    ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, 0x10, ALLOC_TAG_EVENT, ALLOC_FLAGS, 0)?;
    let clone_full = c.g[V0][0];
    let clone = clone_full as u32;
    let f0c = rd32(c, this.wrapping_add(0xc));
    wr32(c, clone, NET_EVENT_TYPE_TOOY);
    wr32(c, clone.wrapping_add(0x8), NET_EVENT_TAG_TOOY);
    wr32(c, clone.wrapping_add(0x4), VT_NET_EVENT_102_TOOY);
    wr32(c, clone.wrapping_add(0xc), f0c);
    Ok(clone_full)
}

/// `void NetEvent102Lock_dtor(NetEvent102Lock* self, int flags)` (0x2682a8): destroy the two
/// strings at +0x10 and +0xc, republish the vtable and delete on bit 0.
pub fn net_event102_lock_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    ssx3_game_bx::bxstring::call_bx_string_dtor(c, this.wrapping_add(0x10), 2)?;
    ssx3_game_bx::bxstring::call_bx_string_dtor(c, this.wrapping_add(0xc), 2)?;
    wr32(c, this.wrapping_add(NET_EVENT_VTABLE), VT_NET_EVENT_BASE);
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `NetEvent102Lock* NetEvent102Lock_Clone(NetEvent102Lock* self)` (0x268308): allocate 0x14
/// bytes, fill type/vtable/tag, construct the strings at +0xc and +0x10 from `self+0xc/+0x10`.
pub fn net_event102_lock_clone(c: &mut Cpu, this: u32) -> R<u64> {
    ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, 0x14, ALLOC_TAG_EVENT, ALLOC_FLAGS, 0)?;
    let clone_full = c.g[V0][0];
    let clone = clone_full as u32;
    let f10 = rd32(c, this.wrapping_add(0x10));
    let f0c = rd32(c, this.wrapping_add(0xc));
    wr32(c, clone.wrapping_add(0x8), NET_EVENT_TAG_LOCK);
    wr32(c, clone.wrapping_add(0x4), VT_NET_EVENT_102_LOCK);
    wr32(c, clone, NET_EVENT_TYPE_TOOY);
    ssx3_game_bx::bxstring::call_bx_string_ctor_cstr(c, clone.wrapping_add(0xc), f0c)?;
    ssx3_game_bx::bxstring::call_bx_string_ctor_cstr(c, clone.wrapping_add(0x10), f10)?;
    Ok(clone_full)
}

/// `void NetEvent102Down_dtor(NetEvent102Down* self, int flags)` (0x268398): destroy the string
/// at +0xc, republish the vtable and delete on bit 0.
pub fn net_event102_down_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    ssx3_game_bx::bxstring::call_bx_string_dtor(c, this.wrapping_add(0xc), 2)?;
    wr32(c, this.wrapping_add(NET_EVENT_VTABLE), VT_NET_EVENT_BASE);
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `NetEvent102Down* NetEvent102Down_Clone(NetEvent102Down* self)` (0x2683f0): allocate 0x10
/// bytes, fill type/vtable/tag and construct the string at +0xc from `self+0xc`.
pub fn net_event102_down_clone(c: &mut Cpu, this: u32) -> R<u64> {
    ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, 0x10, ALLOC_TAG_EVENT, ALLOC_FLAGS, 0)?;
    let clone_full = c.g[V0][0];
    let clone = clone_full as u32;
    let f0c = rd32(c, this.wrapping_add(0xc));
    wr32(c, clone.wrapping_add(0x4), VT_NET_EVENT_102_DOWN);
    wr32(c, clone.wrapping_add(0x8), NET_EVENT_TAG_DOWN);
    wr32(c, clone, NET_EVENT_TYPE_TOOY);
    ssx3_game_bx::bxstring::call_bx_string_ctor_cstr(c, clone.wrapping_add(0xc), f0c)?;
    Ok(clone_full)
}

/// `void NetEventE3_dtor(NetEventE3* self, int flags)` (0x268460): destroy the strings at +0xc
/// and +8, republish the vtable and delete on bit 0.
pub fn net_event_e3_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    ssx3_game_bx::bxstring::call_bx_string_dtor(c, this.wrapping_add(0xc), 2)?;
    ssx3_game_bx::bxstring::call_bx_string_dtor(c, this.wrapping_add(0x8), 2)?;
    wr32(c, this.wrapping_add(NET_EVENT_VTABLE), VT_NET_EVENT_BASE);
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `NetEventE3* NetEventE3_Clone(NetEventE3* self)` (0x2684c0): allocate 0x2c bytes, fill
/// type/vtable, construct the strings at +8 and +0xc from `self+8/+0xc`, copy +0x10/+0x14 and
/// copy the two unaligned qwords at +0x18/+0x20 and the word at +0x28.
pub fn net_event_e3_clone(c: &mut Cpu, this: u32) -> R<u64> {
    ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, 0x2c, ALLOC_TAG_EVENT, ALLOC_FLAGS, 0)?;
    let clone_full = c.g[V0][0];
    let clone = clone_full as u32;
    let f8 = rd32(c, this.wrapping_add(0x8));
    wr32(c, clone.wrapping_add(0x4), VT_NET_EVENT_E3);
    wr32(c, clone, NET_EVENT_TYPE_E3);
    let f0c = rd32(c, this.wrapping_add(0xc));
    let f10 = rd32(c, this.wrapping_add(0x10));
    let f14 = rd32(c, this.wrapping_add(0x14));
    ssx3_game_bx::bxstring::call_bx_string_ctor_cstr(c, clone.wrapping_add(0x8), f8)?;
    ssx3_game_bx::bxstring::call_bx_string_ctor_cstr(c, clone.wrapping_add(0xc), f0c)?;
    wr32(c, clone.wrapping_add(0x10), f10);
    wr32(c, clone.wrapping_add(0x14), f14);
    let q0 = Addr(this.wrapping_add(0x18)).read_u64_unaligned(c);
    let q1 = Addr(this.wrapping_add(0x20)).read_u64_unaligned(c);
    let w28 = rd32(c, this.wrapping_add(0x28));
    Addr(clone.wrapping_add(0x18)).write_u64_unaligned(c, q0);
    Addr(clone.wrapping_add(0x20)).write_u64_unaligned(c, q1);
    wr32(c, clone.wrapping_add(0x28), w28);
    Ok(clone_full)
}

/// `void NetEventE5_dtor(NetEventE5* self, int flags)` (0x268588): destroy the string at +8,
/// republish the vtable and delete on bit 0.
pub fn net_event_e5_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    ssx3_game_bx::bxstring::call_bx_string_dtor(c, this.wrapping_add(0x8), 2)?;
    wr32(c, this.wrapping_add(NET_EVENT_VTABLE), VT_NET_EVENT_BASE);
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `NetEventE5* NetEventE5_Clone(NetEventE5* self)` (0x2685e0): allocate 0x10 bytes, fill
/// type/vtable, construct the string at +8 from `self+8`, copy `self+0xc`.
pub fn net_event_e5_clone(c: &mut Cpu, this: u32) -> R<u64> {
    ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, 0x10, ALLOC_TAG_EVENT, ALLOC_FLAGS, 0)?;
    let clone_full = c.g[V0][0];
    let clone = clone_full as u32;
    let f0c = rd32(c, this.wrapping_add(0xc));
    let f8 = rd32(c, this.wrapping_add(0x8));
    wr32(c, clone.wrapping_add(0x4), VT_NET_EVENT_E5);
    wr32(c, clone, NET_EVENT_TYPE_E5);
    ssx3_game_bx::bxstring::call_bx_string_ctor_cstr(c, clone.wrapping_add(0x8), f8)?;
    wr32(c, clone.wrapping_add(0xc), f0c);
    Ok(clone_full)
}

/// `void NetEventFB_dtor(NetEventFB* self, int flags)` (0x268658): republish the net event
/// vtable and delete `self` when bit 0 of `flags` is set.
pub fn net_event_fb_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    wr32(c, this.wrapping_add(NET_EVENT_VTABLE), VT_NET_EVENT_BASE);
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `NetEventFB* NetEventFB_Clone(NetEventFB* self)` (0x268688): allocate 0x10 bytes, fill
/// type/vtable and copy the two words at `self+8/+0xc`.
pub fn net_event_fb_clone(c: &mut Cpu, this: u32) -> R<u64> {
    ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, 0x10, ALLOC_TAG_EVENT, ALLOC_FLAGS, 0)?;
    let clone_full = c.g[V0][0];
    let clone = clone_full as u32;
    let f0c = rd32(c, this.wrapping_add(0xc));
    let f8 = rd32(c, this.wrapping_add(0x8));
    wr32(c, clone, NET_EVENT_TYPE_FB);
    wr32(c, clone.wrapping_add(0x4), VT_NET_EVENT_FB);
    wr32(c, clone.wrapping_add(0x8), f8);
    wr32(c, clone.wrapping_add(0xc), f0c);
    Ok(clone_full)
}

/// `void NetEventFC_dtor(NetEventFC* self, int flags)` (0x2686f0): republish the net event
/// vtable and delete `self` when bit 0 of `flags` is set.
pub fn net_event_fc_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    wr32(c, this.wrapping_add(NET_EVENT_VTABLE), VT_NET_EVENT_BASE);
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `NetEventFC* NetEventFC_Clone(NetEventFC* self)` (0x268720): allocate 0x14 bytes, fill
/// type/vtable and copy the three words at `self+8/+0xc/+0x10`.
pub fn net_event_fc_clone(c: &mut Cpu, this: u32) -> R<u64> {
    ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, 0x14, ALLOC_TAG_EVENT, ALLOC_FLAGS, 0)?;
    let clone_full = c.g[V0][0];
    let clone = clone_full as u32;
    let f10 = rd32(c, this.wrapping_add(0x10));
    let f8 = rd32(c, this.wrapping_add(0x8));
    let f0c = rd32(c, this.wrapping_add(0xc));
    wr32(c, clone, NET_EVENT_TYPE_FC);
    wr32(c, clone.wrapping_add(0x4), VT_NET_EVENT_FC);
    wr32(c, clone.wrapping_add(0x8), f8);
    wr32(c, clone.wrapping_add(0xc), f0c);
    wr32(c, clone.wrapping_add(0x10), f10);
    Ok(clone_full)
}

/// `void NetEvent10D_dtor(NetEvent10D* self, int flags)` (0x268790): republish the net event
/// vtable and delete `self` when bit 0 of `flags` is set.
pub fn net_event10d_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    wr32(c, this.wrapping_add(NET_EVENT_VTABLE), VT_NET_EVENT_BASE);
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

// --- Lobby manager wrappers. -------------------------------------------------------------------

/// `int LobbyMan_CompareUserNames(void* a, void* b)` (0x259398): compare the user names at
/// `a2+0x1c` and `a3+0x1c` case-insensitively; the callee's whole `v0` is returned.
pub fn lobby_man_compare_user_names(c: &mut Cpu, a2: u32, a3: u32) -> R<u64> {
    gcall(
        c,
        STRCASECMP,
        [a2.wrapping_add(0x1c), a3.wrapping_add(0x1c)],
    )?;
    Ok(c.g[V0][0])
}

/// `int LobbyMan_CompareRoomNames(void* a, void* b)` (0x2593b8): compare the room names at
/// `a2+0x8` and `a3+0x8` case-insensitively; the callee's whole `v0` is returned.
pub fn lobby_man_compare_room_names(c: &mut Cpu, a2: u32, a3: u32) -> R<u64> {
    gcall(c, STRCASECMP, [a2.wrapping_add(0x8), a3.wrapping_add(0x8)])?;
    Ok(c.g[V0][0])
}

/// `void LobbyMan_OnRecvDebug(LobbyMan* self, LobbyApiMsgT* msg)` (0x2598a8): print the
/// incoming lobby message through the lobby API at `self+0x54`; returns the callee's `v0`.
pub fn lobby_man_on_recv_debug(c: &mut Cpu, this: u32, msg: u32) -> R<u64> {
    let api = rd32(c, this.wrapping_add(LOBBY_MAN_API));
    crate::lobbyapi_4::call_lobby_api_debug_packet(c, api, msg)?;
    Ok(c.g[V0][0])
}

/// `LobbyMan* LobbyMan_Create(void)` (0x25b650): allocate 0x300 bytes tagged "LobbyMan",
/// construct it, store the result in the lobby singleton global, and return the ctor's `v0`.
pub fn lobby_man_create(c: &mut Cpu) -> R<u64> {
    let object = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
        c,
        0x300,
        ALLOC_TAG_LOBBY_MAN,
        ALLOC_FLAGS,
        0,
    )?;
    crate::tagsunk_13::call_lobby_man_ctor(c, object)?;
    let result = c.g[V0][0];
    wr32(c, gp(c, LOBBY_MAN_GP), result as u32);
    Ok(result)
}

/// `void LobbyMan_CancelLogin(LobbyMan* self)` (0x25c878): when the state is 8 (authenticating)
/// cancel the callbacks on the lobby API with the request id; otherwise return the loaded state
/// word. A login call returns the callee's whole `v0`.
pub fn lobby_man_cancel_login(c: &mut Cpu, this: u32) -> R<u64> {
    let state = rd32(c, this.wrapping_add(LOBBY_MAN_STATE));
    if state != 8 {
        return Ok(sx(state));
    }
    let request = rd32(c, this.wrapping_add(LOBBY_MAN_REQUEST_ID));
    let api = rd32(c, this.wrapping_add(LOBBY_MAN_API));
    crate::lobbyapi_4::call_lobby_api_cancel_request(c, api, request)?;
    Ok(c.g[V0][0])
}

/// `void LobbyMan_SelectPersonaIndex(LobbyMan* self, int index)` (0x25cd28): pass
/// `*(self + index*4 + 0x70)` to `LobbyMan_SelectPersona`; returns the callee's whole `v0`.
pub fn lobby_man_select_persona_index(c: &mut Cpu, this: u32, index: u32) -> R<u64> {
    let at = this.wrapping_add(index.wrapping_shl(2));
    let persona = rd32(c, at.wrapping_add(LOBBY_MAN_PERSONAS));
    crate::tagsunk_18::call_lobby_man_select_persona(c, this, persona)?;
    Ok(c.g[V0][0])
}

/// `void LobbyMan_OnMesgReply(void)` (0x25fc20): empty reply stub.
pub fn lobby_man_on_mesg_reply(_c: &mut Cpu) -> R<()> {
    Ok(())
}

/// `int LobbyMan_SendDecline(LobbyMan* self, int to)` (0x25fc28): send the decline text
/// `0x4a3270` through `LobbyMan_SendPrivateMessage`; returns the callee's whole `v0`.
pub fn lobby_man_send_decline(c: &mut Cpu, this: u32, to: u32) -> R<u64> {
    crate::tagsunk_2::call_lobby_man_send_private_message(c, this, to, STR_DECLINE)?;
    Ok(c.g[V0][0])
}

/// `int LobbyMan_SendAbortChal(LobbyMan* self)` (0x25fc48): send the abort-challenge text
/// `0x4807f8` to the opponent at `self+0x98`; returns the callee's whole `v0`.
pub fn lobby_man_send_abort_chal(c: &mut Cpu, this: u32) -> R<u64> {
    let opponent = rd32(c, this.wrapping_add(LOBBY_MAN_OPPONENT));
    crate::tagsunk_2::call_lobby_man_send_private_message(c, this, opponent, STR_ABORT_CHAL)?;
    Ok(c.g[V0][0])
}

// --- Buddy manager wrappers. -------------------------------------------------------------------

/// `void BuddyMan_OnSendMessageReply(void)` (0x261a20): empty reply stub.
pub fn buddy_man_on_send_message_reply(_c: &mut Cpu) -> R<()> {
    Ok(())
}

/// `bool BuddyMan_IsBuddyAt(BuddyMan* self, int index)` (0x262390): whether the roster entry at
/// `index` is non-null (full 64-bit `v0` test).
pub fn buddy_man_is_buddy_at(c: &mut Cpu, this: u32, index: u32) -> R<u32> {
    call_buddy_man_get_buddy_at(c, this, index)?;
    let entry = c.g[V0][0];
    Ok((0u64 < entry) as u32)
}

/// `bool BuddyMan_IsBlockedAt(BuddyMan* self, int index)` (0x2623e0): whether the roster entry
/// at `index` is non-null (full 64-bit `v0` test).
pub fn buddy_man_is_blocked_at(c: &mut Cpu, this: u32, index: u32) -> R<u32> {
    call_buddy_man_get_blocked_at(c, this, index)?;
    let entry = c.g[V0][0];
    Ok((0u64 < entry) as u32)
}

/// `void* BuddyMan_GetBuddyAt(BuddyMan* self, int index)` (0x262620): return the roster entry
/// when its flags word at +0xa8 has bit 4 set, else 0.
pub fn buddy_man_get_buddy_at(c: &mut Cpu, this: u32, index: u32) -> R<u64> {
    crate::tagsunk_3::call_buddy_man_get_roster_entry(c, this, index)?;
    let entry = c.g[V0][0];
    if entry == 0 {
        return Ok(0);
    }
    let flags = rd32(c, (entry as u32).wrapping_add(ROSTER_ENTRY_FLAGS));
    if flags & ROSTER_BUDDY_FLAG != 0 {
        Ok(entry)
    } else {
        Ok(0)
    }
}

/// `void* BuddyMan_GetBlockedAt(BuddyMan* self, int index)` (0x262658): return the roster entry
/// when its flags word at +0xa8 has bit 0x200 set, else 0.
pub fn buddy_man_get_blocked_at(c: &mut Cpu, this: u32, index: u32) -> R<u64> {
    crate::tagsunk_3::call_buddy_man_get_roster_entry(c, this, index)?;
    let entry = c.g[V0][0];
    if entry == 0 {
        return Ok(0);
    }
    let flags = rd32(c, (entry as u32).wrapping_add(ROSTER_ENTRY_FLAGS));
    if flags & ROSTER_BLOCKED_FLAG != 0 {
        Ok(entry)
    } else {
        Ok(0)
    }
}

// --- Front-end / shared-login / USB-keyboard / VOIP / socket wrappers. -------------------------

/// `FENetHook* FENetHook_ctor(FENetHook* self)` (0x263660): clear the object and publish the
/// `FENetHook` vtable at +8; returns `self`.
pub fn fe_net_hook_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    wr32(c, this, 0);
    wr32(c, this.wrapping_add(0x8), VT_FENET_HOOK);
    Ok(this)
}

/// `FENetHook2* FENetHook2_ctor(FENetHook2* self)` (0x263998): clear the object and publish the
/// `FENetHook2` vtable at +0x14; returns `self`.
pub fn fe_net_hook2_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    wr32(c, this, 0);
    wr32(c, this.wrapping_add(0x14), VT_FENET_HOOK2);
    Ok(this)
}

/// `cSharedLoginMan* cSharedLoginMan_Create(void)` (0x265880): allocate 8 bytes tagged
/// "cSharedLoginMan", construct it, store it in `SharedLoginMan` (gp+0x2e0) and return the ctor's
/// whole `v0`.
pub fn c_shared_login_man_create(c: &mut Cpu) -> R<u64> {
    let object = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
        c,
        0x8,
        ALLOC_TAG_SHARED_LOGIN,
        ALLOC_FLAGS,
        0,
    )?;
    call_c_shared_login_man_ctor(c, object)?;
    let result = c.g[V0][0];
    wr32(c, gp(c, SHARED_LOGIN_MAN_GP), result as u32);
    Ok(result)
}

/// `cSharedLoginMan* cSharedLoginMan_ctor(cSharedLoginMan* self)` (0x2658e0): initialise the
/// shared-login manager in place and return `self`.
pub fn c_shared_login_man_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    crate::tagsunk_4::call_c_shared_login_man_init(c, this)?;
    Ok(this)
}

/// `void cSharedLoginMan_RequestLoad(cSharedLoginMan* self)` (0x265df0): set the request word
/// at `self+0` to 2 and return it.
pub fn c_shared_login_man_request_load(c: &mut Cpu, this: u32) -> R<u32> {
    let v = 2u32;
    wr32(c, this, v);
    Ok(v)
}

/// `void cSharedLoginMan_RequestUpdate(cSharedLoginMan* self)` (0x265e00): set the request
/// word at `self+0` to 6 and return it.
pub fn c_shared_login_man_request_update(c: &mut Cpu, this: u32) -> R<u32> {
    let v = 6u32;
    wr32(c, this, v);
    Ok(v)
}

/// `void cSharedLoginMan_RequestCreate(cSharedLoginMan* self)` (0x265e10): set the request
/// word at `self+0` to 0xa and return it.
pub fn c_shared_login_man_request_create(c: &mut Cpu, this: u32) -> R<u32> {
    let v = 0xau32;
    wr32(c, this, v);
    Ok(v)
}

/// `void cSharedLoginMan_RequestDelete(cSharedLoginMan* self)` (0x265e20): set the request
/// word at `self+0` to 0xe and return it.
pub fn c_shared_login_man_request_delete(c: &mut Cpu, this: u32) -> R<u32> {
    let v = 0xeu32;
    wr32(c, this, v);
    Ok(v)
}

/// `void cSharedLoginMan_RequestFinish(cSharedLoginMan* self)` (0x265e30): set the request
/// word at `self+0` to 0x12 and return it.
pub fn c_shared_login_man_request_finish(c: &mut Cpu, this: u32) -> R<u32> {
    let v = 0x12u32;
    wr32(c, this, v);
    Ok(v)
}

/// `void cSharedLoginMan_McSeek(int fileHandle, int offset, int origin)` (0x2662e8): pass the
/// seek origin (1 only when the 64-bit `origin` equals 1, else 0) to
/// `cPS2MemCard_startSeekFile(sharedlogin_memCard, offset, mcOrigin)` on the card at gp+0x2e8
/// and set `sharedlogin_cardOp` (gp+0x2e4) to 5.
pub fn c_shared_login_man_mc_seek(c: &mut Cpu, offset: u32, origin: u64) -> R<u32> {
    let mc_origin: u32 = if origin == 0 {
        0
    } else {
        ((origin ^ 1) < 1) as u32
    };
    let card = rd32(c, gp(c, SHARED_LOGIN_MEMCARD_GP));
    gcall(c, PS2_MEMCARD_START_SEEK_FILE, [card, offset, mc_origin])?;
    wr32(c, gp(c, SHARED_LOGIN_CARD_OP_GP), SHARED_LOGIN_MAN_CARD_OP);
    Ok(SHARED_LOGIN_MAN_CARD_OP)
}

/// `cUsbKeyboard* cUsbKeyboard_Create(void)` (0x266788): allocate 0x464 bytes tagged
/// "cUsbKeyboard", construct it, store it at gp+0x300 and return the ctor's whole `v0`.
pub fn c_usb_keyboard_create(c: &mut Cpu) -> R<u64> {
    let object = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
        c,
        0x464,
        ALLOC_TAG_USB_KEYBOARD,
        ALLOC_FLAGS,
        0,
    )?;
    crate::tagsunk_5::call_c_usb_keyboard_ctor(c, object)?;
    let result = c.g[V0][0];
    wr32(c, gp(c, USB_KEYBOARD_GP), result as u32);
    Ok(result)
}

/// `void cUsbKeyboard_Destroy(void)` (0x2667c0): when the keyboard at gp+0x300 exists, destroy
/// it with flags 3 and clear the global.
pub fn c_usb_keyboard_destroy(c: &mut Cpu) -> R<()> {
    let object = rd32(c, gp(c, USB_KEYBOARD_GP));
    if object != 0 {
        crate::tagsunk_11::call_c_usb_keyboard_dtor(c, object, 3)?;
        wr32(c, gp(c, USB_KEYBOARD_GP), 0);
    }
    Ok(())
}

/// `void cVoipMan_ToggleActive(cVoipMan* self)` (0x266ed0): deactivate when the active word at
/// `self+4` is nonzero, otherwise activate; returns the callee's whole `v0`.
pub fn c_voip_man_toggle_active(c: &mut Cpu, this: u32) -> R<u64> {
    if rd32(c, this.wrapping_add(VOIP_MAN_ACTIVE)) == 0 {
        crate::tagsunk_5::call_c_voip_man_activate(c, this)?;
    } else {
        crate::tagsunk_5::call_voip_man_deactivate(c, this)?;
    }
    Ok(c.g[V0][0])
}

/// `int cVoipMan_QueryState(cVoipMan* self)` (0x266f08): when the object pointer at `self+0`
/// exists, query the VOIP RPC status bit and return its whole `v0`; otherwise return 0.
pub fn c_voip_man_query_state(c: &mut Cpu, this: u32) -> R<u64> {
    if rd32(c, this) == 0 {
        return Ok(0);
    }
    crate::buddyapi_7::call_voip_rpc_is_active(c)?;
    Ok(c.g[V0][0])
}

/// `int cVoipMan_GetSharedStatus(void)` (0x266f38): forward to `voipRpc_getStatusWord` and return
/// its whole `v0`.
pub fn c_voip_man_get_shared_status(c: &mut Cpu, _this: u32) -> R<u64> {
    crate::buddyapi_7::call_voip_rpc_get_shared_status(c)?;
    Ok(c.g[V0][0])
}

/// `void cDSockChannel_BaseDisconnect(cDSockChannel* self)` (0x267da8): forward to the channel
/// close and return its whole `v0`.
pub fn c_dsock_channel_base_disconnect(c: &mut Cpu, this: u32) -> R<u64> {
    ssx3_game_mem::memstd::call_c_dsock_channel_reset_state(c, this)?;
    Ok(c.g[V0][0])
}

// --- Net_UpdateConnect. --------------------------------------------------------------------

/// `void Net_UpdateConnect(cConnMan* self)` (0x263828): state 0/idle does nothing; state 1
/// (connecting) moves to state 2 and posts the `NetEvent` type 0x105 to the lobby event list
/// when the comm system is connected (5), disconnects with the comm error when it failed (6),
/// and otherwise disconnects with 0x2d3f3f3f once the timer at `self+4` is negative or counts
/// the timer down by `SSXApp+0x14`'s frame time; state 2 (connected) disconnects with the comm
/// error when the comm system later fails (6).
pub fn net_update_connect(c: &mut Cpu, this: u32) -> R<()> {
    let state = rd32(c, this);
    if state == CONN_STATE_CONNECTING {
        let comm = rd32(c, gp(c, NET_COMM_SYSTEM_GP));
        let comm_state = rd32(c, comm.wrapping_add(COMM_SYSTEM_STATE));
        if comm_state == COMM_STATE_CONNECTED {
            wr32(c, this, CONN_STATE_CONNECTED);
            let lobby = rd32(c, gp(c, NET_LOBBY_MAN_GP));
            ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
                c,
                0x8,
                ALLOC_TAG_EVENT,
                ALLOC_FLAGS,
                0,
            )?;
            let msg = c.g[V0][0] as u32;
            wr32(c, msg, NET_EVENT_TYPE_105);
            wr32(c, msg.wrapping_add(NET_EVENT_VTABLE), VT_NET_EVENT_BASE);
            let head = rd32(c, lobby.wrapping_add(LOBBY_MAN_EVENT_HEAD));
            ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
                c,
                0xc,
                ALLOC_TAG_NODE,
                ALLOC_FLAGS,
                0,
            )?;
            let node = c.g[V0][0] as u32;
            if node.wrapping_add(0x8) != 0 {
                wr32(c, node.wrapping_add(0x8), msg);
            }
            wr32(c, node, head);
            let prev = rd32(c, head.wrapping_add(0x4));
            wr32(c, node.wrapping_add(0x4), prev);
            let prev = rd32(c, head.wrapping_add(0x4));
            wr32(c, prev, node);
            wr32(c, head.wrapping_add(0x4), node);
        } else if comm_state == COMM_STATE_FAILED {
            let error = rd32(c, comm.wrapping_add(COMM_SYSTEM_ERROR));
            crate::tagsunk_8::call_net_disconnect_all(c, this, error)?;
        } else {
            let timer = FpuF32(c.bus.read32(this.wrapping_add(0x4)));
            let expired = timer.lt(FpuF32::ZERO);
            if expired {
                crate::tagsunk_8::call_net_disconnect_all(c, this, NET_TIMEOUT_ERROR)?;
            } else {
                let app = rd32(c, gp(c, APP_GP));
                let frame_time = FpuF32(c.bus.read32(app.wrapping_add(APP_TIMER_PERIOD)));
                let remaining = timer - frame_time;
                c.bus.write32(this.wrapping_add(0x4), remaining.0);
            }
        }
    } else if state == CONN_STATE_CONNECTED {
        let comm = rd32(c, gp(c, NET_COMM_SYSTEM_GP));
        let comm_state = rd32(c, comm.wrapping_add(COMM_SYSTEM_STATE));
        if comm_state == COMM_STATE_FAILED {
            let error = rd32(c, comm.wrapping_add(COMM_SYSTEM_ERROR));
            crate::tagsunk_8::call_net_disconnect_all(c, this, error)?;
        }
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_net_event_e2_clone(c: &mut Cpu) {
    adapt(c, e_net_event_e2_clone)
}

fn e_net_event_e2_clone(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(net_event_e2_clone(c, a.w(0))?))
}

fn a_net_event102_tooy_dtor(c: &mut Cpu) {
    adapt(c, e_net_event102_tooy_dtor)
}

fn e_net_event102_tooy_dtor(c: &mut Cpu, a: &Args) -> Done {
    net_event102_tooy_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_net_event102_tooy_clone(c: &mut Cpu) {
    adapt(c, e_net_event102_tooy_clone)
}

fn e_net_event102_tooy_clone(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(net_event102_tooy_clone(c, a.w(0))?))
}

fn a_net_event102_lock_dtor(c: &mut Cpu) {
    adapt(c, e_net_event102_lock_dtor)
}

fn e_net_event102_lock_dtor(c: &mut Cpu, a: &Args) -> Done {
    net_event102_lock_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_net_event102_lock_clone(c: &mut Cpu) {
    adapt(c, e_net_event102_lock_clone)
}

fn e_net_event102_lock_clone(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(net_event102_lock_clone(c, a.w(0))?))
}

fn a_net_event102_down_dtor(c: &mut Cpu) {
    adapt(c, e_net_event102_down_dtor)
}

fn e_net_event102_down_dtor(c: &mut Cpu, a: &Args) -> Done {
    net_event102_down_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_net_event102_down_clone(c: &mut Cpu) {
    adapt(c, e_net_event102_down_clone)
}

fn e_net_event102_down_clone(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(net_event102_down_clone(c, a.w(0))?))
}

fn a_net_event_e3_dtor(c: &mut Cpu) {
    adapt(c, e_net_event_e3_dtor)
}

fn e_net_event_e3_dtor(c: &mut Cpu, a: &Args) -> Done {
    net_event_e3_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_net_event_e3_clone(c: &mut Cpu) {
    adapt(c, e_net_event_e3_clone)
}

fn e_net_event_e3_clone(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(net_event_e3_clone(c, a.w(0))?))
}

fn a_net_event_e5_dtor(c: &mut Cpu) {
    adapt(c, e_net_event_e5_dtor)
}

fn e_net_event_e5_dtor(c: &mut Cpu, a: &Args) -> Done {
    net_event_e5_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_net_event_e5_clone(c: &mut Cpu) {
    adapt(c, e_net_event_e5_clone)
}

fn e_net_event_e5_clone(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(net_event_e5_clone(c, a.w(0))?))
}

fn a_net_event_fb_dtor(c: &mut Cpu) {
    adapt(c, e_net_event_fb_dtor)
}

fn e_net_event_fb_dtor(c: &mut Cpu, a: &Args) -> Done {
    net_event_fb_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_net_event_fb_clone(c: &mut Cpu) {
    adapt(c, e_net_event_fb_clone)
}

fn e_net_event_fb_clone(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(net_event_fb_clone(c, a.w(0))?))
}

fn a_net_event_fc_dtor(c: &mut Cpu) {
    adapt(c, e_net_event_fc_dtor)
}

fn e_net_event_fc_dtor(c: &mut Cpu, a: &Args) -> Done {
    net_event_fc_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_net_event_fc_clone(c: &mut Cpu) {
    adapt(c, e_net_event_fc_clone)
}

fn e_net_event_fc_clone(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(net_event_fc_clone(c, a.w(0))?))
}

fn a_net_event10d_dtor(c: &mut Cpu) {
    adapt(c, e_net_event10d_dtor)
}

fn e_net_event10d_dtor(c: &mut Cpu, a: &Args) -> Done {
    net_event10d_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_lobby_man_compare_user_names(c: &mut Cpu) {
    adapt(c, e_lobby_man_compare_user_names)
}

fn e_lobby_man_compare_user_names(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_compare_user_names(c, a.w(2), a.w(3))?))
}

fn a_lobby_man_compare_room_names(c: &mut Cpu) {
    adapt(c, e_lobby_man_compare_room_names)
}

fn e_lobby_man_compare_room_names(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_compare_room_names(c, a.w(2), a.w(3))?))
}

fn a_lobby_man_on_recv_debug(c: &mut Cpu) {
    adapt(c, e_lobby_man_on_recv_debug)
}

fn e_lobby_man_on_recv_debug(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_on_recv_debug(c, a.w(0), a.w(1))?))
}

fn a_lobby_man_create(c: &mut Cpu) {
    adapt(c, e_lobby_man_create)
}

fn e_lobby_man_create(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(lobby_man_create(c)?))
}

fn a_lobby_man_cancel_login(c: &mut Cpu) {
    adapt(c, e_lobby_man_cancel_login)
}

fn e_lobby_man_cancel_login(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_cancel_login(c, a.w(0))?))
}

fn a_lobby_man_select_persona_index(c: &mut Cpu) {
    adapt(c, e_lobby_man_select_persona_index)
}

fn e_lobby_man_select_persona_index(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_select_persona_index(c, a.w(0), a.w(1))?))
}

fn a_lobby_man_on_mesg_reply(c: &mut Cpu) {
    adapt(c, e_lobby_man_on_mesg_reply)
}

fn e_lobby_man_on_mesg_reply(c: &mut Cpu, _: &Args) -> Done {
    lobby_man_on_mesg_reply(c)?;
    Ok(Out::VOID)
}

fn a_lobby_man_send_decline(c: &mut Cpu) {
    adapt(c, e_lobby_man_send_decline)
}

fn e_lobby_man_send_decline(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_send_decline(c, a.w(0), a.w(1))?))
}

fn a_lobby_man_send_abort_chal(c: &mut Cpu) {
    adapt(c, e_lobby_man_send_abort_chal)
}

fn e_lobby_man_send_abort_chal(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(lobby_man_send_abort_chal(c, a.w(0))?))
}

fn a_buddy_man_on_send_message_reply(c: &mut Cpu) {
    adapt(c, e_buddy_man_on_send_message_reply)
}

fn e_buddy_man_on_send_message_reply(c: &mut Cpu, _: &Args) -> Done {
    buddy_man_on_send_message_reply(c)?;
    Ok(Out::VOID)
}

fn a_buddy_man_is_buddy_at(c: &mut Cpu) {
    adapt(c, e_buddy_man_is_buddy_at)
}

fn e_buddy_man_is_buddy_at(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(buddy_man_is_buddy_at(c, a.w(0), a.w(1))?))
}

fn a_buddy_man_is_blocked_at(c: &mut Cpu) {
    adapt(c, e_buddy_man_is_blocked_at)
}

fn e_buddy_man_is_blocked_at(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(buddy_man_is_blocked_at(c, a.w(0), a.w(1))?))
}

fn a_buddy_man_get_buddy_at(c: &mut Cpu) {
    adapt(c, e_buddy_man_get_buddy_at)
}

fn e_buddy_man_get_buddy_at(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(buddy_man_get_buddy_at(c, a.w(0), a.w(1))?))
}

fn a_buddy_man_get_blocked_at(c: &mut Cpu) {
    adapt(c, e_buddy_man_get_blocked_at)
}

fn e_buddy_man_get_blocked_at(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(buddy_man_get_blocked_at(c, a.w(0), a.w(1))?))
}

fn a_fe_net_hook_ctor(c: &mut Cpu) {
    adapt(c, e_fe_net_hook_ctor)
}

fn e_fe_net_hook_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(fe_net_hook_ctor(c, a.w(0))?))
}

fn a_fe_net_hook2_ctor(c: &mut Cpu) {
    adapt(c, e_fe_net_hook2_ctor)
}

fn e_fe_net_hook2_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(fe_net_hook2_ctor(c, a.w(0))?))
}

fn a_c_shared_login_man_create(c: &mut Cpu) {
    adapt(c, e_c_shared_login_man_create)
}

fn e_c_shared_login_man_create(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(c_shared_login_man_create(c)?))
}

fn a_c_shared_login_man_ctor(c: &mut Cpu) {
    adapt(c, e_c_shared_login_man_ctor)
}

fn e_c_shared_login_man_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(c_shared_login_man_ctor(c, a.w(0))?))
}

fn a_c_shared_login_man_request_load(c: &mut Cpu) {
    adapt(c, e_c_shared_login_man_request_load)
}

fn e_c_shared_login_man_request_load(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(c_shared_login_man_request_load(c, a.w(0))?))
}

fn a_c_shared_login_man_request_update(c: &mut Cpu) {
    adapt(c, e_c_shared_login_man_request_update)
}

fn e_c_shared_login_man_request_update(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(c_shared_login_man_request_update(c, a.w(0))?))
}

fn a_c_shared_login_man_request_create(c: &mut Cpu) {
    adapt(c, e_c_shared_login_man_request_create)
}

fn e_c_shared_login_man_request_create(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(c_shared_login_man_request_create(c, a.w(0))?))
}

fn a_c_shared_login_man_request_delete(c: &mut Cpu) {
    adapt(c, e_c_shared_login_man_request_delete)
}

fn e_c_shared_login_man_request_delete(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(c_shared_login_man_request_delete(c, a.w(0))?))
}

fn a_c_shared_login_man_request_finish(c: &mut Cpu) {
    adapt(c, e_c_shared_login_man_request_finish)
}

fn e_c_shared_login_man_request_finish(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(c_shared_login_man_request_finish(c, a.w(0))?))
}

fn a_c_shared_login_man_mc_seek(c: &mut Cpu) {
    adapt(c, e_c_shared_login_man_mc_seek)
}

fn e_c_shared_login_man_mc_seek(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(c_shared_login_man_mc_seek(c, a.w(1), a.d(2))?))
}
fn a_c_usb_keyboard_create(c: &mut Cpu) {
    adapt(c, e_c_usb_keyboard_create)
}

fn e_c_usb_keyboard_create(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(c_usb_keyboard_create(c)?))
}

fn a_c_usb_keyboard_destroy(c: &mut Cpu) {
    adapt(c, e_c_usb_keyboard_destroy)
}

fn e_c_usb_keyboard_destroy(c: &mut Cpu, _: &Args) -> Done {
    c_usb_keyboard_destroy(c)?;
    Ok(Out::VOID)
}

fn a_c_voip_man_toggle_active(c: &mut Cpu) {
    adapt(c, e_c_voip_man_toggle_active)
}

fn e_c_voip_man_toggle_active(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(c_voip_man_toggle_active(c, a.w(0))?))
}

fn a_c_voip_man_query_state(c: &mut Cpu) {
    adapt(c, e_c_voip_man_query_state)
}

fn e_c_voip_man_query_state(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(c_voip_man_query_state(c, a.w(0))?))
}

fn a_c_voip_man_get_shared_status(c: &mut Cpu) {
    adapt(c, e_c_voip_man_get_shared_status)
}

fn e_c_voip_man_get_shared_status(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(c_voip_man_get_shared_status(c, a.w(0))?))
}

fn a_c_dsock_channel_base_disconnect(c: &mut Cpu) {
    adapt(c, e_c_dsock_channel_base_disconnect)
}

fn e_c_dsock_channel_base_disconnect(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(c_dsock_channel_base_disconnect(c, a.w(0))?))
}

fn a_net_update_connect(c: &mut Cpu) {
    adapt(c, e_net_update_connect)
}

fn e_net_update_connect(c: &mut Cpu, a: &Args) -> Done {
    net_update_connect(c, a.w(0))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// LobbyMan_SendDecline called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_lobby_man_send_decline(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0025fc28;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_lobby_man_send_decline)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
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
        let r = lobby_man_send_decline(c, x0, x1);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BuddyMan_IsBuddyAt called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_buddy_man_is_buddy_at(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00262390;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_buddy_man_is_buddy_at)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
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
        let r = buddy_man_is_buddy_at(c, x0, x1);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BuddyMan_IsBlockedAt called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_buddy_man_is_blocked_at(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002623e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_buddy_man_is_blocked_at)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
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
        let r = buddy_man_is_blocked_at(c, x0, x1);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BuddyMan_GetBuddyAt called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_buddy_man_get_buddy_at(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00262620;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_buddy_man_get_buddy_at)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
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
        let r = buddy_man_get_buddy_at(c, x0, x1);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BuddyMan_GetBlockedAt called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_buddy_man_get_blocked_at(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00262658;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_buddy_man_get_blocked_at)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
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
        let r = buddy_man_get_blocked_at(c, x0, x1);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cSharedLoginMan_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_shared_login_man_ctor(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002658e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_shared_login_man_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = c_shared_login_man_ctor(c, x0);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cVoipMan_GetSharedStatus called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_voip_man_get_shared_status(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00266f38;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_voip_man_get_shared_status)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = c_voip_man_get_shared_status(c, x0);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cUsbKeyboard_Create called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_usb_keyboard_create(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00266788;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_usb_keyboard_create)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = c_usb_keyboard_create(c);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0026_81b0, a_net_event_e2_clone, "NetEventE2_Clone"),
    (
        0x0026_8210,
        a_net_event102_tooy_dtor,
        "NetEvent102Tooy_dtor",
    ),
    (
        0x0026_8240,
        a_net_event102_tooy_clone,
        "NetEvent102Tooy_Clone",
    ),
    (
        0x0026_82a8,
        a_net_event102_lock_dtor,
        "NetEvent102Lock_dtor",
    ),
    (
        0x0026_8308,
        a_net_event102_lock_clone,
        "NetEvent102Lock_Clone",
    ),
    (
        0x0026_8398,
        a_net_event102_down_dtor,
        "NetEvent102Down_dtor",
    ),
    (
        0x0026_83f0,
        a_net_event102_down_clone,
        "NetEvent102Down_Clone",
    ),
    (0x0026_8460, a_net_event_e3_dtor, "NetEventE3_dtor"),
    (0x0026_84c0, a_net_event_e3_clone, "NetEventE3_Clone"),
    (0x0026_8588, a_net_event_e5_dtor, "NetEventE5_dtor"),
    (0x0026_85e0, a_net_event_e5_clone, "NetEventE5_Clone"),
    (0x0026_8658, a_net_event_fb_dtor, "NetEventFB_dtor"),
    (0x0026_8688, a_net_event_fb_clone, "NetEventFB_Clone"),
    (0x0026_86f0, a_net_event_fc_dtor, "NetEventFC_dtor"),
    (0x0026_8720, a_net_event_fc_clone, "NetEventFC_Clone"),
    (0x0026_8790, a_net_event10d_dtor, "NetEvent10D_dtor"),
    (
        0x0025_9398,
        a_lobby_man_compare_user_names,
        "LobbyMan_CompareUserNames",
    ),
    (
        0x0025_93b8,
        a_lobby_man_compare_room_names,
        "LobbyMan_CompareRoomNames",
    ),
    (
        0x0025_98a8,
        a_lobby_man_on_recv_debug,
        "LobbyMan_OnRecvDebug",
    ),
    (0x0025_b650, a_lobby_man_create, "LobbyMan_Create"),
    (
        0x0025_c878,
        a_lobby_man_cancel_login,
        "LobbyMan_CancelLogin",
    ),
    (
        0x0025_cd28,
        a_lobby_man_select_persona_index,
        "LobbyMan_SelectPersonaIndex",
    ),
    (
        0x0025_fc20,
        a_lobby_man_on_mesg_reply,
        "LobbyMan_OnMesgReply",
    ),
    (
        0x0025_fc28,
        a_lobby_man_send_decline,
        "LobbyMan_SendDecline",
    ),
    (
        0x0025_fc48,
        a_lobby_man_send_abort_chal,
        "LobbyMan_SendAbortChal",
    ),
    (
        0x0026_1a20,
        a_buddy_man_on_send_message_reply,
        "BuddyMan_OnSendMessageReply",
    ),
    (0x0026_2390, a_buddy_man_is_buddy_at, "BuddyMan_IsBuddyAt"),
    (
        0x0026_23e0,
        a_buddy_man_is_blocked_at,
        "BuddyMan_IsBlockedAt",
    ),
    (0x0026_2620, a_buddy_man_get_buddy_at, "BuddyMan_GetBuddyAt"),
    (
        0x0026_2658,
        a_buddy_man_get_blocked_at,
        "BuddyMan_GetBlockedAt",
    ),
    (0x0026_3660, a_fe_net_hook_ctor, "FENetHook_ctor"),
    (0x0026_3998, a_fe_net_hook2_ctor, "FENetHook2_ctor"),
    (
        0x0026_5880,
        a_c_shared_login_man_create,
        "cSharedLoginMan_Create",
    ),
    (
        0x0026_58e0,
        a_c_shared_login_man_ctor,
        "cSharedLoginMan_ctor",
    ),
    (
        0x0026_5df0,
        a_c_shared_login_man_request_load,
        "cSharedLoginMan_RequestLoad",
    ),
    (
        0x0026_5e00,
        a_c_shared_login_man_request_update,
        "cSharedLoginMan_RequestUpdate",
    ),
    (
        0x0026_5e10,
        a_c_shared_login_man_request_create,
        "cSharedLoginMan_RequestCreate",
    ),
    (
        0x0026_5e20,
        a_c_shared_login_man_request_delete,
        "cSharedLoginMan_RequestDelete",
    ),
    (
        0x0026_5e30,
        a_c_shared_login_man_request_finish,
        "cSharedLoginMan_RequestFinish",
    ),
    (
        0x0026_62e8,
        a_c_shared_login_man_mc_seek,
        "cSharedLoginMan_McSeek",
    ),
    (0x0026_6788, a_c_usb_keyboard_create, "cUsbKeyboard_Create"),
    (
        0x0026_67c0,
        a_c_usb_keyboard_destroy,
        "cUsbKeyboard_Destroy",
    ),
    (
        0x0026_6ed0,
        a_c_voip_man_toggle_active,
        "cVoipMan_ToggleActive",
    ),
    (0x0026_6f08, a_c_voip_man_query_state, "cVoipMan_QueryState"),
    (
        0x0026_6f38,
        a_c_voip_man_get_shared_status,
        "cVoipMan_GetSharedStatus",
    ),
    (
        0x0026_7da8,
        a_c_dsock_channel_base_disconnect,
        "cDSockChannel_BaseDisconnect",
    ),
    (0x0026_3828, a_net_update_connect, "Net_UpdateConnect"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};

    const GATE: u32 = DATA + 0x2aa0;
    const MAGIC: u32 = 0x5e21_003b;

    const RESULT: u32 = DATA + 0x10000;
    const CFG: u32 = DATA + 0x10100;
    const CFG_ALLOC: u32 = 0x00;
    const CFG_ALLOC8: u32 = 0x04;
    const CFG_ALLOC_NODE: u32 = 0x08;
    const CFG_ALLOC_HI: u32 = 0x0c;
    const CFG_ANS_LO: u32 = 0x10;
    const CFG_ANS_HI: u32 = 0x14;

    const SELF: u32 = DATA + 0x11000;
    const BUF: u32 = DATA + 0x12000;
    const MSG_BUF: u32 = DATA + 0x15000;
    const NODE_BUF: u32 = DATA + 0x15200;
    const LOBBY: u32 = DATA + 0x15400;
    const HEAD: u32 = DATA + 0x15600;
    const COMM: u32 = DATA + 0x15800;
    const APP: u32 = DATA + 0x15a00;

    fn put32(c: &mut Cpu, at: u32, v: u32) {
        c.bus.write32(at, v);
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn answer_cfg(c: &mut Cpu) {
        let lo = c.bus.read32(CFG + CFG_ANS_LO) as u64;
        let hi = c.bus.read32(CFG + CFG_ANS_HI) as u64;
        answer(c, (hi << 32) | lo);
    }

    fn set_answer(c: &mut Cpu, lo: u32, hi: u32) {
        put32(c, CFG + CFG_ANS_LO, lo);
        put32(c, CFG + CFG_ANS_HI, hi);
    }

    fn set_alloc(c: &mut Cpu, ptr: u32, hi: u32) {
        put32(c, CFG + CFG_ALLOC, ptr);
        put32(c, CFG + CFG_ALLOC_HI, hi);
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_alloc s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            let size = c.g[A0][0] as u32;
            let tag = c.g[A1][0] as u32;
            let lo = if tag == ALLOC_TAG_NODE {
                c.bus.read32(CFG + CFG_ALLOC_NODE)
            } else if size == 8 && tag == ALLOC_TAG_EVENT {
                c.bus.read32(CFG + CFG_ALLOC8)
            } else {
                c.bus.read32(CFG + CFG_ALLOC)
            };
            let hi = c.bus.read32(CFG + CFG_ALLOC_HI) as u64;
            answer(c, (hi << 32) | lo as u64);
        };
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| answer_cfg(c);
        fake_str_dtor s10 OVERRIDE_00318260 f_00318260__generated |c| answer_cfg(c);
        fake_str_ctor s10 OVERRIDE_003182D8 f_003182d8__generated |c| answer_cfg(c);
        fake_strcasecmp s15 OVERRIDE_0041AA88 f_0041aa88__generated |c| answer_cfg(c);
        fake_print_message s14 OVERRIDE_003E8FD0 f_003e8fd0__generated |c| answer_cfg(c);
        fake_cancel_callbacks s14 OVERRIDE_003E8D70 f_003e8d70__generated |c| answer_cfg(c);
        fake_send_private s06 OVERRIDE_0025FB80 f_0025fb80__generated |c| answer_cfg(c);
        fake_select_persona s06 OVERRIDE_0025CD50 f_0025cd50__generated |c| answer_cfg(c);
        fake_lobby_ctor s06 OVERRIDE_002594D0 f_002594d0__generated |c| answer_cfg(c);
        fake_roster_entry s07 OVERRIDE_002625C8 f_002625c8__generated |c| answer_cfg(c);
        fake_get_buddy s07 OVERRIDE_00262620 f_00262620__generated |c| answer_cfg(c);
        fake_get_blocked s07 OVERRIDE_00262658 f_00262658__generated |c| answer_cfg(c);
        fake_sharedlogin_ctor s07 OVERRIDE_002658E0 f_002658e0__generated |c| answer_cfg(c);
        fake_sharedlogin_init s07 OVERRIDE_00265950 f_00265950__generated |c| answer_cfg(c);
        fake_usb_ctor s07 OVERRIDE_002667E8 f_002667e8__generated |c| answer_cfg(c);
        fake_usb_dtor s07 OVERRIDE_00266850 f_00266850__generated |c| answer_cfg(c);
        fake_voip_on s07 OVERRIDE_00266E30 f_00266e30__generated |c| answer_cfg(c);
        fake_voip_off s07 OVERRIDE_00266E88 f_00266e88__generated |c| answer_cfg(c);
        fake_voip_status_bit s14 OVERRIDE_003F6B80 f_003f6b80__generated |c| answer_cfg(c);
        fake_voip_status_word s14 OVERRIDE_003F6C40 f_003f6c40__generated |c| answer_cfg(c);
        fake_channel_close s06 OVERRIDE_00255840 f_00255840__generated |c| answer_cfg(c);
        fake_mc_seek s08 OVERRIDE_002C6A60 f_002c6a60__generated |c| answer_cfg(c);
        fake_disconnect s07 OVERRIDE_002636F0 f_002636f0__generated |c| answer_cfg(c);
    }

    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary(typed, seeds, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
            c.pc = entry;
            c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            c.bus.write64(RESULT, 0);
            for i in 0..0x40u32 {
                put32(c, CFG + 4 * i, 0);
            }
            arm(c);
            fix(c, &mut r, seed);
        });
    }

    fn run_leaf(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                c.bus.write64(RESULT, 0);
                for i in 0..0x40u32 {
                    put32(c, CFG + 4 * i, 0);
                }
                arm(c);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    macro_rules! wrapped {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    fn setup_clone(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let this = SELF + if seed % 7 == 0 { 4 } else { 0 };
        fill(c, r, SELF, 0x60);
        fill(c, r, BUF, 0x80);
        c.g[A0][0] = sx(this);
        c.g[A1][0] = sx(r.next_u32());
        c.g[A2][0] = sx(r.next_u32());
        c.g[A3][0] = sx(r.next_u32());
        set_alloc(
            c,
            if seed % 5 == 0 {
                this
            } else if seed % 3 == 0 {
                BUF + 4
            } else {
                BUF
            },
            if seed % 3 == 0 { 1 } else { 0 },
        );
        set_answer(c, r.next_u32(), r.next_u32());
    }

    fn setup_dtor(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, SELF, 0x40);
        c.g[A0][0] = sx(SELF);
        let flags: u64 = match seed % 6 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            4 => 0xffff_ffff_ffff_ffff,
            _ => 0x0000_0001_0000_0000,
        };
        c.g[A1][0] = flags;
        c.g[A2][0] = sx(r.next_u32());
        c.g[A3][0] = sx(r.next_u32());
        set_answer(c, r.next_u32(), r.next_u32());
    }

    // --- Net-event clones. --------------------------------------------------------------------
    // Linear bodies: the fixture covers source/allocator aliasing, non-canonical high words of
    // the allocator answer, random field words and both ctor calls' arguments.

    macro_rules! clone_boundary {
        ($new:ident, $newf:expr, $test:ident, $entry:expr) => {
            wrapped!($new, $newf);

            #[test]
            fn $test() {
                run($new, $entry, 120, &|c, r, seed| {
                    setup_clone(c, r, seed);
                });
            }
        };
    }

    clone_boundary!(
        new_e2_clone,
        a_net_event_e2_clone,
        net_event_e2_clone_boundary,
        0x0026_81b0
    );
    clone_boundary!(
        new_tooy_clone,
        a_net_event102_tooy_clone,
        net_event102_tooy_clone_boundary,
        0x0026_8240
    );
    clone_boundary!(
        new_lock_clone,
        a_net_event102_lock_clone,
        net_event102_lock_clone_boundary,
        0x0026_8308
    );
    clone_boundary!(
        new_down_clone,
        a_net_event102_down_clone,
        net_event102_down_clone_boundary,
        0x0026_83f0
    );
    clone_boundary!(
        new_e3_clone,
        a_net_event_e3_clone,
        net_event_e3_clone_boundary,
        0x0026_84c0
    );
    clone_boundary!(
        new_e5_clone,
        a_net_event_e5_clone,
        net_event_e5_clone_boundary,
        0x0026_85e0
    );
    clone_boundary!(
        new_fb_clone,
        a_net_event_fb_clone,
        net_event_fb_clone_boundary,
        0x0026_8688
    );
    clone_boundary!(
        new_fc_clone,
        a_net_event_fc_clone,
        net_event_fc_clone_boundary,
        0x0026_8720
    );

    // --- Net-event destructors. ----------------------------------------------------------------
    // Branches: flags bit 0 clear (no delete) and set (delete); high-only nonzero flags clear;
    // string destructor(s) always run for the string-owning events. E3's unaligned copy path is
    // exercised by the clone fixture.

    macro_rules! dtor_boundary {
        ($new:ident, $newf:expr, $test:ident, $entry:expr) => {
            #[test]
            fn $test() {
                run($newf, $entry, 120, &|c, r, seed| {
                    setup_dtor(c, r, seed);
                });
            }
        };
    }

    dtor_boundary!(
        new_tooy_dtor,
        a_net_event102_tooy_dtor,
        net_event102_tooy_dtor_boundary,
        0x0026_8210
    );
    dtor_boundary!(
        new_lock_dtor,
        a_net_event102_lock_dtor,
        net_event102_lock_dtor_boundary,
        0x0026_82a8
    );
    dtor_boundary!(
        new_down_dtor,
        a_net_event102_down_dtor,
        net_event102_down_dtor_boundary,
        0x0026_8398
    );
    dtor_boundary!(
        new_e3_dtor,
        a_net_event_e3_dtor,
        net_event_e3_dtor_boundary,
        0x0026_8460
    );
    dtor_boundary!(
        new_e5_dtor,
        a_net_event_e5_dtor,
        net_event_e5_dtor_boundary,
        0x0026_8588
    );
    dtor_boundary!(
        new_fb_dtor,
        a_net_event_fb_dtor,
        net_event_fb_dtor_boundary,
        0x0026_8658
    );
    dtor_boundary!(
        new_fc_dtor,
        a_net_event_fc_dtor,
        net_event_fc_dtor_boundary,
        0x0026_86f0
    );
    dtor_boundary!(
        new_10d_dtor,
        a_net_event10d_dtor,
        net_event10d_dtor_boundary,
        0x0026_8790
    );

    // --- Lobby/buddy wrappers. -----------------------------------------------------------------
    // Compare*: the two string arguments at field offsets +0x1c/+8, random 64-bit answers.
    // OnRecvDebug: API pointer at self+0x54 and the forwarded message argument.

    wrapped!(new_compare_user_names, a_lobby_man_compare_user_names);

    #[test]
    fn lobby_man_compare_user_names_boundary() {
        run(new_compare_user_names, 0x0025_9398, 120, &|c, r, _seed| {
            fill(c, r, SELF, 0x20);
            fill(c, r, BUF, 0x20);
            c.g[A0][0] = r.next_u32() as u64;
            c.g[A1][0] = r.next_u32() as u64;
            c.g[A2][0] = sx(SELF);
            c.g[A3][0] = sx(BUF);
            set_answer(c, r.next_u32(), r.next_u32());
        });
    }

    wrapped!(new_compare_room_names, a_lobby_man_compare_room_names);

    #[test]
    fn lobby_man_compare_room_names_boundary() {
        run(new_compare_room_names, 0x0025_93b8, 120, &|c, r, _seed| {
            fill(c, r, SELF, 0x20);
            fill(c, r, BUF, 0x20);
            c.g[A0][0] = r.next_u32() as u64;
            c.g[A1][0] = r.next_u32() as u64;
            c.g[A2][0] = sx(SELF);
            c.g[A3][0] = sx(BUF);
            set_answer(c, r.next_u32(), r.next_u32());
        });
    }

    wrapped!(new_on_recv_debug, a_lobby_man_on_recv_debug);

    #[test]
    fn lobby_man_on_recv_debug_boundary() {
        run(new_on_recv_debug, 0x0025_98a8, 120, &|c, r, _seed| {
            fill(c, r, SELF, 0x40);
            fill(c, r, BUF, 0x40);
            let api = SELF + 0x54;
            put32(c, api, BUF + 4 * (r.next_u32() % 8));
            c.g[A0][0] = sx(SELF);
            c.g[A1][0] = sx(BUF + 0x20);
            set_answer(c, r.next_u32(), r.next_u32());
        });
    }

    // LobbyMan_Create: allocates 0x300 bytes, runs the ctor, stores the low word in gp-0xc8 and
    // returns the ctor's whole v0 (high word varied).
    wrapped!(new_lobby_create, a_lobby_man_create);

    #[test]
    fn lobby_man_create_boundary() {
        run(new_lobby_create, 0x0025_b650, 120, &|c, r, seed| {
            fill(c, r, BUF, 0x80);
            put32(c, GAME_GP.wrapping_sub(0xc8), 0xdead_beef);
            set_alloc(c, BUF, r.next_u32());
            set_answer(
                c,
                BUF + 4 * (seed % 4),
                if seed % 3 == 0 { r.next_u32() } else { 0 },
            );
        });
    }

    // LobbyMan_CancelLogin: state != 8 returns the sign-extended state (0/1/9/negative cases);
    // state == 8 cancels callbacks with (mpLobbyApi, mRequestId) and returns the callee's v0.
    wrapped!(new_lobby_cancel_login, a_lobby_man_cancel_login);

    #[test]
    fn lobby_man_cancel_login_boundary() {
        run(new_lobby_cancel_login, 0x0025_c878, 150, &|c, r, seed| {
            fill(c, r, SELF, 0x60);
            let state = match seed % 6 {
                0 | 1 | 2 => 8u32,
                3 => 0,
                4 => 9,
                _ => 0x8000_0000,
            };
            put32(c, SELF, state);
            c.g[A0][0] = sx(SELF);
            c.g[A1][0] = sx(r.next_u32());
            c.g[A2][0] = sx(r.next_u32());
            c.g[A3][0] = sx(r.next_u32());
            set_answer(c, r.next_u32(), r.next_u32());
        });
    }

    // LobbyMan_SelectPersonaIndex: loads the persona word at self + index*4 + 0x70 and forwards
    // it with self; returns the callee's whole v0.
    wrapped!(new_select_persona, a_lobby_man_select_persona_index);

    #[test]
    fn lobby_man_select_persona_index_boundary() {
        run(new_select_persona, 0x0025_cd28, 120, &|c, r, _seed| {
            fill(c, r, SELF, 0x80);
            c.g[A0][0] = sx(SELF);
            c.g[A1][0] = sx(r.next_u32() % 4);
            c.g[A2][0] = sx(r.next_u32());
            c.g[A3][0] = sx(r.next_u32());
            set_answer(c, r.next_u32(), r.next_u32());
        });
    }

    // The two empty reply stubs make no calls and write nothing; only pc returns to ra.
    wrapped!(new_on_mesg_reply, a_lobby_man_on_mesg_reply);

    #[test]
    fn lobby_man_on_mesg_reply_boundary() {
        run_leaf(new_on_mesg_reply, 0x0025_fc20, 40, &|c, r, _seed| {
            c.g[A0][0] = sx(SELF);
            c.g[A1][0] = sx(r.next_u32());
        });
    }

    wrapped!(new_send_decline, a_lobby_man_send_decline);

    #[test]
    fn lobby_man_send_decline_boundary() {
        run(new_send_decline, 0x0025_fc28, 120, &|c, r, _seed| {
            c.g[A0][0] = sx(SELF);
            c.g[A1][0] = sx(BUF);
            c.g[A2][0] = sx(r.next_u32());
            c.g[A3][0] = sx(r.next_u32());
            set_answer(c, r.next_u32(), r.next_u32());
        });
    }

    wrapped!(new_send_abort, a_lobby_man_send_abort_chal);

    #[test]
    fn lobby_man_send_abort_chal_boundary() {
        run(new_send_abort, 0x0025_fc48, 120, &|c, r, _seed| {
            fill(c, r, SELF, 0x40);
            c.g[A0][0] = sx(SELF);
            c.g[A1][0] = sx(r.next_u32());
            c.g[A2][0] = sx(r.next_u32());
            c.g[A3][0] = sx(r.next_u32());
            set_answer(c, r.next_u32(), r.next_u32());
        });
    }

    wrapped!(new_on_send_reply, a_buddy_man_on_send_message_reply);

    #[test]
    fn buddy_man_on_send_message_reply_boundary() {
        run_leaf(new_on_send_reply, 0x0026_1a20, 40, &|c, r, _seed| {
            c.g[A0][0] = sx(SELF);
            c.g[A1][0] = sx(r.next_u32());
        });
    }

    // BuddyMan_IsBuddyAt/IsBlockedAt: compare the full 64-bit callee answer against zero (null,
    // low-word nonzero, high-word-only nonzero, sign-extended random).
    wrapped!(new_is_buddy_at, a_buddy_man_is_buddy_at);

    #[test]
    fn buddy_man_is_buddy_at_boundary() {
        run(new_is_buddy_at, 0x0026_2390, 120, &|c, r, seed| {
            c.g[A0][0] = sx(SELF);
            c.g[A1][0] = sx(r.next_u32() % 8);
            let (lo, hi) = match seed % 6 {
                0 => (0, 0),
                1 => (r.next_u32() | 1, 0),
                2 => (0, 1),
                3 => (0xffff_ffff, 0xffff_ffff),
                4 => (r.next_u32(), r.next_u32()),
                _ => (0, 0),
            };
            set_answer(c, lo, hi);
        });
    }

    wrapped!(new_is_blocked_at, a_buddy_man_is_blocked_at);

    #[test]
    fn buddy_man_is_blocked_at_boundary() {
        run(new_is_blocked_at, 0x0026_23e0, 120, &|c, r, seed| {
            c.g[A0][0] = sx(SELF);
            c.g[A1][0] = sx(r.next_u32() % 8);
            let (lo, hi) = match seed % 6 {
                0 => (0, 0),
                1 => (r.next_u32() | 1, 0),
                2 => (0, 1),
                3 => (0xffff_ffff, 0xffff_ffff),
                4 => (r.next_u32(), r.next_u32()),
                _ => (0, 0),
            };
            set_answer(c, lo, hi);
        });
    }

    // BuddyMan_GetBuddyAt/GetBlockedAt: call the roster entry getter; null entry, flag clear,
    // flag set with low-only and non-canonical high words preserved on return.
    wrapped!(new_get_buddy_at, a_buddy_man_get_buddy_at);

    #[test]
    fn buddy_man_get_buddy_at_boundary() {
        run(new_get_buddy_at, 0x0026_2620, 120, &|c, r, seed| {
            fill(c, r, SELF, 0x60);
            c.g[A0][0] = sx(BUF);
            c.g[A1][0] = sx(r.next_u32() % 6);
            if seed % 5 == 0 {
                set_answer(c, 0, 0);
            } else {
                let hi = if seed % 3 == 0 { r.next_u32() } else { 0 };
                set_answer(c, SELF, hi);
                let flags = if seed % 3 == 1 {
                    ROSTER_BUDDY_FLAG
                } else {
                    r.next_u32() & !ROSTER_BUDDY_FLAG
                };
                put32(c, SELF + ROSTER_ENTRY_FLAGS, flags);
            }
        });
    }

    wrapped!(new_get_blocked_at, a_buddy_man_get_blocked_at);

    #[test]
    fn buddy_man_get_blocked_at_boundary() {
        run(new_get_blocked_at, 0x0026_2658, 120, &|c, r, seed| {
            fill(c, r, SELF, 0x60);
            c.g[A0][0] = sx(BUF);
            c.g[A1][0] = sx(r.next_u32() % 6);
            if seed % 5 == 0 {
                set_answer(c, 0, 0);
            } else {
                let hi = if seed % 3 == 0 { r.next_u32() } else { 0 };
                set_answer(c, SELF, hi);
                let flags = if seed % 3 == 1 {
                    ROSTER_BLOCKED_FLAG
                } else {
                    r.next_u32() & !ROSTER_BLOCKED_FLAG
                };
                put32(c, SELF + ROSTER_ENTRY_FLAGS, flags);
            }
        });
    }

    // --- Front-end/shared-login/USB/VOIP/socket wrappers. --------------------------------------

    wrapped!(new_fe_hook_ctor, a_fe_net_hook_ctor);

    #[test]
    fn fe_net_hook_ctor_boundary() {
        run_leaf(new_fe_hook_ctor, 0x0026_3660, 60, &|c, r, _seed| {
            fill(c, r, SELF, 0x40);
            c.g[A0][0] = sx(SELF);
            c.g[A1][0] = sx(r.next_u32());
        });
    }

    wrapped!(new_fe_hook2_ctor, a_fe_net_hook2_ctor);

    #[test]
    fn fe_net_hook2_ctor_boundary() {
        run_leaf(new_fe_hook2_ctor, 0x0026_3998, 60, &|c, r, _seed| {
            fill(c, r, SELF, 0x40);
            c.g[A0][0] = sx(SELF);
            c.g[A1][0] = sx(r.next_u32());
        });
    }

    wrapped!(new_shared_login_create, a_c_shared_login_man_create);

    #[test]
    fn c_shared_login_man_create_boundary() {
        run(new_shared_login_create, 0x0026_5880, 120, &|c, r, seed| {
            fill(c, r, BUF, 0x40);
            put32(c, GAME_GP.wrapping_add(0x2e0), 0xdead_beef);
            set_alloc(c, BUF, r.next_u32());
            set_answer(
                c,
                BUF + 4 * (seed % 4),
                if seed % 3 == 0 { r.next_u32() } else { 0 },
            );
        });
    }

    wrapped!(new_shared_login_ctor, a_c_shared_login_man_ctor);

    #[test]
    fn c_shared_login_man_ctor_boundary() {
        run(new_shared_login_ctor, 0x0026_58e0, 120, &|c, r, _seed| {
            fill(c, r, SELF, 0x40);
            c.g[A0][0] = sx(SELF);
            c.g[A1][0] = sx(r.next_u32());
            set_answer(c, r.next_u32(), r.next_u32());
        });
    }

    macro_rules! request_boundary {
        ($new:ident, $newf:expr, $test:ident, $entry:expr) => {
            wrapped!($new, $newf);

            #[test]
            fn $test() {
                run_leaf($new, $entry, 60, &|c, r, seed| {
                    fill(c, r, SELF, 0x20);
                    c.g[A0][0] = sx(SELF + 4 * (seed % 4));
                    c.g[A1][0] = sx(r.next_u32());
                });
            }
        };
    }

    request_boundary!(
        new_request_load,
        a_c_shared_login_man_request_load,
        c_shared_login_man_request_load_boundary,
        0x0026_5df0
    );
    request_boundary!(
        new_request_update,
        a_c_shared_login_man_request_update,
        c_shared_login_man_request_update_boundary,
        0x0026_5e00
    );
    request_boundary!(
        new_request_create,
        a_c_shared_login_man_request_create,
        c_shared_login_man_request_create_boundary,
        0x0026_5e10
    );
    request_boundary!(
        new_request_delete,
        a_c_shared_login_man_request_delete,
        c_shared_login_man_request_delete_boundary,
        0x0026_5e20
    );
    request_boundary!(
        new_request_finish,
        a_c_shared_login_man_request_finish,
        c_shared_login_man_request_finish_boundary,
        0x0026_5e30
    );

    // cSharedLoginMan_McSeek: origin 0, 1, 2, all-ones, high-word-only nonzero with low 1 and 0,
    // random 64-bit; the callee receives (memCard, offset, mcOrigin) and cardOp becomes 5.
    wrapped!(new_mc_seek, a_c_shared_login_man_mc_seek);

    #[test]
    fn c_shared_login_man_mc_seek_boundary() {
        run(new_mc_seek, 0x0026_62e8, 180, &|c, r, seed| {
            put32(c, GAME_GP.wrapping_add(0x2e8), BUF + 4 * (seed % 4));
            put32(c, GAME_GP.wrapping_add(0x2e4), 0xdead_beef);
            let origin: u64 = match seed % 8 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 0xffff_ffff_ffff_ffff,
                4 => 0x0000_0001_0000_0001,
                5 => 0x0000_0001_0000_0000,
                6 => 0x8000_0000_0000_0001,
                _ => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
            };
            c.g[A0][0] = sx(r.next_u32());
            c.g[A1][0] = sx(BUF + 4 * (r.next_u32() % 8));
            c.g[A2][0] = origin;
            c.g[A3][0] = sx(r.next_u32());
            set_answer(c, r.next_u32(), r.next_u32());
        });
    }

    wrapped!(new_usb_create, a_c_usb_keyboard_create);

    #[test]
    fn c_usb_keyboard_create_boundary() {
        run(new_usb_create, 0x0026_6788, 120, &|c, r, seed| {
            fill(c, r, BUF, 0x80);
            put32(c, GAME_GP.wrapping_add(0x300), 0xdead_beef);
            set_alloc(c, BUF, r.next_u32());
            set_answer(
                c,
                BUF + 4 * (seed % 4),
                if seed % 3 == 0 { r.next_u32() } else { 0 },
            );
        });
    }

    // cUsbKeyboard_Destroy: absent global (no call), present global (dtor with flags 3, clear).
    #[test]
    fn c_usb_keyboard_destroy_boundary() {
        run(a_c_usb_keyboard_destroy, 0x0026_67c0, 120, &|c, r, seed| {
            let present = seed % 3 != 0;
            put32(
                c,
                GAME_GP.wrapping_add(0x300),
                if present { BUF + 4 * (seed % 4) } else { 0 },
            );
            c.g[A0][0] = sx(r.next_u32());
            c.g[A1][0] = sx(r.next_u32());
            set_answer(c, r.next_u32(), r.next_u32());
        });
    }

    // cVoipMan_ToggleActive: active word zero (activate) and nonzero (deactivate); returns the
    // callee's whole v0.
    wrapped!(new_voip_toggle, a_c_voip_man_toggle_active);

    #[test]
    fn c_voip_man_toggle_active_boundary() {
        run(new_voip_toggle, 0x0026_6ed0, 120, &|c, r, seed| {
            fill(c, r, SELF, 0x20);
            let active = match seed % 3 {
                0 => 0,
                1 => 1,
                _ => r.next_u32() | 1,
            };
            put32(c, SELF + VOIP_MAN_ACTIVE, active);
            c.g[A0][0] = sx(SELF);
            c.g[A1][0] = sx(r.next_u32());
            set_answer(c, r.next_u32(), r.next_u32());
        });
    }

    // cVoipMan_QueryState: object pointer zero (returns 0, no call) and nonzero (calls the RPC
    // status bit and returns its whole v0).
    wrapped!(new_voip_query, a_c_voip_man_query_state);

    #[test]
    fn c_voip_man_query_state_boundary() {
        run(new_voip_query, 0x0026_6f08, 120, &|c, r, seed| {
            fill(c, r, SELF, 0x20);
            let ptr = match seed % 4 {
                0 => 0,
                1 => 1,
                2 => 0x8000_0000,
                _ => r.next_u32() | 1,
            };
            put32(c, SELF, ptr);
            c.g[A0][0] = sx(SELF);
            c.g[A1][0] = sx(r.next_u32());
            set_answer(c, r.next_u32(), r.next_u32());
        });
    }

    wrapped!(new_voip_shared_status, a_c_voip_man_get_shared_status);

    #[test]
    fn c_voip_man_get_shared_status_boundary() {
        run(new_voip_shared_status, 0x0026_6f38, 120, &|c, r, _seed| {
            c.g[A0][0] = sx(SELF + 4 * (r.next_u32() % 4));
            c.g[A1][0] = sx(r.next_u32());
            set_answer(c, r.next_u32(), r.next_u32());
        });
    }

    wrapped!(new_dsock_disconnect, a_c_dsock_channel_base_disconnect);

    #[test]
    fn c_dsock_channel_base_disconnect_boundary() {
        run(new_dsock_disconnect, 0x0026_7da8, 120, &|c, r, _seed| {
            c.g[A0][0] = sx(SELF + 4 * (r.next_u32() % 4));
            c.g[A1][0] = sx(r.next_u32());
            set_answer(c, r.next_u32(), r.next_u32());
        });
    }

    // --- Net_UpdateConnect. --------------------------------------------------------------------
    // Branches: state 0, negative and >2 (no action); state 2 with comm state 6 (disconnect with
    // the comm error) and not 6 (no action); state 1 with comm state 5 (state -> 2, allocate
    // message and node, fill and link the node into the lobby event list); state 1 with comm
    // state 6 (disconnect with the comm error); state 1 with other comm state and timer < 0.0
    // (disconnect with 0x2d3f3f3f); state 1 with timer >= 0.0 (count the timer down by the app
    // frame time). The list-node "node + 8 == 0" branch is unreachable with a valid allocator
    // pointer (it only skips the node->msg store).

    #[test]
    fn net_update_connect_boundary() {
        run(a_net_update_connect, 0x0026_3828, 240, &|c, r, seed| {
            fill(c, r, SELF, 0x20);
            fill(c, r, MSG_BUF, 0x20);
            fill(c, r, NODE_BUF, 0x20);
            fill(c, r, LOBBY, 0x60);
            fill(c, r, HEAD, 0x20);
            fill(c, r, COMM, 0x20);
            fill(c, r, APP, 0x20);
            put32(c, GAME_GP.wrapping_sub(0x238), COMM);
            put32(c, GAME_GP.wrapping_sub(0xc8), LOBBY);
            put32(c, GAME_GP.wrapping_sub(0x848), APP);
            put32(c, HEAD, HEAD);
            put32(c, HEAD.wrapping_add(4), HEAD);
            put32(c, LOBBY + LOBBY_MAN_EVENT_HEAD, HEAD);
            put32(c, CFG + CFG_ALLOC8, MSG_BUF);
            put32(c, CFG + CFG_ALLOC_NODE, NODE_BUF);
            put32(c, CFG + CFG_ALLOC_HI, if seed % 5 == 0 { 1 } else { 0 });
            set_answer(c, r.next_u32(), r.next_u32());
            c.g[A0][0] = sx(SELF);
            c.g[A1][0] = sx(r.next_u32());
            c.g[A2][0] = sx(r.next_u32());
            c.g[A3][0] = sx(r.next_u32());
            let variant = seed % 10;
            let (state, comm_state): (u32, u32) = match variant {
                0 => (0, r.next_u32()),
                1 => (1, 3),
                2 => (2, 6),
                3 => (2, 3),
                4 => (1, 6),
                5 => (1, 5),
                6 => (1, 3),
                7 => (1, 4),
                8 => (0xffff_ffff, r.next_u32()),
                _ => (3, r.next_u32()),
            };
            put32(c, SELF, state);
            put32(c, COMM + COMM_SYSTEM_STATE, comm_state);
            put32(c, COMM + COMM_SYSTEM_ERROR, r.next_u32());
            let timer_bits: u32 = match variant {
                6 => 0xbf80_0000,                // -1.0 (expired)
                7 => r.edge_f32() & 0x7fff_ffff, // non-negative edge value
                _ => r.edge_f32(),
            };
            put32(c, SELF + 4, timer_bits);
            put32(c, APP + APP_TIMER_PERIOD, r.edge_f32());
        });
    }
}
