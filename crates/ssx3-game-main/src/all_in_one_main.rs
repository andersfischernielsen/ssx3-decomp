//! `all_in_one_main` (main loop and game modes), native (`docs/plans/single-loop.md`,
//! cluster n24, list `list-n24-main-all_in_one_main-1`): the UI screen flags helper, the
//! small destructors and constructors of the FE/UI classes, the UI input-mask helpers, the
//! popup option reset handlers, and the two pointer-vector insert-aux copies.
//!
//! Guest objects stay at their real addresses and layouts, reached through the named offsets
//! below. Calls into code that is still register-level stay `call_full` calls by address with
//! whole 64-bit argument lanes (same-unit calls included, so the call logs match the generated
//! bodies').
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, scratch
//! register leftovers (including the `a0` compare flag of `cFEPopupOptionReset_onWidgetMenu`
//! and the incidental `v0` of void paths), and stale argument lanes for callees that ignore
//! them. Floats: none. Kernel services: none. No function is held out of `TYPED`.

use crate::abi::{arg64, ret, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const DELETE_THIS: u32 = 0x0031_7e50;
const BXSTRING_WITH_FLAGS: u32 = 0x0031_8260;
const MENU_ITEM_DTOR: u32 = 0x002c_a280;
const MENU_PAGE_DTOR: u32 = 0x002c_aa80;
const UI_SCREEN_DTOR: u32 = 0x0039_c558;
const UI_SCREEN_FLAGS_CTOR: u32 = 0x001d_d580;
const C_LIST_CTOR: u32 = 0x0039_77e8;
const UI_THING_CTOR: u32 = 0x0039_fb30;
const FEMODULE_GET_PAD_MASK: u32 = 0x001a_1cd0;
const FEMODULE_SET_PAD_MASK: u32 = 0x001a_1cb8;
const UI_STATE_DTOR: u32 = 0x0039_e390;
const GET_HASH: u32 = 0x0031_7670;
const UI_ENGINE_ADD_SCREEN: u32 = 0x0039_7cc0;
const UI_SCREEN_PLAY_FRAME: u32 = 0x0039_c870;
const UI_STATE_POP: u32 = 0x0039_f190;
const MEM_ALLOC_ONE: u32 = 0x0031_7d70;
const MEM_ALLOC_MANY: u32 = 0x0031_7e30;
const MEMMOVE: u32 = 0x0041_610c;
const MEM_FREE_MANY: u32 = 0x0031_7e98;

// --- Guest data, strings and offsets. ----------------------------------------------------------

/// Flag halfword / screen fields.
const SCREEN_FLAGS: u32 = 0x0;

/// Module base v-tables and field offsets.
const MODULE_BASE_VTABLE: u32 = 0x0046_d970;
const LOBBY_MENU_BASE_VTABLE: u32 = 0x0046_d948;
const FE_MODULE_CAMERA_VTABLE: u32 = 0x0045_b8b0;
const MODULE_VTABLE: u32 = 0x0;
const FE_MODULE_CAMERA_VTABLE_FIELD: u32 = 0x90;

/// `cPrivateMessage`: v-table at `+0xc`, three string members at `+8`, `+4`, `+0`.
const PRIVATE_MESSAGE_VTABLE: u32 = 0x0046_d8c0;
const PRIVATE_MESSAGE_VTABLE_FIELD: u32 = 0x0c;
const PRIVATE_MESSAGE_MEMBER_8: u32 = 0x08;
const PRIVATE_MESSAGE_MEMBER_4: u32 = 0x04;

/// `LobbyMenuMessagePage`: the embedded item at `+0x130`.
const MESSAGE_PAGE_ITEM: u32 = 0x130;
const DESTRUCT_WITH_FLAGS: u64 = 2;

/// Keyboard screen constructor fields and v-tables.
const UI_SCREEN_INITIAL_VTABLE: u32 = 0x0049_4670;
const UI_SCREEN_AUX_VTABLE: u32 = 0x0049_49e8;
const UI_SCREEN_FINAL_VTABLE: u32 = 0x0046_d1a0;
const SCREEN_SELF_0: u32 = 0x00;
const SCREEN_SELF_4: u32 = 0x04;
const SCREEN_VTABLE: u32 = 0x08;
const SCREEN_ZERO_C: u32 = 0x0c;
const SCREEN_ZERO_10: u32 = 0x10;
const SCREEN_FLAGS_14: u32 = 0x14;
const SCREEN_LIST_18: u32 = 0x18;
const SCREEN_ZERO_34: u32 = 0x34;
const SCREEN_ZERO_38: u32 = 0x38;
const SCREEN_ZERO_3C: u32 = 0x3c;
const SCREEN_UI_THING_40: u32 = 0x40;
const SCREEN_AUX_VTABLE_48: u32 = 0x48;
const SCREEN_LIST_B4: u32 = 0xb4;
const SCREEN_ZERO_D0: u32 = 0xd0;

/// `UIInputMask`: the engine chain is `*(*(mask + 0x10))`, written at `+0x15`.
const INPUT_MASK_ENGINE_PTR: u32 = 0x10;
const INPUT_MASK_BYTE: u32 = 0x15;
const REBUILD_LOOP_HEAD: u32 = 0x001d_d7b8;

/// `cFEPopupOptionReset` v-table, string keys, fields and handler loop heads.
const OPTION_RESET_VTABLE: u32 = 0x0046_b3d0;
const OPTION_RESET_VTABLE_FIELD: u32 = 0x08;
const OPTION_RESET_HASH: u32 = 0x0c;
const OPTION_RESET_OWNER: u32 = 0x10;
const OPTION_RESET_WIDGET: u32 = 0x40;
const OPTION_RESET_ACTIVE: u32 = 0x48;
const OPTION_RESET_STATE_OFFSET: u32 = 0x18;
const OPTION_RESET_HASH_NAME: u32 = 0x0045_dd20;
const OPTION_RESET_ON_HASH: u32 = 0x004a_14e8;
const OPTION_RESET_OFF_HASH: u32 = 0x004a_14f0;

/// `cFEPopupVideoCalibration` v-table.
const VIDEO_CALIBRATION_VTABLE: u32 = 0x0046_b300;

/// Widget event fields and the `onWidgetMenu` key constant.
const WIDGET_ID: u32 = 0x38;
const WIDGET_EVENT_MENU: u64 = 5;

/// `StdList_Clear`: sentinel at `*(list + 4)`, next at `+0`, prev at `+4`.
const LIST_HEAD: u32 = 0x04;
const SENTINEL_PREV: u32 = 0x04;
const CLEAR_LOOP_HEAD: u32 = 0x001d_b740;

/// `StdVector_InsertAux`: pointer-vector fields and allocation name/tags.
const VEC_START: u32 = 0x04;
const VEC_FINISH: u32 = 0x08;
const VEC_END: u32 = 0x0c;
const ALLOC_NAME: u32 = 0x0045_cde8;
const ALLOC_FLAGS: u64 = 0x2000_0000;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Sign-extend the low byte of `v` to a whole 64-bit register value.
#[inline]
fn sext8(v: u32) -> u64 {
    let b = v as u8 as i8 as i32;
    sx(b as u32)
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- UIScreenFlags_ctor (0x001dd580). ----------------------------------------------------------

/// `UIScreenFlags* UIScreenFlags_ctor(UIScreenFlags* self)` (0x1dd580): set bit 0 and clear
/// bit 1 of the flag halfword at `+0` and return the whole incoming `self`.
pub fn ui_screen_flags_ctor(c: &mut Cpu, self_full: u64) -> u64 {
    let this = self_full as u32;
    let at = this.wrapping_add(SCREEN_FLAGS);
    let flags = c.lhu(at) as u32;
    let flags = (flags | 1) & 0xfffd;
    c.sh(at, flags as u64);
    self_full
}

// --- gcc v-table destructors (0x001dc900, 0x001dc940, 0x001dcac0). -----------------------------

/// The shape shared by the gcc deleting destructors: install `vtable` at `this + field`, then
/// call `operator delete` on the whole incoming `self` when bit 0 of `flags` is set (the delete
/// call keeps the masked flag in `a1`, as the generated body does).
fn vtable_dtor(c: &mut Cpu, this_full: u64, flags_full: u64, vtable: u32, field: u32) -> R<()> {
    let this = this_full as u32;
    let masked = flags_full & 1;
    wr32(c, this.wrapping_add(field), vtable);
    if masked != 0 {
        call_full(c, DELETE_THIS, [this_full, masked, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

/// `ModuleBase_dtor(this, flags)` (0x1dc900).
pub fn module_base_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    vtable_dtor(c, this_full, flags_full, MODULE_BASE_VTABLE, MODULE_VTABLE)
}

/// `LobbyMenuBase_dtor(this, flags)` (0x1dc940).
pub fn lobby_menu_base_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    vtable_dtor(
        c,
        this_full,
        flags_full,
        LOBBY_MENU_BASE_VTABLE,
        MODULE_VTABLE,
    )
}

/// `FEModuleCamera_dtor(this, flags)` (0x1dcac0): the v-table is stored at `this + 0x90`.
pub fn fe_module_camera_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    vtable_dtor(
        c,
        this_full,
        flags_full,
        FE_MODULE_CAMERA_VTABLE,
        FE_MODULE_CAMERA_VTABLE_FIELD,
    )
}

// --- cPrivateMessage_dtor_2 (0x001dcaf0). ------------------------------------------------------

/// `cPrivateMessage` deleting destructor (0x1dcaf0): install the v-table at `+0xc`, destroy
/// the three members at `+8`, `+4`, `+0` (`0x318260` with flags 2), then delete the whole
/// incoming `self` when bit 0 of the flags is set.
pub fn c_private_message_dtor_2(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    wr32(
        c,
        this.wrapping_add(PRIVATE_MESSAGE_VTABLE_FIELD),
        PRIVATE_MESSAGE_VTABLE,
    );
    call_full(
        c,
        BXSTRING_WITH_FLAGS,
        [
            sx(this.wrapping_add(PRIVATE_MESSAGE_MEMBER_8)),
            DESTRUCT_WITH_FLAGS,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    call_full(
        c,
        BXSTRING_WITH_FLAGS,
        [
            sx(this.wrapping_add(PRIVATE_MESSAGE_MEMBER_4)),
            DESTRUCT_WITH_FLAGS,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    call_full(
        c,
        BXSTRING_WITH_FLAGS,
        [this_full, DESTRUCT_WITH_FLAGS, 0, 0, 0, 0, 0, 0],
    )?;
    if flags_full & 1 != 0 {
        call_full(
            c,
            DELETE_THIS,
            [this_full, DESTRUCT_WITH_FLAGS, 0, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(())
}

// --- LobbyMenuMessagePage_dtor (0x001dcd58). ---------------------------------------------------

/// `LobbyMenuMessagePage::~LobbyMenuMessagePage(this, flags)` (0x1dcd58): destroy the embedded
/// item at `+0x130` (`MenuSysItem_dtor(..., 2)`) and then the base page with the whole incoming
/// `flags`.
pub fn lobby_menu_message_page_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    call_full(
        c,
        MENU_ITEM_DTOR,
        [
            sx(this.wrapping_add(MESSAGE_PAGE_ITEM)),
            DESTRUCT_WITH_FLAGS,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    call_full(c, MENU_PAGE_DTOR, [this_full, flags_full, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- UIScreenVt46d1a0 dtor and ctor (0x001dd598, 0x001dd5b8). ----------------------------------

/// `UIScreenVt46d1a0::~UIScreenVt46d1a0(this, flags)` (0x1dd598): forward both whole incoming
/// lanes to the base screen destructor (0x39c558), which takes `(screen, flags)`.
pub fn ui_screen_vt46d1a0_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    call_full(c, UI_SCREEN_DTOR, [this_full, flags_full, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// `UIScreenVt46d1a0::UIScreenVt46d1a0(this)` (0x1dd5b8): build the keyboard screen (flags at
/// `+0x14`, list at `+0x18`, UI thing at `+0x40`, second list at `+0xb4`), store the v-tables
/// `0x494670` then `0x46d1a0` at `+8` and `0x4949e8` at `+0x48`, and return the whole incoming
/// `self`.
pub fn ui_screen_vt46d1a0_ctor(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    wr32(c, this.wrapping_add(SCREEN_SELF_4), this);
    wr32(c, this.wrapping_add(SCREEN_SELF_0), this);
    wr32(c, this.wrapping_add(SCREEN_ZERO_C), 0);
    wr32(c, this.wrapping_add(SCREEN_ZERO_10), 0);
    wr32(
        c,
        this.wrapping_add(SCREEN_VTABLE),
        UI_SCREEN_INITIAL_VTABLE,
    );
    call_full(
        c,
        UI_SCREEN_FLAGS_CTOR,
        [sx(this.wrapping_add(SCREEN_FLAGS_14)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        C_LIST_CTOR,
        [sx(this.wrapping_add(SCREEN_LIST_18)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    wr32(c, this.wrapping_add(SCREEN_ZERO_34), 0);
    wr32(c, this.wrapping_add(SCREEN_ZERO_38), 0);
    wr32(c, this.wrapping_add(SCREEN_ZERO_3C), 0);
    call_full(
        c,
        UI_THING_CTOR,
        [
            sx(this.wrapping_add(SCREEN_UI_THING_40)),
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    wr32(
        c,
        this.wrapping_add(SCREEN_AUX_VTABLE_48),
        UI_SCREEN_AUX_VTABLE,
    );
    call_full(
        c,
        C_LIST_CTOR,
        [sx(this.wrapping_add(SCREEN_LIST_B4)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    wr32(c, this.wrapping_add(SCREEN_ZERO_D0), 0);
    wr32(c, this.wrapping_add(SCREEN_VTABLE), UI_SCREEN_FINAL_VTABLE);
    Ok(this_full)
}

// --- UIInputMask_Rebuild (0x001dd778). ---------------------------------------------------------

/// `void UIInputMask_Rebuild(UIInputMask* mask, int count)` (0x1dd778): the byte at `+0x15`
/// becomes the AND over the signed-byte `count` players (at most none) of the complements of
/// `FEModule_GetPlayerPadMask(engine, i)`, starting at `0xff`; the engine is
/// `*(*(mask + 0x10))`. A due event is delivered at the loop back edge.
pub fn ui_input_mask_rebuild(c: &mut Cpu, mask: u32, count_raw: u32) -> R<()> {
    let count = (count_raw as u8 as i8) as i64;
    let parent = c.lw(mask.wrapping_add(INPUT_MASK_ENGINE_PTR)) as u32;
    let engine = c.lw(parent);
    let mut acc: u32 = 0xff;
    if count > 0 {
        let mut index: u32 = 0;
        loop {
            let result = call_full(
                c,
                FEMODULE_GET_PAD_MASK,
                [engine, sext8(index), 0, 0, 0, 0, 0, 0],
            )?;
            let next = sx(index.wrapping_add(1)) as u32;
            acc &= !(result as u8) as u32;
            let more = (sx(next) as i64) < count;
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, REBUILD_LOOP_HEAD);
            }
            index = next;
        }
    }
    c.sb(mask.wrapping_add(INPUT_MASK_BYTE), acc as u64);
    Ok(())
}

// --- UIInputMask_SetBit (0x001dd800). ----------------------------------------------------------

/// `void UIInputMask_SetBit(UIInputMask* mask, int player, int controller)` (0x1dd800): call
/// `FEModule_SetPlayerPadMask(engine, player, (1 << controller) & 0xff)` with the engine at
/// `*(*(mask + 0x10))`; both arguments are sign-extended bytes and the controller is masked to
/// five bits for the shift.
pub fn ui_input_mask_set_bit(
    c: &mut Cpu,
    mask: u32,
    player_raw: u32,
    controller_raw: u32,
) -> R<()> {
    let parent = c.lw(mask.wrapping_add(INPUT_MASK_ENGINE_PTR)) as u32;
    let engine = c.lw(parent);
    let controller = sext8(controller_raw) as u32;
    let shift = controller & 31;
    let bits = ((1u32 << shift) & 0xff) as u64;
    call_full(
        c,
        FEMODULE_SET_PAD_MASK,
        [engine, sext8(player_raw), bits, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- cFEPopupOptionReset destructor and constructor (0x001de9f8, 0x001dea20). ----------------

/// `cFEPopupOptionReset::~cFEPopupOptionReset(this, flags)` (0x1de9f8): install the v-table at
/// `+8`, then call `UIState_dtor(this, flags)` with both whole incoming lanes.
pub fn c_fe_popup_option_reset_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    wr32(
        c,
        this.wrapping_add(OPTION_RESET_VTABLE_FIELD),
        OPTION_RESET_VTABLE,
    );
    call_full(c, UI_STATE_DTOR, [this_full, flags_full, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// `void cFEPopupOptionReset::onCreateScreen(void* self)` (0x1dea20): hash the option-reset
/// string into `self + 0xc`, add the screen by hash through `0x397cc0` (using `self+0x10` and
/// the whole `this`), store the widget at `+0x40` and, when its whole word is nonzero, play
/// its frame (`0x39c870`).
pub fn cfe_popup_option_reset_init(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let hash = call_full(
        c,
        GET_HASH,
        [OPTION_RESET_HASH_NAME as u64, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let owner = c.lw(this.wrapping_add(OPTION_RESET_OWNER));
    wr32(c, this.wrapping_add(OPTION_RESET_HASH), hash as u32);
    let widget = call_full(
        c,
        UI_ENGINE_ADD_SCREEN,
        [owner, this_full, hash, 0, 0, 0, 0, 0],
    )?;
    wr32(c, this.wrapping_add(OPTION_RESET_WIDGET), widget as u32);
    if widget != 0 {
        call_full(c, UI_SCREEN_PLAY_FRAME, [widget, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- cFEPopupOptionReset_OnWidgetAction (0x001deaa8). ------------------------------------------

/// `void cFEPopupOptionReset::onWidgetEvent(void* self, void* widget, int event)`
/// (0x1deaa8): require a non-null `widget`, event 5, and a match of `*(widget + 0x38)` with
/// the hash of one of two option strings. The first match writes 1 at `self+0x48`; else the
/// word is reloaded after the first hash call and a second match writes 0. Both matches pop
/// the UI state stack at `*(self+0x10) + 0x18` through `0x39f190` with argument 1.
pub fn cfe_popup_option_reset_on_widget_action(
    c: &mut Cpu,
    this_full: u64,
    widget_full: u64,
    event_full: u64,
) -> R<()> {
    if widget_full == 0 {
        return Ok(());
    }
    if event_full != WIDGET_EVENT_MENU {
        return Ok(());
    }
    let this = this_full as u32;
    let widget = widget_full as u32;
    let stored = c.lw(widget.wrapping_add(WIDGET_ID));
    let hash1 = call_full(
        c,
        GET_HASH,
        [OPTION_RESET_ON_HASH as u64, 0, 0, 0, 0, 0, 0, 0],
    )?;
    if stored == hash1 {
        let state = c.lw(this.wrapping_add(OPTION_RESET_OWNER)) as u32;
        c.sb(this.wrapping_add(OPTION_RESET_ACTIVE), 1);
        call_full(
            c,
            UI_STATE_POP,
            [
                sx(state.wrapping_add(OPTION_RESET_STATE_OFFSET)),
                1,
                0,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        return Ok(());
    }
    let stored = c.lw(widget.wrapping_add(WIDGET_ID));
    let hash2 = call_full(
        c,
        GET_HASH,
        [OPTION_RESET_OFF_HASH as u64, 0, 0, 0, 0, 0, 0, 0],
    )?;
    if stored != hash2 {
        return Ok(());
    }
    let state = c.lw(this.wrapping_add(OPTION_RESET_OWNER)) as u32;
    c.sb(this.wrapping_add(OPTION_RESET_ACTIVE), 0);
    call_full(
        c,
        UI_STATE_POP,
        [
            sx(state.wrapping_add(OPTION_RESET_STATE_OFFSET)),
            1,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    Ok(())
}

// --- cFEPopupVideoCalibration destructor (0x001deb58). ----------------------------------------

/// `cFEPopupVideoCalibration::~cFEPopupVideoCalibration(this, flags)` (0x1deb58): install the
/// v-table at `+8` and call `UIState_dtor(this, flags)` with both whole incoming lanes.
pub fn cfe_popup_video_calibration_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    wr32(
        c,
        this.wrapping_add(OPTION_RESET_VTABLE_FIELD),
        VIDEO_CALIBRATION_VTABLE,
    );
    call_full(c, UI_STATE_DTOR, [this_full, flags_full, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- StdList_Clear (0x001db718). ---------------------------------------------------------------

/// `void StdList_Clear(list)` (0x1db718): delete every node after the sentinel at
/// `*(list + 4)` (reading `next` before each delete and re-reading the sentinel pointer after
/// it), then point the sentinel's `next` and `prev` at itself. A due event is delivered at the
/// loop head `0x1db740`.
pub fn std_list_clear(c: &mut Cpu, list_full: u64) -> R<()> {
    let list = list_full as u32;
    let head = rd32(c, list.wrapping_add(LIST_HEAD));
    let first = rd32(c, head);
    let head_after;
    if first != head {
        let mut node = first;
        loop {
            let next = rd32(c, node);
            call_full(c, DELETE_THIS, [sx(node), 0, 0, 0, 0, 0, 0, 0])?;
            let new_head = rd32(c, list.wrapping_add(LIST_HEAD));
            let more = next != new_head;
            node = next;
            if more {
                if event_due(c) {
                    deliver_event_here(c, CLEAR_LOOP_HEAD);
                }
                continue;
            }
            head_after = rd32(c, list.wrapping_add(LIST_HEAD));
            break;
        }
    } else {
        head_after = head;
    }
    wr32(c, head_after, head_after);
    let head_prev = rd32(c, list.wrapping_add(LIST_HEAD));
    wr32(c, head_prev.wrapping_add(SENTINEL_PREV), head_prev);
    Ok(())
}

// --- StdVector_InsertAux / StdVector_InsertAux_2 (0x001db778, 0x001db918). ---------------------

/// The shared `_M_insert_aux` body of the pointer vector (`mpStart`, `mpFinish`,
/// `mpEndOfStorage` at `+4`, `+8`, `+0xc`). With room behind the finish it shifts the tail up
/// by one and stores `*value` at `pos`; a full vector allocates a block of twice its element
/// count (one element when empty), copies both halves around the new element, frees the old
/// block (one-element block through `operator delete`, otherwise `EA_MemFree`) and installs the
/// three new pointers. The whole 64-bit `pos` and `value` lanes are forwarded where the old
/// body forwards them.
fn pointer_vector_insert_aux(
    c: &mut Cpu,
    vec_full: u64,
    pos_full: u64,
    val_ptr_full: u64,
) -> R<()> {
    let vec = vec_full as u32;
    let val_ptr = val_ptr_full as u32;
    let finish = rd32(c, vec.wrapping_add(VEC_FINISH));
    let end = rd32(c, vec.wrapping_add(VEC_END));
    if finish == end {
        let old_start_word = c.lw(vec.wrapping_add(VEC_START));
        let old_start = old_start_word as u32;
        let mut capacity: u32 = 1;
        let diff = sx(finish.wrapping_sub(old_start));
        let count = sx(((diff as u32) as i32 >> 2) as u32) as u32;
        let doubled = sx(count << 1) as u32;
        if count != 0 {
            capacity = doubled;
        }
        let not_one = capacity != 1;
        let size_bytes = sx(capacity << 2) as u32;
        let (new_block, new_bytes) = if not_one {
            let block = call_full(
                c,
                MEM_ALLOC_MANY,
                [sx(size_bytes), sx(ALLOC_NAME), ALLOC_FLAGS, 0, 0, 0, 0, 0],
            )?;
            (block, sx(size_bytes))
        } else {
            let block = call_full(
                c,
                MEM_ALLOC_ONE,
                [4, sx(ALLOC_NAME), ALLOC_FLAGS, 0, 0, 0, 0, 0],
            )?;
            (block, 4u64)
        };

        let head_start_word = c.lw(vec.wrapping_add(VEC_START));
        let head_start = head_start_word as u32;
        let head_diff = sx((pos_full as u32).wrapping_sub(head_start));
        let head_count = sx(((head_diff as u32) as i32 >> 2) as u32) as u32;
        let new_elem = sx((new_block as u32).wrapping_add(head_diff as u32));
        let head_bytes = sx(head_count << 2);
        call_full(
            c,
            MEMMOVE,
            [new_block, head_start_word, head_bytes, 0, 0, 0, 0, 0],
        )?;
        let new_elem_low = new_elem as u32;
        if new_elem_low != 0 {
            let value = c.lw(val_ptr) as u32;
            wr32(c, new_elem_low, value);
        }

        let old_finish_word = c.lw(vec.wrapping_add(VEC_FINISH));
        let tail_dst = sx(new_elem_low.wrapping_add(4));
        let tail_dst_low = tail_dst as u32;
        let tail_diff = sx((old_finish_word as u32).wrapping_sub(pos_full as u32));
        let new_finish = sx(tail_dst_low.wrapping_add(tail_diff as u32)) as u32;
        let tail_count = sx(((tail_diff as u32) as i32 >> 2) as u32) as u32;
        let tail_bytes = sx(tail_count << 2);
        call_full(c, MEMMOVE, [tail_dst, pos_full, tail_bytes, 0, 0, 0, 0, 0])?;

        let free_start_word = c.lw(vec.wrapping_add(VEC_START));
        let free_start = free_start_word as u32;
        let old_end_word = c.lw(vec.wrapping_add(VEC_END));
        let capacity_bytes = sx((old_end_word as u32).wrapping_sub(free_start));
        let no_old_block = free_start_word == 0;
        let capacity_count = sx(((capacity_bytes as u32) as i32 >> 2) as u32) as u32;
        let new_end = sx((new_block as u32).wrapping_add(new_bytes as u32)) as u32;
        if !no_old_block {
            if capacity_count == 1 {
                call_full(c, DELETE_THIS, [free_start_word, 0, 0, 0, 0, 0, 0, 0])?;
            } else {
                call_full(c, MEM_FREE_MANY, [free_start_word, 0, 0, 0, 0, 0, 0, 0])?;
            }
        }
        wr32(c, vec.wrapping_add(VEC_FINISH), new_finish);
        wr32(c, vec.wrapping_add(VEC_END), new_end);
        wr32(c, vec.wrapping_add(VEC_START), new_block as u32);
    } else {
        let finish_low = finish;
        let a0 = if finish_low == 0 {
            rd32(c, vec.wrapping_add(VEC_FINISH))
        } else {
            let last = rd32(c, finish_low.wrapping_sub(4));
            wr32(c, finish_low, last);
            rd32(c, vec.wrapping_add(VEC_FINISH))
        };
        let shifted = sx(a0.wrapping_sub(4));
        let new_finish_word = sx(a0.wrapping_add(4));
        let moved = sx((shifted as u32).wrapping_sub(pos_full as u32));
        wr32(c, vec.wrapping_add(VEC_FINISH), new_finish_word as u32);
        let moved_count = sx(((moved as u32) as i32 >> 2) as u32) as u32;
        let moved_bytes = sx(moved_count << 2);
        let value = c.lw(val_ptr) as u32;
        let dst = sx(a0.wrapping_sub(moved_bytes as u32));
        call_full(c, MEMMOVE, [dst, pos_full, moved_bytes, 0, 0, 0, 0, 0])?;
        wr32(c, pos_full as u32, value);
    }
    Ok(())
}

/// `StdVector_InsertAux(vec, pos, x)` (0x1db778): pointer-vector insert aux.
pub fn std_vector_insert_aux(
    c: &mut Cpu,
    vec_full: u64,
    pos_full: u64,
    val_ptr_full: u64,
) -> R<()> {
    pointer_vector_insert_aux(c, vec_full, pos_full, val_ptr_full)
}

/// `StdVector_InsertAux_2(vec, pos, x)` (0x1db918): the same pointer-vector insert aux for the
/// second vector type.
pub fn std_vector_insert_aux_2(
    c: &mut Cpu,
    vec_full: u64,
    pos_full: u64,
    val_ptr_full: u64,
) -> R<()> {
    pointer_vector_insert_aux(c, vec_full, pos_full, val_ptr_full)
}

// --- cFEPopupOptionReset_onWidgetMenu (0x001dea80). --------------------------------------------

/// `int cFEPopupOptionReset::onWidgetMenu(this, event, key)` (0x1dea80): keys below 7 and keys
/// of 10 or more return 0x101; keys 7..9 return 0x100. The key is compared as an unsigned
/// 64-bit value, so a negative key counts as large.
pub fn cfe_popup_option_reset_on_widget_menu(key_full: u64) -> u32 {
    if key_full < 10 {
        if key_full < 7 {
            0x101
        } else {
            0x100
        }
    } else {
        0x101
    }
}

// --- cFEPopupOptionReset_v23 (0x001deb50). ----------------------------------------------------

/// `cFEPopupOptionReset_v23` (0x001deb50): signed-byte load at `self + 0x48`.
pub fn c_fe_popup_option_reset_v23(c: &mut Cpu, this_full: u64) -> i32 {
    let this = this_full as u32;
    c.lb(this.wrapping_add(OPTION_RESET_ACTIVE)) as i32
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ui_screen_flags_ctor(c: &mut Cpu) {
    let v = ui_screen_flags_ctor(c, arg64(c, 0));
    c.g[V0][0] = v;
    ret(c);
}

fn a_module_base_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = module_base_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_lobby_menu_base_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_menu_base_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_fe_module_camera_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = fe_module_camera_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_c_private_message_dtor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_private_message_dtor_2(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_lobby_menu_message_page_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_menu_message_page_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_ui_screen_vt46d1a0_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_screen_vt46d1a0_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_ui_screen_vt46d1a0_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_screen_vt46d1a0_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_ui_input_mask_rebuild(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_input_mask_rebuild(c, arg64(c, 0) as u32, arg64(c, 1) as u32);
    done_void(c, ra, r);
}

fn a_ui_input_mask_set_bit(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_input_mask_set_bit(
        c,
        arg64(c, 0) as u32,
        arg64(c, 1) as u32,
        arg64(c, 2) as u32,
    );
    done_void(c, ra, r);
}

fn a_c_fe_popup_option_reset_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_fe_popup_option_reset_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_cfe_popup_option_reset_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cfe_popup_option_reset_init(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_cfe_popup_option_reset_on_widget_action(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cfe_popup_option_reset_on_widget_action(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_cfe_popup_video_calibration_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cfe_popup_video_calibration_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_std_list_clear(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = std_list_clear(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_std_vector_insert_aux(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = std_vector_insert_aux(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_std_vector_insert_aux_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = std_vector_insert_aux_2(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_cfe_popup_option_reset_on_widget_menu(c: &mut Cpu) {
    let v = cfe_popup_option_reset_on_widget_menu(arg64(c, 2));
    set_ret(c, v);
    ret(c);
}

fn a_c_fe_popup_option_reset_v23(c: &mut Cpu) {
    let v = c_fe_popup_option_reset_v23(c, arg64(c, 0));
    set_ret(c, v as u32);
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x001d_d580, a_ui_screen_flags_ctor, "UIScreenFlags_ctor"),
    (0x001d_c900, a_module_base_dtor, "ModuleBase_dtor"),
    (0x001d_c940, a_lobby_menu_base_dtor, "LobbyMenuBase_dtor"),
    (0x001d_cac0, a_fe_module_camera_dtor, "FEModuleCamera_dtor"),
    (
        0x001d_caf0,
        a_c_private_message_dtor_2,
        "cPrivateMessage_dtor_2",
    ),
    (
        0x001d_cd58,
        a_lobby_menu_message_page_dtor,
        "LobbyMenuMessagePage_dtor",
    ),
    (
        0x001d_d598,
        a_ui_screen_vt46d1a0_dtor,
        "UIScreenVt46d1a0_dtor",
    ),
    (
        0x001d_d5b8,
        a_ui_screen_vt46d1a0_ctor,
        "UIScreenVt46d1a0_ctor",
    ),
    (0x001d_d778, a_ui_input_mask_rebuild, "UIInputMask_Rebuild"),
    (0x001d_d800, a_ui_input_mask_set_bit, "UIInputMask_SetBit"),
    (
        0x001d_e9f8,
        a_c_fe_popup_option_reset_dtor,
        "cFEPopupOptionReset_dtor",
    ),
    (
        0x001d_ea20,
        a_cfe_popup_option_reset_init,
        "cFEPopupOptionReset_Init",
    ),
    (
        0x001d_eaa8,
        a_cfe_popup_option_reset_on_widget_action,
        "cFEPopupOptionReset_OnWidgetAction",
    ),
    (
        0x001d_eb58,
        a_cfe_popup_video_calibration_dtor,
        "cFEPopupVideoCalibration_dtor",
    ),
    (0x001d_b718, a_std_list_clear, "StdList_Clear"),
    (0x001d_b778, a_std_vector_insert_aux, "StdVector_InsertAux"),
    (
        0x001d_b918,
        a_std_vector_insert_aux_2,
        "StdVector_InsertAux_2",
    ),
    (
        0x001d_ea80,
        a_cfe_popup_option_reset_on_widget_menu,
        "cFEPopupOptionReset_onWidgetMenu",
    ),
    (
        0x001d_eb50,
        a_c_fe_popup_option_reset_v23,
        "cFEPopupOptionReset_v23",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, V0};

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row
    /// `all_in_one_main`).
    const GATE: u32 = DATA + 0x3300;
    const MAGIC: u32 = 0x5e24_0001;

    /// This module's private fixture range: `DATA + 0x70_0000 .. DATA + 0x74_0000`.
    const FIX: u32 = DATA + 0x70_0000;
    const RESULT: u32 = DATA + 0x73_ff00;
    const CELLS: u32 = FIX + 0x9000;
    const ALLOC_ANSWER: u32 = CELLS;
    const WIDGET_ANSWER: u32 = CELLS + 0x10;
    const MUTATE_CELL: u32 = CELLS + 0x20;

    const HASH1: u32 = 0x1111_1111;
    const HASH2: u32 = 0x2222_2222;
    const INIT_HASH: u32 = 0x3333_3333;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn ptr_hi(ptr: u32, high: u64) -> u64 {
        (high & 0xffff_ffff_0000_0000) | ptr as u64
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.bus.write32(GATE, MAGIC);
        r
    }

    // --- Gated fake callees. ------------------------------------------------------------------

    macro_rules! gated_fake {
        ($fake:ident, $target:expr, $shard:ident, $generated:ident) => {
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($fake), ssx3_ee::$shard::$generated);
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $target, ra);
            }
        };
    }

    gated_fake!(
        fake_ui_screen_flags,
        0x001d_d580,
        s04,
        f_001dd580__generated
    );
    gated_fake!(fake_delete, 0x0031_7e50, s10, f_00317e50__generated);
    gated_fake!(fake_bxstring, 0x0031_8260, s10, f_00318260__generated);
    gated_fake!(fake_menu_item_dtor, 0x002c_a280, s09, f_002ca280__generated);
    gated_fake!(fake_menu_page_dtor, 0x002c_aa80, s09, f_002caa80__generated);
    gated_fake!(fake_ui_screen_dtor, 0x0039_c558, s13, f_0039c558__generated);
    gated_fake!(fake_list_ctor, 0x0039_77e8, s13, f_003977e8__generated);
    gated_fake!(fake_ui_thing_ctor, 0x0039_fb30, s13, f_0039fb30__generated);
    gated_fake!(fake_get_pad_mask, 0x001a_1cd0, s03, f_001a1cd0__generated);
    gated_fake!(fake_set_pad_mask, 0x001a_1cb8, s03, f_001a1cb8__generated);
    gated_fake!(fake_ui_state_dtor, 0x0039_e390, s13, f_0039e390__generated);
    gated_fake!(fake_play_frame, 0x0039_c870, s13, f_0039c870__generated);
    gated_fake!(fake_pop_state, 0x0039_f190, s13, f_0039f190__generated);
    gated_fake!(fake_memmove, 0x0041_610c, s15, f_0041610c__generated);
    gated_fake!(fake_free_many, 0x0031_7e98, s10, f_00317e98__generated);

    fn fake_hash(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_hash), ssx3_ee::s10::f_00317670__generated);
        }
        let ra = c.g[RA][0] as u32;
        let a0 = c.g[A0][0] as u32;
        fakes::fake(c, GET_HASH, ra);
        if c.pc == ra {
            let answer = match a0 {
                OPTION_RESET_ON_HASH => HASH1,
                OPTION_RESET_OFF_HASH => HASH2,
                _ => INIT_HASH,
            };
            c.g[V0][0] = answer as u64;
            if a0 == OPTION_RESET_ON_HASH {
                let addr = c.bus.read32(MUTATE_CELL);
                if addr != 0 {
                    c.bus.write32(addr, HASH2);
                }
            }
        }
    }

    fn fake_add_screen(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_add_screen),
                ssx3_ee::s13::f_00397cc0__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, UI_ENGINE_ADD_SCREEN, ra);
        if c.pc == ra {
            c.g[V0][0] = c.bus.read64(WIDGET_ANSWER);
        }
    }

    fn fake_alloc_one(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_alloc_one),
                ssx3_ee::s10::f_00317d70__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, MEM_ALLOC_ONE, ra);
        if c.pc == ra {
            c.g[V0][0] = c.bus.read32(ALLOC_ANSWER) as u64;
        }
    }

    fn fake_alloc_many(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_alloc_many),
                ssx3_ee::s10::f_00317e30__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, MEM_ALLOC_MANY, ra);
        if c.pc == ra {
            c.g[V0][0] = c.bus.read32(ALLOC_ANSWER) as u64;
        }
    }

    fn arm() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s04::OVERRIDE_001DD580),
                fake_ui_screen_flags,
                prev_cell(fake_ui_screen_flags),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_delete,
                prev_cell(fake_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00318260),
                fake_bxstring,
                prev_cell(fake_bxstring),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CA280),
                fake_menu_item_dtor,
                prev_cell(fake_menu_item_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CAA80),
                fake_menu_page_dtor,
                prev_cell(fake_menu_page_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039C558),
                fake_ui_screen_dtor,
                prev_cell(fake_ui_screen_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003977E8),
                fake_list_ctor,
                prev_cell(fake_list_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FB30),
                fake_ui_thing_ctor,
                prev_cell(fake_ui_thing_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s03::OVERRIDE_001A1CD0),
                fake_get_pad_mask,
                prev_cell(fake_get_pad_mask),
            );
            hook(
                addr_of_mut!(ssx3_ee::s03::OVERRIDE_001A1CB8),
                fake_set_pad_mask,
                prev_cell(fake_set_pad_mask),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039E390),
                fake_ui_state_dtor,
                prev_cell(fake_ui_state_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317670),
                fake_hash,
                prev_cell(fake_hash),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00397CC0),
                fake_add_screen,
                prev_cell(fake_add_screen),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039C870),
                fake_play_frame,
                prev_cell(fake_play_frame),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039F190),
                fake_pop_state,
                prev_cell(fake_pop_state),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
                fake_alloc_one,
                prev_cell(fake_alloc_one),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_alloc_many,
                prev_cell(fake_alloc_many),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_0041610C),
                fake_memmove,
                prev_cell(fake_memmove),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
                fake_free_many,
                prev_cell(fake_free_many),
            );
        });
    }

    macro_rules! pair_u64 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                $oldf(c);
                let v = c.g[V0][0];
                put64(c, RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                put64(c, RESULT, v);
            }
        };
    }

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                $oldf(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    // --- UIScreenFlags_ctor. ------------------------------------------------------------------
    // Leaf, no branches: flag halfwords with bit 0/1 in every combination and random upper bits;
    // whole incoming pointer with random upper half, returned whole.

    pair_u64!(
        old_ui_screen_flags_ctor,
        new_ui_screen_flags_ctor,
        ssx3_ee::s04::f_001dd580__generated,
        a_ui_screen_flags_ctor
    );

    #[test]
    fn ui_screen_flags_ctor_boundary() {
        arm();
        fakes::boundary_mapped(
            old_ui_screen_flags_ctor,
            new_ui_screen_flags_ctor,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x001d_d580);
                let obj = FIX + 0x400;
                let flag = match seed % 4 {
                    0 => 0,
                    1 => 0xffff,
                    2 => r.next_u32() as u16,
                    _ => (r.next_u32() as u16) | 3,
                };
                put16(c, obj, flag);
                let high = high_bits(&mut r, seed);
                c.g[A0][0] = ptr_hi(obj, high);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- gcc v-table destructors. -------------------------------------------------------------
    // Branches: bit 0 of the whole flags word clear (no delete call) vs set (delete call with
    // whole this and the masked flag); both with high bits in flags and this.

    pair_void!(
        old_module_base_dtor,
        new_module_base_dtor,
        ssx3_ee::s04::f_001dc900__generated,
        a_module_base_dtor
    );

    pair_void!(
        old_lobby_menu_base_dtor,
        new_lobby_menu_base_dtor,
        ssx3_ee::s04::f_001dc940__generated,
        a_lobby_menu_base_dtor
    );

    pair_void!(
        old_fe_module_camera_dtor,
        new_fe_module_camera_dtor,
        ssx3_ee::s04::f_001dcac0__generated,
        a_fe_module_camera_dtor
    );

    fn dtor_fixture(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = prepare(c, seed, entry);
        let obj = FIX + 0x1000;
        fill(c, &mut r, obj, 0x200);
        let flags = match seed % 6 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 0xffff_fffe,
            4 => 0xffff_ffff,
            _ => r.next_u32() as u64,
        };
        c.g[A0][0] = ptr_hi(obj, high_bits(&mut r, seed));
        c.g[A1][0] = flags;
    }

    #[test]
    fn module_base_dtor_boundary() {
        arm();
        fakes::boundary(
            old_module_base_dtor,
            new_module_base_dtor,
            80,
            &|c, seed| dtor_fixture(c, seed, 0x001d_c900),
        );
    }

    #[test]
    fn lobby_menu_base_dtor_boundary() {
        arm();
        fakes::boundary(
            old_lobby_menu_base_dtor,
            new_lobby_menu_base_dtor,
            80,
            &|c, seed| dtor_fixture(c, seed, 0x001d_c940),
        );
    }

    #[test]
    fn fe_module_camera_dtor_boundary() {
        arm();
        fakes::boundary(
            old_fe_module_camera_dtor,
            new_fe_module_camera_dtor,
            80,
            &|c, seed| dtor_fixture(c, seed, 0x001d_cac0),
        );
    }

    // --- cPrivateMessage_dtor_2. --------------------------------------------------------------
    // Branches: flags bit 0 clear (three member calls only) vs set (three member calls plus
    // delete); whole incoming this with high bits on the third/delete calls and sign-extended
    // offsets on the first two.

    pair_void!(
        old_c_private_message_dtor_2,
        new_c_private_message_dtor_2,
        ssx3_ee::s04::f_001dcaf0__generated,
        a_c_private_message_dtor_2
    );

    #[test]
    fn c_private_message_dtor_2_boundary() {
        arm();
        fakes::boundary(
            old_c_private_message_dtor_2,
            new_c_private_message_dtor_2,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x001d_caf0);
                let obj = FIX + 0x1000;
                fill(c, &mut r, obj, 0x100);
                let flags = match seed % 5 {
                    0 => 0,
                    1 => 2,
                    2 => 1,
                    3 => 0xffff_ffff,
                    _ => r.next_u32() as u64,
                };
                c.g[A0][0] = ptr_hi(obj, high_bits(&mut r, seed));
                c.g[A1][0] = flags;
            },
        );
    }

    // --- LobbyMenuMessagePage_dtor. -----------------------------------------------------------
    // Straight line, no branches: item dtor with (this + 0x130, 2), then page dtor with the whole
    // incoming this and flags.

    pair_void!(
        old_lobby_menu_message_page_dtor,
        new_lobby_menu_message_page_dtor,
        ssx3_ee::s04::f_001dcd58__generated,
        a_lobby_menu_message_page_dtor
    );

    #[test]
    fn lobby_menu_message_page_dtor_boundary() {
        arm();
        fakes::boundary(
            old_lobby_menu_message_page_dtor,
            new_lobby_menu_message_page_dtor,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x001d_cd58);
                let obj = FIX + 0x1000;
                fill(c, &mut r, obj, 0x200);
                c.g[A0][0] = ptr_hi(obj, high_bits(&mut r, seed));
                c.g[A1][0] = full64(&mut r);
            },
        );
    }

    // --- UIScreenVt46d1a0 dtor. ---------------------------------------------------------------
    // Straight line, no branches: forward whole this and flags to the base screen dtor.

    pair_void!(
        old_ui_screen_vt46d1a0_dtor,
        new_ui_screen_vt46d1a0_dtor,
        ssx3_ee::s04::f_001dd598__generated,
        a_ui_screen_vt46d1a0_dtor
    );

    #[test]
    fn ui_screen_vt46d1a0_dtor_boundary() {
        arm();
        fakes::boundary(
            old_ui_screen_vt46d1a0_dtor,
            new_ui_screen_vt46d1a0_dtor,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x001d_d598);
                let obj = FIX + 0x1000;
                fill(c, &mut r, obj, 0x100);
                c.g[A0][0] = ptr_hi(obj, high_bits(&mut r, seed));
                c.g[A1][0] = full64(&mut r);
            },
        );
    }

    // --- UIScreenVt46d1a0 ctor. ---------------------------------------------------------------
    // Straight line, no branches: all stores, four calls, and the whole incoming self returned.

    pair_u64!(
        old_ui_screen_vt46d1a0_ctor,
        new_ui_screen_vt46d1a0_ctor,
        ssx3_ee::s04::f_001dd5b8__generated,
        a_ui_screen_vt46d1a0_ctor
    );

    #[test]
    fn ui_screen_vt46d1a0_ctor_boundary() {
        arm();
        fakes::boundary(
            old_ui_screen_vt46d1a0_ctor,
            new_ui_screen_vt46d1a0_ctor,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x001d_d5b8);
                let obj = FIX + 0x1000;
                fill(c, &mut r, obj, 0x100);
                c.g[A0][0] = ptr_hi(obj, high_bits(&mut r, seed));
            },
        );
    }

    // --- UIInputMask_Rebuild. ----------------------------------------------------------------
    // Branches: signed count byte <= 0 (skip loop: 0, -1, -128) vs positive (1..127 iterations,
    // including 1 where the event back edge is not reached); event due at the loop back edge
    // for multi-iteration counts. Stores the AND of the complemented pad masks at mask+0x15.

    pair_void!(
        old_ui_input_mask_rebuild,
        new_ui_input_mask_rebuild,
        ssx3_ee::s04::f_001dd778__generated,
        a_ui_input_mask_rebuild
    );

    #[test]
    fn ui_input_mask_rebuild_boundary() {
        arm();
        fakes::boundary(
            old_ui_input_mask_rebuild,
            new_ui_input_mask_rebuild,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x001d_d778);
                let mask = FIX + 0x1000;
                let parent = FIX + 0x2000;
                let engine = FIX + 0x3000;
                fill(c, &mut r, mask, 0x40);
                put32(c, mask + INPUT_MASK_ENGINE_PTR, parent);
                put32(c, parent, engine);
                let count = match seed % 8 {
                    0 => 0u32,
                    1 => 0xff,
                    2 => 0x80,
                    3 => 1,
                    4 => 2,
                    5 => 3,
                    6 => 4,
                    _ => 0x7f,
                };
                let high = (r.next_u32() as u64) << 32;
                c.g[A0][0] = ptr_hi(mask, high_bits(&mut r, seed));
                c.g[A1][0] = high | count as u64;
                c.next_event = 0;
            },
        );
    }

    // --- UIInputMask_SetBit. -----------------------------------------------------------------
    // Leaf with one call, no branches: signed-byte player and controller (including negative and
    // out-of-range controllers whose five-bit shift index wraps), engine through two loads.

    pair_void!(
        old_ui_input_mask_set_bit,
        new_ui_input_mask_set_bit,
        ssx3_ee::s04::f_001dd800__generated,
        a_ui_input_mask_set_bit
    );

    #[test]
    fn ui_input_mask_set_bit_boundary() {
        arm();
        fakes::boundary(
            old_ui_input_mask_set_bit,
            new_ui_input_mask_set_bit,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x001d_d800);
                let mask = FIX + 0x1000;
                let parent = FIX + 0x2000;
                let engine = FIX + 0x3000;
                fill(c, &mut r, mask, 0x40);
                put32(c, mask + INPUT_MASK_ENGINE_PTR, parent);
                put32(c, parent, engine);
                let player = [0u32, 1, 3, 0x7f, 0x80, 0xff][(seed % 6) as usize];
                let controller =
                    [0u32, 1, 7, 8, 15, 31, 32, 33, 0x80, 0xff][((seed / 6) % 10) as usize];
                let high = (r.next_u32() as u64) << 32;
                c.g[A0][0] = ptr_hi(mask, high_bits(&mut r, seed));
                c.g[A1][0] = high | player as u64;
                c.g[A2][0] = high | controller as u64;
            },
        );
    }

    // --- cFEPopupOptionReset dtor and video calibration dtor. --------------------------------
    // Straight line, no branches: install the v-table at +8 and forward whole this and flags to
    // the base dtor.

    pair_void!(
        old_c_fe_popup_option_reset_dtor,
        new_c_fe_popup_option_reset_dtor,
        ssx3_ee::s04::f_001de9f8__generated,
        a_c_fe_popup_option_reset_dtor
    );

    pair_void!(
        old_cfe_popup_video_calibration_dtor,
        new_cfe_popup_video_calibration_dtor,
        ssx3_ee::s04::f_001deb58__generated,
        a_cfe_popup_video_calibration_dtor
    );

    fn option_dtor_fixture(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = prepare(c, seed, entry);
        let obj = FIX + 0x1000;
        fill(c, &mut r, obj, 0x100);
        c.g[A0][0] = ptr_hi(obj, high_bits(&mut r, seed));
        c.g[A1][0] = full64(&mut r);
    }

    #[test]
    fn c_fe_popup_option_reset_dtor_boundary() {
        arm();
        fakes::boundary(
            old_c_fe_popup_option_reset_dtor,
            new_c_fe_popup_option_reset_dtor,
            64,
            &|c, seed| option_dtor_fixture(c, seed, 0x001d_e9f8),
        );
    }

    #[test]
    fn cfe_popup_video_calibration_dtor_boundary() {
        arm();
        fakes::boundary(
            old_cfe_popup_video_calibration_dtor,
            new_cfe_popup_video_calibration_dtor,
            64,
            &|c, seed| option_dtor_fixture(c, seed, 0x001d_eb58),
        );
    }

    // --- cFEPopupOptionReset_Init. -----------------------------------------------------------
    // Branches: widget zero (no play-frame call) vs nonzero (play-frame call), including a
    // high-word-only nonzero widget so the whole-word test and whole forwarded argument matter;
    // owner field at +0x10 including a sign-extended word.

    pair_void!(
        old_cfe_popup_option_reset_init,
        new_cfe_popup_option_reset_init,
        ssx3_ee::s04::f_001dea20__generated,
        a_cfe_popup_option_reset_init
    );

    #[test]
    fn cfe_popup_option_reset_init_boundary() {
        arm();
        fakes::boundary(
            old_cfe_popup_option_reset_init,
            new_cfe_popup_option_reset_init,
            90,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x001d_ea20);
                let obj = FIX + 0x1000;
                fill(c, &mut r, obj, 0x100);
                let owner = match seed % 4 {
                    0 => 0x8000_0000u32,
                    1 => FIX + 0x2000,
                    _ => r.next_u32(),
                };
                put32(c, obj + OPTION_RESET_OWNER, owner);
                let widget = match seed % 4 {
                    0 => 0u64,
                    1 => ptr_hi(FIX + 0x3000, 0),
                    2 => 0x0000_0001_0000_0000,
                    _ => 0xffff_ffff_0000_0000 | 0x40,
                };
                put64(c, WIDGET_ANSWER, widget);
                put32(c, MUTATE_CELL, 0);
                c.g[A0][0] = ptr_hi(obj, high_bits(&mut r, seed));
            },
        );
    }

    // --- cFEPopupOptionReset_OnWidgetAction. -------------------------------------------------
    // Branches: null widget; whole non-5 event (plain and high-word 5); first hash match with
    // flag 1; first mismatch then second hash match (stored HASH2) with flag 0; first mismatch
    // with the stored word rewritten by the first hash callee and reloaded before the second
    // compare; mismatch of both hashes.

    pair_void!(
        old_cfe_popup_option_reset_on_widget_action,
        new_cfe_popup_option_reset_on_widget_action,
        ssx3_ee::s04::f_001deaa8__generated,
        a_cfe_popup_option_reset_on_widget_action
    );

    #[test]
    fn cfe_popup_option_reset_on_widget_action_boundary() {
        arm();
        fakes::boundary(
            old_cfe_popup_option_reset_on_widget_action,
            new_cfe_popup_option_reset_on_widget_action,
            160,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x001d_eaa8);
                let obj = FIX + 0x1000;
                let widget = FIX + 0x2000;
                fill(c, &mut r, obj, 0x100);
                fill(c, &mut r, widget, 0x40);
                let state = match seed % 3 {
                    0 => 0x8000_0000u32,
                    1 => FIX + 0x3000,
                    _ => r.next_u32(),
                };
                put32(c, obj + OPTION_RESET_OWNER, state);
                let case = seed % 8;
                let (widget_full, event_full, stored, mutate) = match case {
                    0 => (0u64, 5u64, HASH1, 0u32),
                    1 => (ptr_hi(widget, high_bits(&mut r, seed)), 4, HASH1, 0),
                    2 => (
                        ptr_hi(widget, high_bits(&mut r, seed)),
                        (1u64 << 32) | 5,
                        HASH1,
                        0,
                    ),
                    3 => (ptr_hi(widget, high_bits(&mut r, seed)), 5, HASH1, 0),
                    4 => (ptr_hi(widget, high_bits(&mut r, seed)), 5, HASH2, 0),
                    5 => (
                        ptr_hi(widget, high_bits(&mut r, seed)),
                        5,
                        0x3333_3333,
                        widget + WIDGET_ID,
                    ),
                    6 => (ptr_hi(widget, high_bits(&mut r, seed)), 5, 0x3333_3333, 0),
                    _ => (
                        ptr_hi(widget, high_bits(&mut r, seed)),
                        5,
                        if seed % 2 == 0 { HASH1 } else { HASH2 },
                        0,
                    ),
                };
                put32(c, widget + WIDGET_ID, stored);
                put32(c, MUTATE_CELL, mutate);
                c.g[A0][0] = ptr_hi(obj, high_bits(&mut r, seed));
                c.g[A1][0] = widget_full;
                c.g[A2][0] = event_full;
            },
        );
    }

    // --- StdList_Clear. ----------------------------------------------------------------------
    // Branches: empty sentinel (no deletes), one node (no back-edge event), two or three nodes,
    // and a due event delivered at the loop back edge between deletes; final sentinel next/prev
    // set to itself.

    pair_void!(
        old_std_list_clear,
        new_std_list_clear,
        ssx3_ee::s04::f_001db718__generated,
        a_std_list_clear
    );

    #[test]
    fn std_list_clear_boundary() {
        arm();
        fakes::boundary(old_std_list_clear, new_std_list_clear, 120, &|c, seed| {
            let mut r = prepare(c, seed, 0x001d_b718);
            let list = FIX + 0x1000;
            let head = FIX + 0x2000;
            let nodes = FIX + 0x2100;
            fill(c, &mut r, list, 0x40);
            fill(c, &mut r, head, 0x40);
            fill(c, &mut r, nodes, 0x200);
            put32(c, list + LIST_HEAD, head);
            let count = seed % 4;
            let mut prev = head;
            for i in 0..count {
                let node = nodes + 0x40 * i;
                put32(c, prev, node);
                prev = node;
            }
            put32(c, prev, head);
            c.g[A0][0] = ptr_hi(list, high_bits(&mut r, seed));
            c.next_event = 0;
        });
    }

    // --- StdVector_InsertAux / _2. -----------------------------------------------------------
    // Branches (both copies): room with nonempty finish vs finish zero; room read of *value after
    // the finish store (value pointer aliases vec+8); full empty (one-element allocation); full
    // one and three elements (grown allocation with free-one and free-many); grown element
    // destination zero (skip *value store); whole 64-bit pos/value lanes with high bits.

    pair_void!(
        old_std_vector_insert_aux,
        new_std_vector_insert_aux,
        ssx3_ee::s04::f_001db778__generated,
        a_std_vector_insert_aux
    );

    pair_void!(
        old_std_vector_insert_aux_2,
        new_std_vector_insert_aux_2,
        ssx3_ee::s04::f_001db918__generated,
        a_std_vector_insert_aux_2
    );

    fn vector_setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = prepare(c, seed, entry);
        let vec = FIX + 0x1000;
        let data = FIX + 0x2000;
        let value = FIX + 0x3000;
        let new_block = FIX + 0x20000;
        fill(c, &mut r, vec, 0x10);
        fill(c, &mut r, data, 0x100);
        put32(c, value, r.next_u32());
        let shape = seed % 8;
        let (start, finish, end, pos, alloc) = match shape {
            0 => {
                let k = 1 + r.next_u32() % 3;
                let start = data;
                let finish = data + 4 * k;
                let end = data + 4 * (k + 2);
                let pos = if seed % 2 == 0 {
                    start
                } else {
                    start + 4 * ((seed / 8) % k)
                };
                (start, finish, end, pos, new_block)
            }
            1 => (0, 0, data + 0x100, data + 0x80, new_block),
            2 => (0, 0, 0, 0, new_block),
            3 => {
                let start = data;
                let finish = data + 4;
                let end = data + 4;
                let pos = if seed % 2 == 0 { start } else { finish };
                (start, finish, end, pos, new_block)
            }
            4 => {
                let start = data;
                let finish = data + 12;
                let end = data + 12;
                let pos = start + 4 * ((seed / 8) % 4);
                (start, finish, end, pos, new_block)
            }
            5 => {
                let start = data;
                let finish = data + 4;
                let end = data + 4;
                (start, finish, end, start, 0)
            }
            6 => {
                let start = data;
                let finish = data + 4;
                let end = data + 8;
                (start, finish, end, finish, new_block)
            }
            _ => {
                let start = data;
                let finish = data + 8;
                let end = data + 12;
                (start, finish, end, data + 4, new_block)
            }
        };
        put32(c, vec + VEC_START, start);
        put32(c, vec + VEC_FINISH, finish);
        put32(c, vec + VEC_END, end);
        put32(c, ALLOC_ANSWER, alloc);
        let value_ptr = if shape == 6 { vec + VEC_FINISH } else { value };
        c.g[A0][0] = ptr_hi(vec, high_bits(&mut r, seed));
        c.g[A1][0] = ptr_hi(pos, high_bits(&mut r, seed / 2));
        c.g[A2][0] = ptr_hi(value_ptr, high_bits(&mut r, seed / 3));
    }

    #[test]
    fn std_vector_insert_aux_boundary() {
        arm();
        fakes::boundary(
            old_std_vector_insert_aux,
            new_std_vector_insert_aux,
            160,
            &|c, seed| vector_setup(c, seed, 0x001d_b778),
        );
    }

    #[test]
    fn std_vector_insert_aux_2_boundary() {
        arm();
        fakes::boundary(
            old_std_vector_insert_aux_2,
            new_std_vector_insert_aux_2,
            160,
            &|c, seed| vector_setup(c, seed, 0x001d_b918),
        );
    }

    // --- cFEPopupOptionReset_onWidgetMenu. ---------------------------------------------------
    // Leaf, no branches: keys below 7, 7..9, 10 and up, negative (unsigned large), and a
    // high-word key whose low word is small.

    pair_u64!(
        old_cfe_popup_option_reset_on_widget_menu,
        new_cfe_popup_option_reset_on_widget_menu,
        ssx3_ee::s04::f_001dea80__generated,
        a_cfe_popup_option_reset_on_widget_menu
    );

    #[test]
    fn cfe_popup_option_reset_on_widget_menu_boundary() {
        arm();
        fakes::boundary_mapped(
            old_cfe_popup_option_reset_on_widget_menu,
            new_cfe_popup_option_reset_on_widget_menu,
            90,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x001d_ea80);
                c.g[A2][0] = match seed % 9 {
                    0 => 0,
                    1 => 6,
                    2 => 7,
                    3 => 8,
                    4 => 9,
                    5 => 10,
                    6 => u64::MAX,
                    7 => (1u64 << 40) | 3,
                    _ => full64(&mut r),
                };
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cFEPopupOptionReset_v23. ------------------------------------------------------------
    // Leaf, no branches: signed-byte loads covering 0, positive, negative (0x80, 0xff) values,
    // with high bits on the incoming pointer; whole sign-extended result compared.

    pair_u64!(
        old_c_fe_popup_option_reset_v23,
        new_c_fe_popup_option_reset_v23,
        ssx3_ee::s04::f_001deb50__generated,
        a_c_fe_popup_option_reset_v23
    );

    #[test]
    fn c_fe_popup_option_reset_v23_boundary() {
        arm();
        fakes::boundary_mapped(
            old_c_fe_popup_option_reset_v23,
            new_c_fe_popup_option_reset_v23,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x001d_eb50);
                let obj = FIX + 0x400;
                fill(c, &mut r, obj, 0x40);
                let byte = match seed % 6 {
                    0 => 0u8,
                    1 => 1,
                    2 => 0x7f,
                    3 => 0x80,
                    4 => 0xff,
                    _ => r.next_u32() as u8,
                };
                c.bus.write8(obj + OPTION_RESET_ACTIVE, byte);
                c.g[A0][0] = ptr_hi(obj, high_bits(&mut r, seed));
            },
            fakes::kernel_map,
            &[],
        );
    }
}
