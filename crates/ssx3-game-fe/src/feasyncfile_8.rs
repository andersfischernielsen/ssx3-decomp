//! Account-memory, account-creation (step 1), SSX-world and quick-message online states, and the
//! lobby error-text lookup.
//!
//! Each function is typed Rust over the live guest layouts that register-level code still reads.
//! Calls into code that is not typed yet go through the call table by address, with every
//! argument the old body put in a register; locals are Rust values. Text a body formats or cuts
//! is an owned Rust value; a buffer lent to one register-level callee (or a virtual slot that
//! reports a rectangle) is the only guest scratch. The entries of `TYPED` are installed; the
//! rest of the test-only `CANDIDATES` wait for their owned-result cores (see the report).
//!
//! `cFEStateNetQuickMessages_RefreshMessage` (0x1c2468) and `LobbyMan_GetErrorString` (0x260e50)
//! keep their `cBXString` temporaries as owned text values (`ssx3_game_bx::bxstring`'s `*_value`
//! cores, the owned printf for the formatted texts): nothing register-level writes their scratch.

use crate::abi;
use crate::call::{Flow, Unwound};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::A0;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::RA;
use ssx3_ee_rt::cpu::reg::{GP, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::font::{read_font, with_font};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;
use ssx3_game_bx::bxstring::{
    bx_string_alloc_buffer_value, bx_string_append_cstr_value, bx_string_ctor_cstr_value,
    bx_string_dtor_value,
};
use ssx3_game_sys::printf::{Arg, sprintf_guest_format};
use ssx3_game_sys::wprintf::{OwnedFault, WArg, ustr_sprintf_ascii_checked, ustr_sprintf_checked};

/// No function of this unit is installed yet.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x001b_6ed0,
        account_mem_ctor_a,
        "cFEStateNetAccountMem_ctor",
    ),
    (
        0x001b_7030,
        account_mem_dtor_a,
        "cFEStateNetAccountMem_dtor",
    ),
    (
        0x001b_7088,
        account_mem_init_a,
        "cFEStateNetAccountMem_Init",
    ),
    (
        0x001b_70a8,
        account_mem_clear_account_strings_a,
        "cFEStateNetAccountMem_ClearAccountStrings",
    ),
    (
        0x001b_7650,
        account_mem_show_popup_a,
        "cFEStateNetAccountMem_ShowPopup",
    ),
    (
        0x001b_7778,
        account_mem_store_account_strings_a,
        "cFEStateNetAccountMem_StoreAccountStrings",
    ),
    (
        0x001b_77a8,
        account_mem_update_state_01_a,
        "cFEStateNetAccountMem_UpdateState01",
    ),
    (
        0x001b_77c8,
        account_mem_update_state_02_a,
        "cFEStateNetAccountMem_UpdateState02",
    ),
    (
        0x001b_7820,
        account_mem_update_state_06_a,
        "cFEStateNetAccountMem_UpdateState06",
    ),
    (
        0x001b_78f0,
        account_mem_update_state_08_a,
        "cFEStateNetAccountMem_UpdateState08",
    ),
    (
        0x001b_7938,
        account_mem_update_state_0c_a,
        "cFEStateNetAccountMem_UpdateState0C",
    ),
    (
        0x001b_7a08,
        account_mem_update_state_0e_a,
        "cFEStateNetAccountMem_UpdateState0E",
    ),
    (
        0x001b_7a50,
        account_mem_update_state_10_a,
        "cFEStateNetAccountMem_UpdateState10",
    ),
    (
        0x001b_7a98,
        account_mem_update_state_14_a,
        "cFEStateNetAccountMem_UpdateState14",
    ),
    (
        0x001b_7bc0,
        account_mem_update_state_16_a,
        "cFEStateNetAccountMem_UpdateState16",
    ),
    (
        0x001b_7c28,
        account_mem_update_state_1a_a,
        "cFEStateNetAccountMem_UpdateState1A",
    ),
    (
        0x001b_7c70,
        account_mem_update_state_1b_a,
        "cFEStateNetAccountMem_UpdateState1B",
    ),
    (
        0x001b_84d8,
        account_mem_on_child_event_a,
        "cFEStateNetAccountMem_OnChildEvent",
    ),
    (0x001b_8860, account_mem_v24_a, "cFEStateNetAccountMem_v24"),
    (
        0x001b_8890,
        account_mem_popup_id_to_state_a,
        "cFEStateNetAccountMem_PopupIdToState",
    ),
    (0x001b_88f0, step1_ctor_a, "cFEStateCreateStep1_ctor"),
    (0x001b_8960, step1_init_a, "cFEStateCreateStep1_Init"),
    (0x001b_89e8, step1_update_a, "cFEStateCreateStep1_Update"),
    (
        0x001b_8a08,
        step1_transition_in_a,
        "cFEStateCreateStep1_TransitionIn",
    ),
    (
        0x001b_8c38,
        step1_on_widget_action_a,
        "cFEStateCreateStep1_OnWidgetAction",
    ),
    (
        0x001b_9088,
        step1_fill_help_popup_a,
        "cFEStateCreateStep1_v25",
    ),
    (
        0x001b_91c8,
        step1_on_save_account_answer_a,
        "cFEStateCreateStep1_OnSaveAccountAnswer",
    ),
    (
        0x001b_92c8,
        step1_on_edit_done_popup_event_a,
        "cFEStateCreateStep1_OnEditDonePopupEvent",
    ),
    (
        0x001b_9428,
        step1_on_child_event_a,
        "cFEStateCreateStep1_OnChildEvent",
    ),
    (0x001b_9488, step1_on_net_event_a, "cFEStateCreateStep1_v31"),
    (
        0x001b_9558,
        step1_all_fields_filled_a,
        "cFEStateCreateStep1_AllFieldsFilled",
    ),
    (
        0x001b_95c0,
        step1_set_account_name_text_a,
        "cFEStateCreateStep1_SetAccountNameText",
    ),
    (
        0x001b_9610,
        step1_set_password_text_a,
        "cFEStateCreateStep1_SetPasswordText",
    ),
    (
        0x001b_9678,
        step1_set_confirm_password_text_a,
        "cFEStateCreateStep1_SetConfirmPasswordText",
    ),
    (
        0x001b_96e0,
        step1_set_email_text_a,
        "cFEStateCreateStep1_SetEmailText",
    ),
    (
        0x001b_9740,
        step1_set_inform_selection_a,
        "cFEStateCreateStep1_SetInformSelection",
    ),
    (
        0x001b_97b0,
        step1_set_share_info_selection_a,
        "cFEStateCreateStep1_SetShareInfoSelection",
    ),
    (
        0x001b_9820,
        step1_on_keyboard_done_a,
        "cFEStateCreateStep1_OnKeyboardDone",
    ),
    (
        0x001b_9cd8,
        step1_is_email_format_valid_a,
        "cFEStateCreateStep1_IsEmailFormatValid",
    ),
    (
        0x001b_9f68,
        step1_char_in_range_a,
        "cFEStateCreateStep1_CharInRange",
    ),
    (
        0x001b_a110,
        step1_validate_fields_a,
        "cFEStateCreateStep1_ValidateFields",
    ),
    (
        0x001b_a178,
        step1_backup_account_info_a,
        "cFEStateCreateStep1_BackupAccountInfo",
    ),
    (
        0x001b_a218,
        step1_restore_account_info_a,
        "cFEStateCreateStep1_RestoreAccountInfo",
    ),
    (
        0x001b_a280,
        step1_submit_edits_a,
        "cFEStateCreateStep1_SubmitEdits",
    ),
    (
        0x001b_a358,
        step1_detect_changes_a,
        "cFEStateCreateStep1_DetectChanges",
    ),
    (0x001c_1c50, ssx_world_ctor_a, "cFEStateNetSSXWorld_ctor"),
    (0x001c_1c90, ssx_world_init_a, "cFEStateNetSSXWorld_Init"),
    (
        0x001c_1d10,
        ssx_world_update_a,
        "cFEStateNetSSXWorld_Update",
    ),
    (
        0x001c_1d30,
        ssx_world_fill_help_popup_a,
        "cFEStateNetSSXWorld_v25",
    ),
    (
        0x001c_1e08,
        ssx_world_on_widget_created_a,
        "cFEStateNetSSXWorld_OnWidgetCreated",
    ),
    (
        0x001c_1ea8,
        ssx_world_on_widget_action_a,
        "cFEStateNetSSXWorld_OnWidgetAction",
    ),
    (
        0x001c_20f8,
        quick_messages_ctor_a,
        "cFEStateNetQuickMessages_ctor",
    ),
    (
        0x001c_2138,
        quick_messages_init_a,
        "cFEStateNetQuickMessages_Init",
    ),
    (
        0x001c_21a0,
        quick_messages_update_a,
        "cFEStateNetQuickMessages_Update",
    ),
    (
        0x001c_21c0,
        quick_messages_fill_help_popup_a,
        "cFEStateNetQuickMessages_v25",
    ),
    (
        0x001c_2418,
        quick_messages_refresh_all_a,
        "cFEStateNetQuickMessages_RefreshAll",
    ),
    (
        0x001c_2a18,
        quick_messages_store_edited_message_a,
        "cFEStateNetQuickMessages_StoreEditedMessage",
    ),
    (
        0x001c_2b48,
        quick_messages_on_child_event_a,
        "cFEStateNetQuickMessages_OnChildEvent",
    ),
    (
        0x001c_2ba8,
        quick_messages_on_reset_popup_event_a,
        "cFEStateNetQuickMessages_OnResetPopupEvent",
    ),
    (
        0x001c_2c50,
        quick_messages_on_save_popup_event_a,
        "cFEStateNetQuickMessages_OnSavePopupEvent",
    ),
    (0x001d_e908, account_mem_v29_a, "cFEStateNetAccountMem_v29"),
    (0x001d_e910, account_mem_v32_a, "cFEStateNetAccountMem_v32"),
    (
        0x001c2298,
        quick_messages_on_widget_created_a,
        "cFEStateNetQuickMessages_OnWidgetCreated",
    ),
    (
        0x001b70d0,
        account_mem_set_state_a,
        "cFEStateNetAccountMem_SetState",
    ),
    (
        0x001b7e40,
        account_mem_show_error_popup_a,
        "cFEStateNetAccountMem_ShowErrorPopup",
    ),
    (
        0x001b8238,
        account_mem_format_not_detected_text_a,
        "cFEStateNetAccountMem_FormatNotDetectedText",
    ),
    (
        0x001b83c0,
        account_mem_format_failed_text_a,
        "cFEStateNetAccountMem_FormatFailedText",
    ),
    (
        0x001b_7cb8,
        account_mem_update_a,
        "cFEStateNetAccountMem_Update",
    ),
    (
        0x001b_8aa0,
        step1_on_widget_created_a,
        "cFEStateCreateStep1_OnWidgetCreated",
    ),
    (
        0x001b_9b18,
        step1_validate_email_a,
        "cFEStateCreateStep1_ValidateEmail",
    ),
    (
        0x001b_9d68,
        step1_validate_account_name_a,
        "cFEStateCreateStep1_ValidateAccountName",
    ),
    (
        0x001b_9fa0,
        step1_validate_password_a,
        "cFEStateCreateStep1_ValidatePassword",
    ),
    (
        0x001c_23c0,
        quick_messages_transition_in_a,
        "cFEStateNetQuickMessages_TransitionIn",
    ),
    (
        0x001b_9950,
        step1_set_truncated_text_a,
        "cFEStateCreateStep1_SetTruncatedText",
    ),
    (
        0x001c_2578,
        quick_messages_set_text_ellipsized_a,
        "cFEStateNetQuickMessages_SetTextEllipsized",
    ),
    (
        0x001c_2740,
        quick_messages_on_widget_action_a,
        "cFEStateNetQuickMessages_OnWidgetAction",
    ),
    (
        0x001c_2468,
        quick_messages_refresh_message_a,
        "cFEStateNetQuickMessages_RefreshMessage",
    ),
    (
        0x0026_0e50,
        lobby_man_get_error_string_a,
        "LobbyMan_GetErrorString",
    ),
];

// ---------------------------------------------------------------- shared plumbing

/// `gp` offsets of the singletons the states reach.
pub const APP_GP: i32 = -0x848;
pub const LOGIN_MAN_GP: i32 = 0x2e0;

/// The application object's localization manager (a virtual interface).
pub const APP_LOCALE: u32 = 0x8c;

fn at(base: u64, field: u32) -> u32 {
    (base as u32).wrapping_add(field)
}

fn global(c: &Cpu, offset: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(offset as u32)
}

/// `lw`: a sign-extended 32-bit field.
fn rd(c: &mut Cpu, base: u64, field: u32) -> u64 {
    c.lw(at(base, field))
}

/// `sw`: the low word of `value`.
fn wr(c: &mut Cpu, base: u64, field: u32, value: u64) {
    c.sw(at(base, field), value);
}

/// `lw a0, 736(gp)`: the shared login manager.
fn login_man(c: &mut Cpu) -> u64 {
    c.lw(global(c, LOGIN_MAN_GP))
}

/// `lw v0, -2120(gp)`: the application object.
fn app(c: &mut Cpu) -> u64 {
    c.lw(global(c, APP_GP))
}

/// A call into code that is still register-level: whole-register arguments in a0..a3 then
/// t0..t3 (a0..a3 not given are zeroed, t0..t3 not given stay as they are), the whole `v0` back.
fn call(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    Ok(icall(c, target, &Args::whole_zeroed(arguments, 4))?.v0)
}

/// [`call`] for callees whose answer the caller drops.
fn call0(c: &mut Cpu, target: u32, arguments: &[u64]) -> Flow {
    call(c, target, arguments)?;
    Ok(())
}

/// The localized text for `key` (the address of a name string): the localization manager's
/// slot-4 method (`{delta, fn}` at vtable +32/+36) with the hash of the key. The manager and its
/// table are read before the hash call and the method after it, as the old body did.
fn localize(c: &mut Cpu, application: u64, key: u32) -> Result<u64, Unwound> {
    let manager = rd(c, application, APP_LOCALE);
    let table = rd(c, manager, 4) as u32;
    let delta = c.lh(table.wrapping_add(32));
    let hash = call(c, STR_HASH, &[key as u64])?;
    let receiver = sx(at(manager, delta as u32));
    let method = c.lw(table.wrapping_add(36)) as u32;
    call(c, method, &[receiver, hash])
}

/// The `char*` format of the slot-number text (`"%d"`).
const SLOT_FORMAT: u32 = 0x004a_12c0;
/// `"message%02d"` (`D_00465BB0`): the name of a quick message's widget.
const MESSAGE_NAME_FORMAT: u32 = 0x0046_5bb0;

/// The UTF-16 units of the guest string at `at`, up to its NUL.
fn units_at(c: &mut Cpu, at: u32) -> Vec<u16> {
    let mut units = Vec::new();
    loop {
        let unit = c.lhu(at.wrapping_add(2 * units.len() as u32)) as u16;
        if unit == 0 || units.len() >= 0x4000 {
            return units;
        }
        units.push(unit);
    }
}

/// An old-code fault of the owned formatter: halt with its message.
fn format_fault<T>(c: &mut Cpu, pc: u32, fault: OwnedFault) -> Result<T, Unwound> {
    c.fatal(pc, &format!("UStr_Sprintf: {fault:?}"));
    Err(Unwound)
}

/// `UStr_SprintfAsciiFmt(buffer, "%d", 1)` on a private stack buffer: the slot-number text as an
/// owned value.
fn slot_text(c: &mut Cpu, pc: u32) -> Result<Vec<u16>, Unwound> {
    let mut format = Vec::new();
    loop {
        let byte = c.lb(SLOT_FORMAT + format.len() as u32) as u8;
        if byte == 0 || format.len() >= 0x400 {
            break;
        }
        format.push(byte);
    }
    ustr_sprintf_ascii_checked(&format, &[WArg::Int(1)]).or_else(|fault| format_fault(c, pc, fault))
}

/// One `UStr_Sprintf` argument slot: an integer, the guest text a register-level callee
/// answered (read when the old body's call read it), or text the caller owns.
enum Slot<'a> {
    Int(u32),
    Guest(u64),
    Units(&'a [u16]),
}

/// `UStr_Sprintf(this + TEXT, format, ...)`: the formatted units and their NUL stored in the
/// state's popup text buffer. `format` is the guest address of the localized UTF-16 format.
fn sprintf_text(c: &mut Cpu, pc: u32, this: u64, format: u64, slots: &[Slot]) -> Flow {
    let format = units_at(c, format as u32);
    let mut texts: Vec<Option<Vec<u16>>> = Vec::new();
    for slot in slots {
        texts.push(match slot {
            Slot::Guest(pointer) if *pointer as u32 != 0 => Some(units_at(c, *pointer as u32)),
            _ => None,
        });
    }
    let mut args = Vec::new();
    for (slot, text) in slots.iter().zip(&texts) {
        args.push(match slot {
            Slot::Int(value) => WArg::Int(*value),
            Slot::Guest(_) => WArg::Wide(text.as_deref()),
            Slot::Units(units) => WArg::Wide(Some(units)),
        });
    }
    let units = match ustr_sprintf_checked(&format, &args) {
        Ok(units) => units,
        Err(fault) => return format_fault(c, pc, fault),
    };
    let dst = at(this, acct::TEXT);
    for (index, unit) in units.iter().enumerate() {
        c.sh(dst.wrapping_add(2 * index as u32), *unit as u64);
    }
    c.sh(dst.wrapping_add(2 * units.len() as u32), 0);
    Ok(())
}

// ---------------------------------------------------------------- guest addresses

pub const STR_HASH: u32 = 0x0031_7670;
pub const STRCPY: u32 = 0x0041_66f4;
pub const STRCMP: u32 = 0x0041_65a8;
pub const STRLEN: u32 = 0x0041_6810;
pub const STRCAT: u32 = 0x0041_62d0;
pub const SPRINTF: u32 = 0x0041_7828;
pub const USTR_SPRINTF_ASCII_FMT: u32 = 0x002c_2718;
pub const USTR_SPRINTF: u32 = 0x002c_26d0;
pub const USTR_COPY: u32 = 0x002c_2508;

pub const FE_SCREEN_BLANK_CTOR: u32 = 0x001a_bf70;
pub const FE_SCREEN_BLANK_INIT: u32 = 0x001a_bfa8;
pub const NET_FE_STATE_CTOR: u32 = 0x001a_8500;
pub const NET_FE_STATE_DTOR: u32 = 0x001a_85d0;
pub const NET_FE_STATE_INIT: u32 = 0x001a_8768;
pub const NET_FE_STATE_UPDATE: u32 = 0x001a_8770;
pub const NET_FE_STATE_ON_WIDGET_ACTION: u32 = 0x001a_8918;
pub const NET_FE_STATE_GOTO_NEXT_STATE: u32 = 0x001a_8a40;
pub const NET_FE_STATE_HANDLE_NET_EVENT: u32 = 0x001a_8e40;
pub const NET_FE_STATE_OPEN_KEYBOARD_TEXT_ID: u32 = 0x001a_9150;
pub const NET_FE_STATE_ON_CHILD_EVENT: u32 = 0x001a_97b8;
pub const NET_FE_STATE_MAKE_PASSWORD_MASK: u32 = 0x001a_98b8;
pub const NET_FE_STATE_SHOW_DISCONNECTED_POPUP: u32 = 0x001a_9930;
pub const NET_FE_STATE_FILL_YES_NO_LIST: u32 = 0x001a_9a18;
pub const NET_FE_STATE_OPEN_MESSENGER: u32 = 0x001a_9b58;
pub const NET_FE_STATE_SHOW_POPUP: u32 = 0x001a_9bc0;
pub const NET_FE_STATE_GET_POPUP: u32 = 0x001a_9c50;
pub const POPUP_CONFIRM_CFG_CTOR: u32 = 0x001c_55f8;
pub const POPUP_CONFIRM_CFG_DTOR: u32 = 0x001c_5750;
pub const POPUP_CONFIRM_SET_OPTION_TEXT_ID: u32 = 0x001c_57c0;
pub const KEYBOARD_SET_KEY_ENABLED: u32 = 0x001c_e3c8;
pub const HELP_POPUP_SET_BUTTON_HELP: u32 = 0x001d_a510;
pub const HELP_POPUP_SET_NUM_BUTTONS: u32 = 0x001d_a528;
pub const HELP_POPUP_SET_BODY_TEXT: u32 = 0x001d_a530;

pub const LOGIN_CREATE: u32 = 0x0026_5880;
pub const LOGIN_DESTROY: u32 = 0x0026_58b8;
pub const LOGIN_REQUEST_CARD_INFO_IF_IDLE: u32 = 0x0026_59e8;
pub const LOGIN_CARD_SLOT20: u32 = 0x0026_5a38;
pub const LOGIN_UPDATE: u32 = 0x0026_5a68;
pub const LOGIN_IS_CARD_UNFORMATTED: u32 = 0x0026_5cb0;
pub const LOGIN_CARD_SLOT47: u32 = 0x0026_5d08;
pub const LOGIN_CARD_SLOT63: u32 = 0x0026_5d38;
pub const LOGIN_IS_CARD_MISSING: u32 = 0x0026_5d68;
pub const LOGIN_REQUEST_LOAD: u32 = 0x0026_5df0;
pub const LOGIN_REQUEST_UPDATE: u32 = 0x0026_5e00;
pub const LOGIN_REQUEST_CREATE: u32 = 0x0026_5e10;
pub const LOGIN_REQUEST_DELETE: u32 = 0x0026_5e20;
pub const LOGIN_REQUEST_FINISH: u32 = 0x0026_5e30;
pub const LOGIN_SET_ACCOUNT_NAME: u32 = 0x0026_5f18;
pub const LOGIN_SET_ACCOUNT_PASSWORD: u32 = 0x0026_5f68;

pub const UI_STATE_CLOSE_TOP_STATES: u32 = 0x0039_f190;
pub const UI_STATE_PUSH_POPUP: u32 = 0x0039_f290;
pub const UI_STATE_SWITCH_IMMEDIATE: u32 = 0x0039_f320;

// ---------------------------------------------------------------- cFEStateNetAccountMem

/// Layout of the account-memory state (a `NetFEState` subclass).
pub mod acct {
    pub const VTABLE: u32 = 0x08;
    pub const UI_ENGINE: u32 = 0x10;
    /// Non-null while the popup answer is a real choice.
    pub const ANSWER: u32 = 0x18;
    /// The UI state that receives popup events (vtable slot 17 at +136, slot 24 at +192).
    pub const POPUP_OWNER: u32 = 0x20;
    pub const POPUP_EVENT: u32 = 0x6d0;
    pub const KIND: u32 = 0x6d4;
    pub const PENDING: u32 = 0x6d8;
    pub const STATE: u32 = 0x6dc;
    /// 17 bytes each: the account name and the password.
    pub const NAME: u32 = 0x6e0;
    pub const PASSWORD: u32 = 0x6f1;
    /// The popup text buffer (UStr).
    pub const TEXT: u32 = 0x702;
    pub const BUSY: u32 = 0xb04;
    pub const MISMATCH: u32 = 0xb08;
    pub const RESUME_STATE: u32 = 0xb0c;
}

pub const ACCOUNT_MEM_VTABLE: u32 = 0x0046_87d0;
pub const BLANK_VTABLE: u32 = 0x0046_b6f8;
/// The remembered name (17 bytes) and password of the last login, in `.bss`.
pub const LAST_LOGIN: u32 = 0x0053_6760;
pub const LAST_LOGIN_PASSWORD: u32 = LAST_LOGIN + 17;

pub const SET_STATE: u32 = 0x001b_70d0;
pub const CLEAR_ACCOUNT_STRINGS: u32 = 0x001b_70a8;
pub const STORE_ACCOUNT_STRINGS: u32 = 0x001b_7778;
pub const SHOW_POPUP: u32 = 0x001b_7650;
pub const SHOW_ERROR_POPUP: u32 = 0x001b_7e40;
pub const FORMAT_NOT_DETECTED_TEXT: u32 = 0x001b_8238;
pub const FORMAT_FAILED_TEXT: u32 = 0x001b_83c0;
pub const POPUP_ID_TO_STATE: u32 = 0x001b_8890;
pub const UPDATE_STATE_01: u32 = 0x001b_77a8;
pub const UPDATE_STATE_02: u32 = 0x001b_77c8;
pub const UPDATE_STATE_06: u32 = 0x001b_7820;
pub const UPDATE_STATE_08: u32 = 0x001b_78f0;
pub const UPDATE_STATE_0C: u32 = 0x001b_7938;
pub const UPDATE_STATE_0E: u32 = 0x001b_7a08;
pub const UPDATE_STATE_10: u32 = 0x001b_7a50;
pub const UPDATE_STATE_14: u32 = 0x001b_7a98;
pub const UPDATE_STATE_16: u32 = 0x001b_7bc0;
pub const UPDATE_STATE_1A: u32 = 0x001b_7c28;
pub const UPDATE_STATE_1B: u32 = 0x001b_7c70;

pub fn account_mem_ctor(
    c: &mut Cpu,
    this: u64,
    ui: u64,
    owner: u64,
    mode: u64,
    name: u64,
    password: u64,
) -> Result<u64, Unwound> {
    call(c, FE_SCREEN_BLANK_CTOR, &[this, ui, owner])?;
    c.sb(at(this, acct::NAME), 0);
    c.sb(at(this, acct::PASSWORD), 0);
    c.sw(at(this, acct::VTABLE), ACCOUNT_MEM_VTABLE as u64);
    wr(c, this, acct::KIND, 0);
    wr(c, this, acct::PENDING, 0);
    wr(c, this, acct::BUSY, 0);
    wr(c, this, acct::MISMATCH, 0);
    let name_buffer = sx(at(this, acct::NAME));
    let password_buffer = sx(at(this, acct::PASSWORD));
    if name != 0 {
        call(c, STRCPY, &[name_buffer, name])?;
    }
    if password != 0 {
        call(c, STRCPY, &[password_buffer, password])?;
    }
    match mode {
        0 => {
            call(c, SET_STATE, &[this, 0])?;
            wr(c, this, acct::RESUME_STATE, 0);
        }
        1 => {
            call(c, SET_STATE, &[this, 5])?;
            wr(c, this, acct::RESUME_STATE, 5);
        }
        2 => {
            call(c, SET_STATE, &[this, 11])?;
            wr(c, this, acct::RESUME_STATE, 11);
        }
        3 => {
            call(c, STRCPY, &[name_buffer, LAST_LOGIN as u64])?;
            call(c, STRCPY, &[password_buffer, LAST_LOGIN_PASSWORD as u64])?;
            call(c, SET_STATE, &[this, 19])?;
            wr(c, this, acct::RESUME_STATE, 19);
        }
        _ => {}
    }
    call(c, LOGIN_CREATE, &[])?;
    Ok(this)
}

pub fn account_mem_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    wr(c, this, acct::VTABLE, ACCOUNT_MEM_VTABLE as u64);
    call(c, LOGIN_DESTROY, &[this])?;
    wr(c, this, acct::VTABLE, BLANK_VTABLE as u64);
    call(c, NET_FE_STATE_DTOR, &[this, flags])?;
    Ok(())
}

pub fn account_mem_init(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    call(c, FE_SCREEN_BLANK_INIT, &[this])
}

pub fn account_mem_clear_account_strings(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    c.sb(at(this, acct::NAME), 0);
    c.sb(at(this, acct::PASSWORD), 0);
    call(c, STORE_ACCOUNT_STRINGS, &[this])
}

pub fn account_mem_store_account_strings(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    call(c, LOGIN_SET_ACCOUNT_NAME, &[sx(at(this, acct::NAME))])?;
    call(
        c,
        LOGIN_SET_ACCOUNT_PASSWORD,
        &[sx(at(this, acct::PASSWORD))],
    )
}

/// `ShowPopup(this, id, a2, first_text, second_text, a5, a6)`: configure the popup the net
/// state owns (no, one or two options) and show it.
#[allow(clippy::too_many_arguments)]
pub fn account_mem_show_popup(
    c: &mut Cpu,
    this: u64,
    id: u64,
    a2: u64,
    first_text: u64,
    second_text: u64,
    a5: u64,
    a6: u64,
) -> Flow {
    let popup = call(c, NET_FE_STATE_GET_POPUP, &[this])?;
    let config = sx(at(popup, 188));
    if first_text != 0 {
        if second_text != 0 {
            wr(c, popup, 188, 2);
            call(
                c,
                POPUP_CONFIRM_SET_OPTION_TEXT_ID,
                &[config, 0, first_text],
            )?;
            call(
                c,
                POPUP_CONFIRM_SET_OPTION_TEXT_ID,
                &[config, 1, second_text],
            )?;
            wr(c, popup, 360, a2);
        } else {
            wr(c, popup, 188, 1);
            call(
                c,
                POPUP_CONFIRM_SET_OPTION_TEXT_ID,
                &[config, 0, first_text],
            )?;
            wr(c, popup, 360, 0);
        }
    } else {
        wr(c, popup, 188, 0);
        wr(c, popup, 356, 0);
        wr(c, popup, 360, 0);
    }
    if a5 != 0 {
        wr(c, config, 16, a5);
        wr(c, config, 12, 1);
    }
    if a6 != 0 {
        wr(c, config, 8, a6);
        wr(c, config, 4, 1);
    }
    wr(c, config, 148, id);
    wr(c, config, 168, 0);
    wr(c, config, 152, 1);
    call(c, NET_FE_STATE_SHOW_POPUP, &[this, popup])?;
    Ok(())
}

/// `ShowPopup` through its address (the register-level body is still the one installed).
#[allow(clippy::too_many_arguments)]
fn account_popup(
    c: &mut Cpu,
    this: u64,
    id: u64,
    a2: u64,
    first_text: u64,
    second_text: u64,
    a5: u64,
    text: u64,
) -> Flow {
    call0(
        c,
        SHOW_POPUP,
        &[this, id, a2, first_text, second_text, a5, text],
    )
}

/// The popup with the localized `key` formatted around `argument` and no option texts.
fn text_popup(c: &mut Cpu, this: u64, key: u32, slot: &[u16]) -> Flow {
    let application = app(c);
    let text = sx(at(this, acct::TEXT));
    let localized = localize(c, application, key)?;
    sprintf_text(c, 0x001b_70d0, this, localized, &[Slot::Units(slot)])?;
    account_popup(c, this, 0, 0, 0, 0, 0, text)
}

/// A popup with the OK/Cancel option texts (`0x45dcc8` and `0x45fcd8`).
fn choice_popup(c: &mut Cpu, this: u64, id: u64, text: u64) -> Flow {
    let first = call(c, STR_HASH, &[0x0045_dcc8])?;
    let second = call(c, STR_HASH, &[0x0045_fcd8])?;
    account_popup(c, this, id, 1, first, second, 0, text)
}

/// The "create account" request and its popup (states 16 and 27).
fn create_account(c: &mut Cpu, this: u64, slot: &[u16]) -> Flow {
    wr(c, this, acct::BUSY, 1);
    call(c, STORE_ACCOUNT_STRINGS, &[this])?;
    let manager = login_man(c);
    call(c, LOGIN_REQUEST_CREATE, &[manager])?;
    text_popup(c, this, 0x0046_4310, slot)
}

pub fn account_mem_set_state(c: &mut Cpu, this: u64, state: u64) -> Flow {
    let application = app(c);
    wr(c, this, acct::STATE, state);
    let initial = localize(c, application, 0x0046_42e0)?;
    let slot = slot_text(c, 0x001b_70d0)?;
    if state >= 30 {
        return Ok(());
    }
    let text = sx(at(this, acct::TEXT));
    match state {
        // Loading: ask the login manager to read the card, then say so.
        1 | 6 | 12 | 20 => {
            let manager = login_man(c);
            call(c, LOGIN_CARD_SLOT47, &[manager])?;
            let manager = login_man(c);
            call(c, LOGIN_REQUEST_LOAD, &[manager])?;
            text_popup(c, this, 0x0046_3f58, &slot)
        }
        7 => {
            let manager = login_man(c);
            wr(c, this, acct::PENDING, 0);
            wr(c, this, acct::BUSY, 0);
            call(c, LOGIN_CARD_SLOT47, &[manager])?;
            let application = app(c);
            let localized = localize(c, application, 0x0046_42f8)?;
            sprintf_text(c, 0x001b_70d0, this, localized, &[Slot::Guest(initial)])?;
            choice_popup(c, this, 8, text)
        }
        8 => {
            call(c, STORE_ACCOUNT_STRINGS, &[this])?;
            let pending = rd(c, this, acct::PENDING);
            wr(c, this, acct::BUSY, 1);
            if pending != 0 {
                return call0(c, SET_STATE, &[this, 9]);
            }
            let manager = login_man(c);
            call(c, LOGIN_REQUEST_UPDATE, &[manager])?;
            text_popup(c, this, 0x0046_4310, &slot)
        }
        13 => {
            let manager = login_man(c);
            wr(c, this, acct::BUSY, 0);
            wr(c, this, acct::PENDING, 0);
            call(c, LOGIN_CARD_SLOT47, &[manager])?;
            let application = app(c);
            let localized = localize(c, application, 0x0046_4330)?;
            sprintf_text(c, 0x001b_70d0, this, localized, &[Slot::Units(&slot)])?;
            choice_popup(c, this, 14, text)
        }
        14 => {
            let manager = login_man(c);
            wr(c, this, acct::BUSY, 1);
            call(c, LOGIN_REQUEST_FINISH, &[manager])?;
            text_popup(c, this, 0x0046_4348, &slot)
        }
        16 => {
            wr(c, this, acct::BUSY, 0);
            let manager = login_man(c);
            let card_slot = call(c, LOGIN_CARD_SLOT20, &[manager])?;
            if (card_slot as i64) < 17 {
                wr(c, this, acct::KIND, 3);
                return call0(c, SET_STATE, &[this, 17]);
            }
            create_account(c, this, &slot)
        }
        27 => create_account(c, this, &slot),
        21 => {
            let manager = login_man(c);
            wr(c, this, acct::BUSY, 0);
            wr(c, this, acct::PENDING, 0);
            call(c, LOGIN_CARD_SLOT47, &[manager])?;
            let application = app(c);
            let localized = localize(c, application, 0x0046_4360)?;
            call(c, USTR_COPY, &[text, localized])?;
            choice_popup(c, this, 22, text)
        }
        22 => {
            let pending = rd(c, this, acct::PENDING);
            wr(c, this, acct::BUSY, 1);
            if pending != 0 {
                return call0(c, SET_STATE, &[this, 23]);
            }
            let manager = login_man(c);
            call(c, LOGIN_REQUEST_DELETE, &[manager])?;
            let application = app(c);
            let localized = localize(c, application, 0x0046_4380)?;
            call(c, USTR_COPY, &[text, localized])?;
            account_popup(c, this, 0, 0, 0, 0, 0, text)
        }
        25 => {
            let manager = login_man(c);
            wr(c, this, acct::BUSY, 0);
            wr(c, this, acct::PENDING, 0);
            call(c, LOGIN_CARD_SLOT47, &[manager])?;
            let application = app(c);
            let localized = localize(c, application, 0x0046_4398)?;
            sprintf_text(c, 0x001b_70d0, this, localized, &[Slot::Units(&slot)])?;
            choice_popup(c, this, 26, text)
        }
        26 => {
            let pending = rd(c, this, acct::PENDING);
            wr(c, this, acct::BUSY, 1);
            if pending != 0 {
                return call0(c, SET_STATE, &[this, 28]);
            }
            let manager = login_man(c);
            call(c, LOGIN_REQUEST_DELETE, &[manager])?;
            text_popup(c, this, 0x0046_4310, &slot)
        }
        0 | 5 | 11 | 19 => {
            wr(c, this, acct::PENDING, 0);
            wr(c, this, acct::BUSY, 0);
            Ok(())
        }
        2 => {
            wr(c, this, acct::BUSY, 0);
            Ok(())
        }
        23 => {
            call(c, STORE_ACCOUNT_STRINGS, &[this])?;
            let kind = rd(c, this, acct::KIND);
            call0(c, SHOW_ERROR_POPUP, &[this, kind])
        }
        3 | 9 | 15 | 17 | 28 => {
            let kind = rd(c, this, acct::KIND);
            call0(c, SHOW_ERROR_POPUP, &[this, kind])
        }
        4 | 10 | 18 | 24 | 29 => {
            let engine = rd(c, this, acct::UI_ENGINE);
            call0(c, UI_STATE_CLOSE_TOP_STATES, &[sx(at(engine, 24)), 1])
        }
        _ => Ok(()),
    }
}

pub fn account_mem_update_state_01(c: &mut Cpu, this: u64) -> Flow {
    call0(c, SET_STATE, &[this, 2])
}

pub fn account_mem_update_state_02(c: &mut Cpu, this: u64) -> Flow {
    let manager = login_man(c);
    let state = rd(c, manager, 0);
    if state == 4 {
        call0(c, SET_STATE, &[this, 4])
    } else if state == 5 {
        let kind = rd(c, this, acct::KIND);
        call0(c, SET_STATE, &[this, if kind == 1 { 4 } else { 3 }])
    } else {
        Ok(())
    }
}

/// Where the card was read: the next state for an answer of the login manager (states 6 and
/// 12 differ only in the fallback).
fn after_card_read(c: &mut Cpu, this: u64, fallback: u64) -> Flow {
    let manager = login_man(c);
    let state = rd(c, manager, 0);
    if state == 4 {
        call0(c, SET_STATE, &[this, 7])
    } else if state == 5 {
        let mut kind = rd(c, this, acct::KIND);
        if kind == 2 {
            if call(c, LOGIN_IS_CARD_UNFORMATTED, &[manager])? != 0 {
                return call0(c, SET_STATE, &[this, 13]);
            }
            kind = rd(c, this, acct::KIND);
        }
        if kind == 1 {
            call0(c, SET_STATE, &[this, 16])
        } else if kind == 5 || kind == 6 {
            call0(c, SET_STATE, &[this, 25])
        } else {
            call0(c, SET_STATE, &[this, fallback])
        }
    } else {
        Ok(())
    }
}

pub fn account_mem_update_state_06(c: &mut Cpu, this: u64) -> Flow {
    after_card_read(c, this, 9)
}

pub fn account_mem_update_state_0c(c: &mut Cpu, this: u64) -> Flow {
    after_card_read(c, this, 17)
}

/// The login manager's state decides: `first` -> `to_first`, `second` -> `to_second`.
fn manager_step(
    c: &mut Cpu,
    this: u64,
    first: u64,
    to_first: u64,
    second: u64,
    to_second: u64,
) -> Flow {
    let manager = login_man(c);
    let state = rd(c, manager, 0);
    if state == first {
        call0(c, SET_STATE, &[this, to_first])
    } else if state == second {
        call0(c, SET_STATE, &[this, to_second])
    } else {
        Ok(())
    }
}

pub fn account_mem_update_state_08(c: &mut Cpu, this: u64) -> Flow {
    manager_step(c, this, 8, 10, 9, 9)
}

pub fn account_mem_update_state_0e(c: &mut Cpu, this: u64) -> Flow {
    manager_step(c, this, 0x15, 16, 0x16, 15)
}

pub fn account_mem_update_state_10(c: &mut Cpu, this: u64) -> Flow {
    manager_step(c, this, 0xc, 18, 0xd, 17)
}

pub fn account_mem_update_state_1a(c: &mut Cpu, this: u64) -> Flow {
    manager_step(c, this, 0x10, 27, 0x11, 28)
}

pub fn account_mem_update_state_1b(c: &mut Cpu, this: u64) -> Flow {
    manager_step(c, this, 0xc, 29, 0xd, 28)
}

pub fn account_mem_update_state_14(c: &mut Cpu, this: u64) -> Flow {
    let manager = login_man(c);
    let state = rd(c, manager, 0);
    if state == 4 {
        let same_name = call(c, STRCMP, &[LAST_LOGIN as u64, sx(at(this, acct::NAME))])? == 0;
        if same_name
            && call(
                c,
                STRCMP,
                &[LAST_LOGIN_PASSWORD as u64, sx(at(this, acct::PASSWORD))],
            )? == 0
        {
            return call0(c, SET_STATE, &[this, 21]);
        }
        wr(c, this, acct::KIND, 24);
        wr(c, this, acct::PENDING, 1);
        wr(c, this, acct::MISMATCH, 1);
        call0(c, SET_STATE, &[this, 23])
    } else if state == 5 {
        let kind = rd(c, this, acct::KIND);
        if kind == 1 {
            wr(c, this, acct::PENDING, 1);
            wr(c, this, acct::MISMATCH, 1);
            wr(c, this, acct::KIND, 24);
            call0(c, SET_STATE, &[this, 23])
        } else if kind == 5 || kind == 6 {
            call0(c, SET_STATE, &[this, 21])
        } else if kind == 2 {
            if call(c, LOGIN_IS_CARD_UNFORMATTED, &[manager])? != 0 {
                wr(c, this, acct::MISMATCH, 1);
                wr(c, this, acct::KIND, 24);
            }
            // The original runs this state change twice.
            call0(c, SET_STATE, &[this, 23])?;
            call0(c, SET_STATE, &[this, 23])
        } else {
            call0(c, SET_STATE, &[this, 23])
        }
    } else {
        Ok(())
    }
}

pub fn account_mem_update_state_16(c: &mut Cpu, this: u64) -> Flow {
    let manager = login_man(c);
    let state = rd(c, manager, 0);
    if state == 0x10 {
        call(c, CLEAR_ACCOUNT_STRINGS, &[this])?;
        call0(c, SET_STATE, &[this, 24])
    } else if state == 0x11 {
        call0(c, SET_STATE, &[this, 23])
    } else {
        Ok(())
    }
}

pub fn account_mem_update(c: &mut Cpu, this: u64) -> Flow {
    let manager = login_man(c);
    call(c, LOGIN_UPDATE, &[manager])?;
    let manager = login_man(c);
    let kind = rd(c, manager, 4);
    wr(c, this, acct::KIND, kind);
    let ready = call(c, LOGIN_CARD_SLOT63, &[manager])?;
    if ready != 0 {
        let kind = rd(c, this, acct::KIND);
        wr(c, this, acct::PENDING, 1);
        if kind == 0 {
            wr(c, this, acct::KIND, 2);
        }
    }
    let state = rd(c, this, acct::STATE);
    if state >= 30 {
        return Ok(());
    }
    match state {
        0 => call0(c, SET_STATE, &[this, 1]),
        1 => call0(c, UPDATE_STATE_01, &[this]),
        2 => call0(c, UPDATE_STATE_02, &[this]),
        5 => call0(c, SET_STATE, &[this, 6]),
        6 => call0(c, UPDATE_STATE_06, &[this]),
        8 => call0(c, UPDATE_STATE_08, &[this]),
        11 => call0(c, SET_STATE, &[this, 12]),
        12 => call0(c, UPDATE_STATE_0C, &[this]),
        14 => call0(c, UPDATE_STATE_0E, &[this]),
        16 => call0(c, UPDATE_STATE_10, &[this]),
        19 => call0(c, SET_STATE, &[this, 20]),
        20 => call0(c, UPDATE_STATE_14, &[this]),
        22 => call0(c, UPDATE_STATE_16, &[this]),
        7 | 13 | 21 | 25 => {
            let manager = login_man(c);
            call0(c, LOGIN_REQUEST_CARD_INFO_IF_IDLE, &[manager])
        }
        26 => call0(c, UPDATE_STATE_1A, &[this]),
        27 => call0(c, UPDATE_STATE_1B, &[this]),
        _ => Ok(()),
    }
}

/// The OK/Cancel option hashes and the localized error text of the popup `kind`: keys
/// `0x45dcd8` and `0x45f7e0`.
fn error_hashes(c: &mut Cpu) -> Result<(u64, u64), Unwound> {
    let first = call(c, STR_HASH, &[0x0045_dcd8])?;
    let second = call(c, STR_HASH, &[0x0045_f7e0])?;
    Ok((first, second))
}

pub fn account_mem_show_error_popup(c: &mut Cpu, this: u64, kind: u64) -> Flow {
    let mut first = call(c, STR_HASH, &[0x0046_1618])?;
    let mut second = 0u64;
    let mut shown = 0u64;
    // The "plain" popups may still be replaced by the pending-error text below.
    let mut plain = true;
    let slot = slot_text(c, 0x001b_7e40)?;
    let text = sx(at(this, acct::TEXT));
    if kind < 25 {
        match kind {
            2 => {
                if rd(c, this, acct::BUSY) == 0 {
                    let manager = login_man(c);
                    let unformatted = call(c, LOGIN_IS_CARD_UNFORMATTED, &[manager])?;
                    if unformatted != 0 {
                        let application = app(c);
                        let localized = localize(c, application, 0x0045_dc90)?;
                        sprintf_text(c, 0x001b_7e40, this, localized, &[Slot::Units(&slot)])?;
                    } else {
                        call(c, FORMAT_NOT_DETECTED_TEXT, &[this])?;
                    }
                } else {
                    call(c, FORMAT_FAILED_TEXT, &[this])?;
                }
                plain = false;
                shown = text;
                (first, second) = error_hashes(c)?;
            }
            3 => {
                let application = app(c);
                let localized = localize(c, application, 0x0046_44a8)?;
                sprintf_text(
                    c,
                    0x001b_7e40,
                    this,
                    localized,
                    &[Slot::Units(&slot), Slot::Int(17)],
                )?;
                plain = false;
                shown = text;
                (first, second) = error_hashes(c)?;
            }
            5 => {
                let state = rd(c, this, acct::STATE);
                let application = app(c);
                if state == 3 {
                    plain = false;
                    let name = localize(c, application, 0x0046_42e0)?;
                    let application = app(c);
                    let localized = localize(c, application, 0x0046_44c0)?;
                    sprintf_text(
                        c,
                        0x001b_7e40,
                        this,
                        localized,
                        &[Slot::Guest(name), Slot::Units(&slot)],
                    )?;
                } else {
                    call(c, FORMAT_FAILED_TEXT, &[this])?;
                }
                shown = text;
                (first, second) = error_hashes(c)?;
            }
            0 => {
                let manager = login_man(c);
                let manager_state = rd(c, manager, 0);
                if manager_state == 0x16 {
                    let missing = call(c, LOGIN_IS_CARD_MISSING, &[manager])?;
                    let application = app(c);
                    let key = if missing != 0 {
                        0x0046_44d8
                    } else {
                        0x0046_44f0
                    };
                    let localized = localize(c, application, key)?;
                    sprintf_text(c, 0x001b_7e40, this, localized, &[Slot::Units(&slot)])?;
                    shown = text;
                    (first, second) = error_hashes(c)?;
                }
            }
            _ => {
                call(c, FORMAT_FAILED_TEXT, &[this])?;
                shown = text;
                (first, second) = error_hashes(c)?;
            }
        }
    }
    let mut result = u64::MAX;
    if plain && rd(c, this, acct::PENDING) != 0 {
        let application = app(c);
        shown = text;
        let localized = localize(c, application, 0x0046_4508)?;
        sprintf_text(c, 0x001b_7e40, this, localized, &[Slot::Units(&slot)])?;
        (first, second) = error_hashes(c)?;
    }
    let state = rd(c, this, acct::STATE);
    if second == 0 {
        result = 0;
    }
    if state == 23 {
        second = 0;
        first = call(c, STR_HASH, &[0x0045_f7e0])?;
    }
    account_popup(c, this, result, 0, first, second, 0, shown)
}

/// Pick the localized text for the failed-card popup of the current state.
fn state_text(c: &mut Cpu, pc: u32, this: u64, slot: &[u16], key: u32) -> Flow {
    let application = app(c);
    let localized = localize(c, application, key)?;
    sprintf_text(c, pc, this, localized, &[Slot::Units(slot)])
}

pub fn account_mem_format_not_detected_text(c: &mut Cpu, this: u64) -> Flow {
    const PC: u32 = 0x001b_8238;
    let slot = slot_text(c, PC)?;
    let state = rd(c, this, acct::STATE) as u32;
    match state {
        3 | 23 => {
            let application = app(c);
            let name = localize(c, application, 0x0046_42e0)?;
            let application = app(c);
            let localized = localize(c, application, 0x0046_3f20)?;
            sprintf_text(c, PC, this, localized, &[Slot::Int(1), Slot::Guest(name)])
        }
        9 | 15 | 17 => {
            let application = app(c);
            let localized = localize(c, application, 0x0046_4588)?;
            sprintf_text(c, PC, this, localized, &[Slot::Int(1), Slot::Int(17)])
        }
        28 => state_text(c, PC, this, &slot, 0x0046_44d8),
        _ => Ok(()),
    }
}

pub fn account_mem_format_failed_text(c: &mut Cpu, this: u64) -> Flow {
    const PC: u32 = 0x001b_83c0;
    let slot = slot_text(c, PC)?;
    let state = rd(c, this, acct::STATE) as u32;
    match state {
        3 => state_text(c, PC, this, &slot, 0x0046_4608),
        9 | 17 | 28 => state_text(c, PC, this, &slot, 0x0046_4628),
        23 => state_text(c, PC, this, &slot, 0x0046_4640),
        15 => state_text(c, PC, this, &slot, 0x0046_44f0),
        _ => Ok(()),
    }
}

/// The popup owner's vtable slot 17 (`{delta, fn}` at +136/+140): `fn(owner + delta, this, value,
/// owner)`.
fn popup_event(c: &mut Cpu, this: u64, value: u64) -> Flow {
    let owner = rd(c, this, acct::POPUP_OWNER);
    let table = rd(c, owner, 8) as u32;
    let delta = c.lh(table.wrapping_add(136));
    let method = c.lw(table.wrapping_add(140)) as u32;
    call0(
        c,
        method,
        &[sx(at(owner, delta as u32)), this, value, owner],
    )
}

/// The stored popup event, forwarded when there is one.
fn forward_popup_event(c: &mut Cpu, this: u64) -> Flow {
    let value = rd(c, this, acct::POPUP_EVENT);
    if value == 0 {
        return Ok(());
    }
    popup_event(c, this, value)
}

pub fn account_mem_on_child_event(c: &mut Cpu, this: u64, child: u64, message: u64) -> Flow {
    let state = rd(c, this, acct::STATE);
    // The original dispatches on `state - 3` through a table of 27 entries.
    let family = if (state as u32).wrapping_sub(3) < 27 {
        state as u32
    } else {
        0
    };
    call(c, NET_FE_STATE_ON_CHILD_EVENT, &[this, child, message])?;
    match family {
        // Card-answer popups of the load/save/format/delete steps.
        7 | 13 | 21 | 25 => match message {
            15 => {
                let manager = login_man(c);
                let missing = call(c, LOGIN_IS_CARD_MISSING, &[manager])?;
                if missing != 0 || rd(c, this, acct::PENDING) != 0 {
                    let current = rd(c, this, acct::STATE);
                    wr(c, this, acct::KIND, if missing != 0 { 2 } else { 6 });
                    let next = call(c, POPUP_ID_TO_STATE, &[this, current])?;
                    call0(c, SET_STATE, &[this, next])
                } else {
                    let next = rd(c, child, 0x18);
                    if next != 0 {
                        call0(c, SET_STATE, &[this, next])
                    } else {
                        Ok(())
                    }
                }
            }
            16 | 20 => {
                let current = rd(c, this, acct::STATE);
                let event = if current == 25 || current == 13 || current == 7 {
                    17
                } else {
                    16
                };
                wr(c, this, acct::POPUP_EVENT, event);
                Ok(())
            }
            22 => {
                let value = rd(c, this, acct::POPUP_EVENT);
                popup_event(c, this, value)
            }
            _ => Ok(()),
        },
        3 => match message {
            15 => {
                if rd(c, this, acct::ANSWER) != 0 {
                    wr(c, this, acct::POPUP_EVENT, 0);
                    wr(c, this, acct::KIND, 0);
                    wr(c, this, acct::PENDING, 0);
                    let resume = rd(c, this, acct::RESUME_STATE);
                    call0(c, SET_STATE, &[this, resume])
                } else {
                    wr(c, this, acct::POPUP_EVENT, 16);
                    Ok(())
                }
            }
            16 | 20 => {
                wr(c, this, acct::POPUP_EVENT, 15);
                Ok(())
            }
            22 => forward_popup_event(c, this),
            _ => Ok(()),
        },
        9 | 15 | 17 | 28 => match message {
            15 => {
                wr(c, this, acct::POPUP_EVENT, 17);
                Ok(())
            }
            16 | 20 => {
                wr(c, this, acct::POPUP_EVENT, 15);
                Ok(())
            }
            22 => forward_popup_event(c, this),
            _ => Ok(()),
        },
        23 => match message {
            15 => {
                if rd(c, this, acct::MISMATCH) != 0 {
                    wr(c, this, acct::POPUP_EVENT, 0);
                    wr(c, this, acct::KIND, 0);
                    wr(c, this, acct::PENDING, 0);
                    wr(c, this, acct::MISMATCH, 0);
                    wr(c, this, acct::RESUME_STATE, 0);
                    call0(c, SET_STATE, &[this, 0])
                } else {
                    wr(c, this, acct::POPUP_EVENT, 16);
                    Ok(())
                }
            }
            22 => forward_popup_event(c, this),
            _ => Ok(()),
        },
        4 | 10 | 18 | 24 | 29 => {
            if message == 22 {
                popup_event(c, this, 15)
            } else {
                Ok(())
            }
        }
        _ => Ok(()),
    }
}

/// `v24` forwards to the popup owner's vtable slot 24 (`{delta, fn}` at +192/+196).
pub fn account_mem_v24(c: &mut Cpu, this: u64, a1: u64, a2: u64) -> Result<u64, Unwound> {
    let owner = rd(c, this, acct::POPUP_OWNER);
    let table = rd(c, owner, 8) as u32;
    let delta = c.lh(table.wrapping_add(192));
    let method = c.lw(table.wrapping_add(196)) as u32;
    call(c, method, &[sx(at(owner, delta as u32)), a1, a2, owner])
}

/// The error state that follows the popup `id`.
pub fn account_mem_popup_id_to_state(id: u64) -> u64 {
    match id {
        13 => 15,
        21 => 23,
        7 => 9,
        _ => 28,
    }
}

// ---------------------------------------------------------------- cFEStateCreateStep1

/// Layout of the account-creation step 1 state (a `NetFEState` subclass).
pub mod step1 {
    pub const VTABLE: u32 = 0x08;
    /// 0x4d when online, 0x50 when editing locally.
    pub const KIND: u32 = 0x0c;
    pub const UI_ENGINE: u32 = 0x10;
    pub const SCREEN: u32 = 0x40;
    /// The masked-password text (a UStr inside the state).
    pub const MASK_TEXT: u32 = 0x5c;
    pub const KEYBOARD: u32 = 0x69c;
    pub const TEXT_WIDGET: u32 = 0x6a4;
    pub const BACKUP: u32 = 0x6a8;
    /// The four field strings and the two list answers (see [`fields`]).
    pub const FIELDS: u32 = 0x6d0;
    pub const SENTINEL_A: u32 = 0x6d4;
    pub const SENTINEL_B: u32 = 0x6d8;
    pub const SENTINEL_C: u32 = 0x6dc;
    pub const EDIT_DONE: u32 = 0x6e8;
    pub const ONLINE: u32 = 0x6ec;
    /// The "continue" button, enabled once every field is filled.
    pub const CONFIRM: u32 = 0x6f0;
}

/// The field record `step1::FIELDS` points at: four `cBXString` handles and the two
/// list selections.
pub mod fields {
    pub const NAME: u32 = 0;
    pub const PASSWORD: u32 = 4;
    pub const CONFIRM_PASSWORD: u32 = 8;
    pub const EMAIL: u32 = 12;
    pub const INFORM: u32 = 56;
    pub const SHARE_INFO: u32 = 60;
}

pub const STEP1_VTABLE: u32 = 0x0046_86c0;
pub const STEP1_ON_SAVE_ACCOUNT_ANSWER: u32 = 0x001b_91c8;
pub const STEP1_ON_EDIT_DONE_POPUP_EVENT: u32 = 0x001b_92c8;
pub const STEP1_ALL_FIELDS_FILLED: u32 = 0x001b_9558;
pub const STEP1_SET_ACCOUNT_NAME_TEXT: u32 = 0x001b_95c0;
pub const STEP1_SET_PASSWORD_TEXT: u32 = 0x001b_9610;
pub const STEP1_SET_CONFIRM_PASSWORD_TEXT: u32 = 0x001b_9678;
pub const STEP1_SET_EMAIL_TEXT: u32 = 0x001b_96e0;
pub const STEP1_SET_INFORM_SELECTION: u32 = 0x001b_9740;
pub const STEP1_SET_SHARE_INFO_SELECTION: u32 = 0x001b_97b0;
pub const STEP1_ON_KEYBOARD_DONE: u32 = 0x001b_9820;
pub const STEP1_SET_TRUNCATED_TEXT: u32 = 0x001b_9950;
pub const STEP1_VALIDATE_EMAIL: u32 = 0x001b_9b18;
pub const STEP1_IS_EMAIL_FORMAT_VALID: u32 = 0x001b_9cd8;
pub const STEP1_VALIDATE_ACCOUNT_NAME: u32 = 0x001b_9d68;
pub const STEP1_CHAR_IN_RANGE: u32 = 0x001b_9f68;
pub const STEP1_VALIDATE_PASSWORD: u32 = 0x001b_9fa0;
pub const STEP1_VALIDATE_FIELDS: u32 = 0x001b_a110;
pub const STEP1_BACKUP_ACCOUNT_INFO: u32 = 0x001b_a178;
pub const STEP1_RESTORE_ACCOUNT_INFO: u32 = 0x001b_a218;
pub const STEP1_SUBMIT_EDITS: u32 = 0x001b_a280;
pub const STEP1_DETECT_CHANGES: u32 = 0x001b_a358;
pub const STEP2_CTOR: u32 = 0x001b_a3e0;
pub const SELECT_PERSONA_CTOR: u32 = 0x001a_d130;
pub const ONLINE_AGREEMENT_CTOR: u32 = 0x001c_0418;
pub const ACCOUNT_MEM_CTOR: u32 = 0x001b_6ed0;
pub const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
pub const UI_ENGINE_CREATE_SCREEN: u32 = 0x0039_7cc0;
pub const UI_SCREEN_START_THREAD: u32 = 0x0039_c870;
pub const UI_SCREEN_FIND_OBJECT: u32 = 0x0039_d860;
pub const UI_LIST_BOX_GET_SELECTED_VALUE: u32 = 0x0039_a738;
pub const UI_LIST_BOX_FIND_ITEM_BY_VALUE: u32 = 0x0039_a768;
pub const UI_LIST_BOX_SET_SELECTION: u32 = 0x0039_a7a8;
pub const UI_TEXT_SET_STRING: u32 = 0x003a_0c50;
pub const UI_TEXT_SET_TEXT_ID: u32 = 0x003a_1000;
pub const BX_STRING_ASSIGN_CSTR: u32 = 0x0031_84e8;

/// A virtual call on a widget: slot at `offset` of the vtable at +8 (`{delta, fn}`).
fn widget_call(c: &mut Cpu, widget: u64, offset: u32, argument: u64) -> Flow {
    let table = rd(c, widget, 8) as u32;
    let delta = c.lh(table.wrapping_add(offset));
    let method = c.lw(table.wrapping_add(offset + 4)) as u32;
    call0(c, method, &[sx(at(widget, delta as u32)), argument])
}

/// The "continue" button follows whether every field is filled (its slot 8: enable).
fn refresh_confirm(c: &mut Cpu, this: u64) -> Flow {
    let confirm = rd(c, this, step1::CONFIRM);
    if confirm == 0 {
        return Ok(());
    }
    let table = rd(c, confirm, 8) as u32;
    let delta = c.lh(table.wrapping_add(64));
    let receiver = sx(at(confirm, delta as u32));
    let filled = call(c, STEP1_ALL_FIELDS_FILLED, &[this])?;
    let method = c.lw(table.wrapping_add(68)) as u32;
    call0(c, method, &[receiver, filled ^ 1])
}

pub fn step1_ctor(c: &mut Cpu, this: u64, ui: u64, online: u64) -> Result<u64, Unwound> {
    call(c, NET_FE_STATE_CTOR, &[this, ui, 0])?;
    let sentinel = c.lw(global(c, 3488));
    wr(c, this, step1::CONFIRM, 0);
    wr(c, this, step1::VTABLE, STEP1_VTABLE as u64);
    wr(c, this, step1::SENTINEL_C, sentinel);
    wr(c, this, step1::SENTINEL_A, sentinel);
    wr(c, this, step1::SENTINEL_B, sentinel);
    wr(c, this, step1::KIND, if online == 0 { 0x50 } else { 0x4d });
    wr(c, this, step1::ONLINE, online);
    wr(c, this, step1::BACKUP, 0);
    Ok(this)
}

pub fn step1_init(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    let online = rd(c, this, step1::ONLINE);
    let base = c.lw(global(c, -200));
    let record = sx(at(base, if online != 0 { 608 } else { 688 }));
    wr(c, this, step1::FIELDS, record);
    let engine = rd(c, this, step1::UI_ENGINE);
    let name = call(c, STR_HASH, &[0x0046_4740])?;
    let screen = call(c, UI_ENGINE_CREATE_SCREEN, &[engine, this, name, 0])?;
    wr(c, this, step1::SCREEN, screen);
    if screen != 0 {
        call(c, UI_SCREEN_START_THREAD, &[screen, 0, 0])?;
    }
    call(c, NET_FE_STATE_INIT, &[this])
}

pub fn step1_update(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    call(c, NET_FE_STATE_UPDATE, &[this])
}

pub fn step1_transition_in(c: &mut Cpu, this: u64, active: u64) -> Result<u64, Unwound> {
    if active != 0 {
        for target in [
            STEP1_SET_ACCOUNT_NAME_TEXT,
            STEP1_SET_PASSWORD_TEXT,
            STEP1_SET_CONFIRM_PASSWORD_TEXT,
            STEP1_SET_EMAIL_TEXT,
            STEP1_SET_SHARE_INFO_SELECTION,
            STEP1_SET_INFORM_SELECTION,
            STEP1_BACKUP_ACCOUNT_INFO,
        ] {
            call(c, target, &[this])?;
        }
        refresh_confirm(c, this)?;
    }
    Ok(0)
}

pub fn step1_on_widget_created(c: &mut Cpu, this: u64, widget: u64) -> Flow {
    let id = rd(c, widget, 0x38);
    let hash = call(c, STR_HASH, &[0x0046_1520])?;
    if id == hash {
        if rd(c, this, step1::ONLINE) == 0 {
            let text = call(c, STR_HASH, &[0x0046_4750])?;
            call(c, UI_TEXT_SET_TEXT_ID, &[widget, text])?;
        }
        return Ok(());
    }
    let id = rd(c, widget, 0x38);
    let hash = call(c, STR_HASH, &[0x0046_4768])?;
    let mut disabled_field = id == hash;
    if !disabled_field {
        let id = rd(c, widget, 0x38);
        let hash = call(c, STR_HASH, &[0x0046_2b88])?;
        disabled_field = id == hash;
    }
    if disabled_field {
        if rd(c, this, step1::ONLINE) == 0 {
            widget_call(c, widget, 200, 1)?;
            widget_call(c, widget, 64, 1)?;
        }
        return Ok(());
    }
    let id = rd(c, widget, 0x38);
    let hash = call(c, STR_HASH, &[0x0046_4780])?;
    let mut list = id == hash;
    if !list {
        let id = rd(c, widget, 0x38);
        let hash = call(c, STR_HASH, &[0x0046_4790])?;
        list = id == hash;
    }
    if list {
        return call0(c, NET_FE_STATE_FILL_YES_NO_LIST, &[this, widget, 1]);
    }
    let id = rd(c, widget, 0x38);
    let hash = call(c, STR_HASH, &[0x0046_47a8])?;
    if id != hash {
        return Ok(());
    }
    if rd(c, this, step1::ONLINE) != 0 {
        widget_call(c, widget, 200, 1)?;
        widget_call(c, widget, 64, 1)?;
    } else {
        let text = call(c, STR_HASH, &[0x0046_31d8])?;
        call(c, UI_TEXT_SET_TEXT_ID, &[widget, text])?;
    }
    wr(c, this, step1::CONFIRM, widget);
    Ok(())
}

/// The list answer a yes/no list stores in the field record.
fn store_list_answer(c: &mut Cpu, this: u64, list: u64, field: u32) -> Flow {
    let value = call(c, UI_LIST_BOX_GET_SELECTED_VALUE, &[list])?;
    let record = rd(c, this, step1::FIELDS);
    wr(c, record, field, (value == 1) as u64);
    Ok(())
}

/// One text field's keyboard: the screen object `object_key`, the keyboard title `title_key`,
/// the field's current value, then the keyboard's key set.
#[allow(clippy::too_many_arguments)]
fn open_field_keyboard(
    c: &mut Cpu,
    this: u64,
    object_key: u32,
    title_key: u32,
    field: u32,
    kind: u64,
    id: u64,
    limit: u64,
    extra: bool,
) -> Flow {
    let name = call(c, STR_HASH, &[object_key as u64])?;
    let screen = rd(c, this, step1::SCREEN);
    let object = call(c, UI_SCREEN_FIND_OBJECT, &[screen, name])?;
    if object == 0 {
        return Ok(());
    }
    let title = call(c, STR_HASH, &[title_key as u64])?;
    let record = rd(c, this, step1::FIELDS);
    let value = rd(c, record, field);
    call(
        c,
        NET_FE_STATE_OPEN_KEYBOARD_TEXT_ID,
        &[this, object, title, value, kind, id, limit],
    )?;
    if extra {
        let keyboard = rd(c, this, step1::KEYBOARD);
        wr(c, keyboard, 88, 1);
        let keyboard = rd(c, this, step1::KEYBOARD);
        call(c, KEYBOARD_SET_KEY_ENABLED, &[keyboard, 75, 1, 2])?;
    }
    let keyboard = rd(c, this, step1::KEYBOARD);
    call0(c, KEYBOARD_SET_KEY_ENABLED, &[keyboard, 53, 0, 2])
}

pub fn step1_on_widget_action(c: &mut Cpu, this: u64, widget: u64, message: u64) -> Flow {
    let index = (message as u32).wrapping_sub(5);
    if index >= 10 {
        return call0(c, NET_FE_STATE_ON_WIDGET_ACTION, &[this, widget, message]);
    }
    match index + 5 {
        // List selection changed.
        9 => {
            let id = rd(c, widget, 0x38);
            let hash = call(c, STR_HASH, &[0x0046_4780])?;
            if id == hash && widget != 0 {
                store_list_answer(c, this, widget, fields::INFORM)?;
            }
            let id = rd(c, widget, 0x38);
            let hash = call(c, STR_HASH, &[0x0046_4790])?;
            if id == hash && widget != 0 {
                store_list_answer(c, this, widget, fields::SHARE_INFO)?;
            }
            Ok(())
        }
        // A button was accepted.
        5 => {
            let id = rd(c, widget, 0x38);
            let hash = call(c, STR_HASH, &[0x0046_4768])?;
            if id == hash {
                return open_field_keyboard(
                    c,
                    this,
                    0x0046_2b88,
                    0x0046_47b8,
                    fields::NAME,
                    0,
                    10,
                    16,
                    true,
                );
            }
            let id = rd(c, widget, 0x38);
            let hash = call(c, STR_HASH, &[0x0046_47d0])?;
            if id == hash {
                return open_field_keyboard(
                    c,
                    this,
                    0x0046_2ba0,
                    0x0046_2d00,
                    fields::PASSWORD,
                    1,
                    11,
                    16,
                    false,
                );
            }
            let id = rd(c, widget, 0x38);
            let hash = call(c, STR_HASH, &[0x0046_47e0])?;
            if id == hash {
                return open_field_keyboard(
                    c,
                    this,
                    0x0046_47f8,
                    0x0046_4810,
                    fields::CONFIRM_PASSWORD,
                    1,
                    12,
                    16,
                    false,
                );
            }
            let id = rd(c, widget, 0x38);
            let hash = call(c, STR_HASH, &[0x0046_4828])?;
            if id == hash {
                return open_field_keyboard(
                    c,
                    this,
                    0x0046_4838,
                    0x0046_2cd0,
                    fields::EMAIL,
                    0,
                    13,
                    50,
                    false,
                );
            }
            let id = rd(c, widget, 0x38);
            let hash = call(c, STR_HASH, &[0x0046_47a8])?;
            if id != hash {
                return Ok(());
            }
            let valid = call(c, STEP1_VALIDATE_FIELDS, &[this])?;
            if valid == 0 {
                return Ok(());
            }
            if rd(c, this, step1::ONLINE) != 0 {
                let step = call(c, EA_MEM_ALLOC_NAMED, &[1760, 0x0046_4848, 0, 0])?;
                let engine = rd(c, this, step1::UI_ENGINE);
                let next = call(c, STEP2_CTOR, &[step, engine])?;
                call0(c, NET_FE_STATE_GOTO_NEXT_STATE, &[this, next])
            } else {
                call0(c, STEP1_SUBMIT_EDITS, &[this])
            }
        }
        // Back: online it asks the account-memory popup, offline it returns to persona selection.
        6 => {
            if rd(c, this, step1::ONLINE) != 0 {
                let state = call(c, EA_MEM_ALLOC_NAMED, &[2832, 0x0046_2d10, 0, 0])?;
                let engine = rd(c, this, step1::UI_ENGINE);
                let state = call(c, ACCOUNT_MEM_CTOR, &[state, engine, this, 0, 0, 0])?;
                wr(c, state, 0x18, 0x832);
                let screen = rd(c, this, step1::SCREEN);
                let owner = rd(c, screen, 208);
                let states = rd(c, owner, 16);
                call0(c, UI_STATE_PUSH_POPUP, &[sx(at(states, 24)), state])
            } else {
                call(c, STEP1_RESTORE_ACCOUNT_INFO, &[this])?;
                let persona = call(c, EA_MEM_ALLOC_NAMED, &[1752, 0x0046_2d68, 0, 0])?;
                let engine = rd(c, this, step1::UI_ENGINE);
                let next = call(c, SELECT_PERSONA_CTOR, &[persona, engine])?;
                call0(c, NET_FE_STATE_GOTO_NEXT_STATE, &[this, next])
            }
        }
        8 => {
            let state = call(c, EA_MEM_ALLOC_NAMED, &[1756, 0x0046_4860, 256, 0])?;
            let engine = rd(c, this, step1::UI_ENGINE);
            let agreement = call(c, ONLINE_AGREEMENT_CTOR, &[state, engine])?;
            let online = rd(c, this, step1::ONLINE);
            wr(c, agreement, 0x18, if online != 0 { 20 } else { 21 });
            call0(c, NET_FE_STATE_GOTO_NEXT_STATE, &[this, agreement])
        }
        13 => {
            call(c, STEP1_ON_KEYBOARD_DONE, &[this])?;
            refresh_confirm(c, this)
        }
        14 => Ok(()),
        _ => call0(c, NET_FE_STATE_ON_WIDGET_ACTION, &[this, widget, message]),
    }
}

/// The help popup's button count and texts (`menu` is the popup's help panel).
pub fn step1_fill_help_popup(c: &mut Cpu, menu: u64) -> Flow {
    call(c, HELP_POPUP_SET_NUM_BUTTONS, &[menu, 5])?;
    let hash = call(c, STR_HASH, &[0x0046_48a8])?;
    wr(c, menu, 84, hash);
    for (index, key) in [0x0046_48c8u32, 0x0046_48e0, 0x0046_48f8]
        .into_iter()
        .enumerate()
    {
        let hash = call(c, STR_HASH, &[key as u64])?;
        call(c, HELP_POPUP_SET_BODY_TEXT, &[menu, index as u64, hash])?;
    }
    for (index, key, argument) in [
        (0u64, 0x0045_fe60u32, 3u64),
        (1, 0x0045_fe40, 4),
        (2, 0x0046_2c50, 0),
        (3, 0x0046_14e8, 1),
        (4, 0x0046_4910, 2),
    ] {
        let hash = call(c, STR_HASH, &[key as u64])?;
        call(
            c,
            HELP_POPUP_SET_BUTTON_HELP,
            &[menu, index, hash, argument],
        )?;
    }
    let hash = call(c, STR_HASH, &[0x0046_4930])?;
    wr(c, menu, 100, hash);
    Ok(())
}

pub fn step1_on_save_account_answer(c: &mut Cpu, this: u64, child: u64, kind: u64) -> Flow {
    match kind {
        16 | 20 => {
            let persona = call(c, EA_MEM_ALLOC_NAMED, &[1752, 0x0046_2d68, 0, 0])?;
            let engine = rd(c, this, step1::UI_ENGINE);
            let next = call(c, SELECT_PERSONA_CTOR, &[persona, engine])?;
            call0(c, NET_FE_STATE_GOTO_NEXT_STATE, &[this, next])
        }
        15 => {
            call(c, NET_FE_STATE_ON_CHILD_EVENT, &[this, child, 15])?;
            let state = call(c, EA_MEM_ALLOC_NAMED, &[2832, 0x0046_2d10, 0, 0])?;
            let record = rd(c, this, step1::FIELDS);
            let engine = rd(c, this, step1::UI_ENGINE);
            let password = rd(c, record, fields::PASSWORD);
            let name = rd(c, record, fields::NAME);
            let state = call(
                c,
                ACCOUNT_MEM_CTOR,
                &[state, engine, this, 1, name, password],
            )?;
            wr(c, state, 0x18, 0x82c);
            let screen = rd(c, this, step1::SCREEN);
            let owner = rd(c, screen, 208);
            let states = rd(c, owner, 16);
            call0(c, UI_STATE_PUSH_POPUP, &[sx(at(states, 24)), state])
        }
        _ => call0(c, NET_FE_STATE_ON_CHILD_EVENT, &[this, child, kind]),
    }
}

/// The head every two-option popup of these states shares: two options, the message `key`, then
/// the OK/Cancel option texts.
fn prepare_two_option_popup(c: &mut Cpu, popup: u64, key: u32) -> Flow {
    let config = sx(at(popup, 188));
    wr(c, popup, 188, 2);
    let message = call(c, STR_HASH, &[key as u64])?;
    wr(c, popup, 192, 3);
    wr(c, popup, 196, message);
    let first = call(c, STR_HASH, &[0x0045_dcc8])?;
    call(c, POPUP_CONFIRM_SET_OPTION_TEXT_ID, &[config, 0, first])?;
    let second = call(c, STR_HASH, &[0x0045_fcd8])?;
    call(c, POPUP_CONFIRM_SET_OPTION_TEXT_ID, &[config, 1, second])?;
    Ok(())
}

/// The "discard the changes?" popup of the account editor: two options and the event id 0x81e.
fn show_discard_popup(c: &mut Cpu, this: u64, popup: u64) -> Flow {
    prepare_two_option_popup(c, popup, 0x0046_2d80)?;
    wr(c, popup, 360, 0);
    wr(c, popup, 356, 0);
    wr(c, popup, 336, 0x81e);
    call0(c, NET_FE_STATE_SHOW_POPUP, &[this, popup])
}

pub fn step1_on_edit_done_popup_event(c: &mut Cpu, this: u64, child: u64, message: u64) -> Flow {
    let index = (message as u32).wrapping_sub(15);
    if index >= 8 {
        return call0(c, NET_FE_STATE_ON_CHILD_EVENT, &[this, child, message]);
    }
    match index + 15 {
        15 | 16 | 20 => {
            wr(c, this, step1::EDIT_DONE, 0);
            call0(c, NET_FE_STATE_ON_CHILD_EVENT, &[this, child, message])
        }
        17 => {
            wr(c, this, step1::EDIT_DONE, 1);
            call0(c, NET_FE_STATE_ON_CHILD_EVENT, &[this, child, message])
        }
        22 => {
            if rd(c, this, step1::EDIT_DONE) != 0 {
                call(c, NET_FE_STATE_ON_CHILD_EVENT, &[this, child, message])?;
                let popup = call(c, NET_FE_STATE_GET_POPUP, &[this])?;
                show_discard_popup(c, this, popup)?;
            } else {
                let persona = call(c, EA_MEM_ALLOC_NAMED, &[1752, 0x0046_2d68, 0, 0])?;
                let engine = rd(c, this, step1::UI_ENGINE);
                let next = call(c, SELECT_PERSONA_CTOR, &[persona, engine])?;
                call(c, NET_FE_STATE_GOTO_NEXT_STATE, &[this, next])?;
            }
            wr(c, this, step1::EDIT_DONE, 0);
            Ok(())
        }
        _ => call0(c, NET_FE_STATE_ON_CHILD_EVENT, &[this, child, message]),
    }
}

pub fn step1_on_child_event(c: &mut Cpu, this: u64, child: u64, message: u64) -> Flow {
    let id = rd(c, child, 0x18);
    if id == 2078 {
        call0(c, STEP1_ON_SAVE_ACCOUNT_ANSWER, &[this, child, message])
    } else if id == 2092 {
        call0(c, STEP1_ON_EDIT_DONE_POPUP_EVENT, &[this, child, message])
    } else {
        call0(c, NET_FE_STATE_ON_CHILD_EVENT, &[this, child, message])
    }
}

pub fn step1_on_net_event(c: &mut Cpu, this: u64, event: u64, a2: u64) -> Result<u64, Unwound> {
    if event != 0xce {
        return call(c, NET_FE_STATE_HANDLE_NET_EVENT, &[this, event, a2]);
    }
    let popup = call(c, NET_FE_STATE_GET_POPUP, &[this])?;
    show_discard_popup(c, this, popup)?;
    Ok(u64::MAX)
}

pub fn step1_all_fields_filled(c: &mut Cpu, this: u64) -> u64 {
    let record = rd(c, this, step1::FIELDS);
    for field in [
        fields::NAME,
        fields::PASSWORD,
        fields::CONFIRM_PASSWORD,
        fields::EMAIL,
    ] {
        let string = rd(c, record, field);
        if c.lw(at(string, 0).wrapping_sub(8)) == 0 {
            return 0;
        }
    }
    1
}

/// The screen object `object_key` names, or 0.
fn find_object(c: &mut Cpu, this: u64, object_key: u32) -> Result<u64, Unwound> {
    let hash = call(c, STR_HASH, &[object_key as u64])?;
    let screen = rd(c, this, step1::SCREEN);
    call(c, UI_SCREEN_FIND_OBJECT, &[screen, hash])
}

pub fn step1_set_account_name_text(c: &mut Cpu, this: u64) -> Flow {
    let text = find_object(c, this, 0x0046_2b88)?;
    if text != 0 {
        let record = rd(c, this, step1::FIELDS);
        let name = rd(c, record, fields::NAME);
        call(c, UI_TEXT_SET_STRING, &[text, name])?;
    }
    Ok(())
}

/// A masked password field: the mask text of the field string, shown in `text`.
fn set_masked_text(c: &mut Cpu, this: u64, object_key: u32, field: u32) -> Flow {
    let text = find_object(c, this, object_key)?;
    if text != 0 {
        let record = rd(c, this, step1::FIELDS);
        let string = rd(c, record, field);
        call(c, NET_FE_STATE_MAKE_PASSWORD_MASK, &[this, string])?;
        call(
            c,
            UI_TEXT_SET_STRING,
            &[text, sx(at(this, step1::MASK_TEXT))],
        )?;
    }
    Ok(())
}

pub fn step1_set_password_text(c: &mut Cpu, this: u64) -> Flow {
    set_masked_text(c, this, 0x0046_2ba0, fields::PASSWORD)
}

pub fn step1_set_confirm_password_text(c: &mut Cpu, this: u64) -> Flow {
    set_masked_text(c, this, 0x0046_47f8, fields::CONFIRM_PASSWORD)
}

pub fn step1_set_email_text(c: &mut Cpu, this: u64) -> Flow {
    let text = find_object(c, this, 0x0046_4838)?;
    if text == 0 {
        return Ok(());
    }
    let record = rd(c, this, step1::FIELDS);
    let email = rd(c, record, fields::EMAIL);
    if c.lw(at(email, 0).wrapping_sub(8)) == 0 {
        return Ok(());
    }
    call0(c, STEP1_SET_TRUNCATED_TEXT, &[this, text, email])
}

/// A yes/no list's selection from the stored answer: the list finds the item for the value and
/// reports its index through a byte the callee writes.
fn set_list_selection(c: &mut Cpu, this: u64, object_key: u32, field: u32) -> Flow {
    let list = find_object(c, this, object_key)?;
    if list == 0 {
        return Ok(());
    }
    let record = rd(c, this, step1::FIELDS);
    let value = rd(c, record, field);
    let selected = lend(c, 0x10, |c, index| -> Result<u64, Unwound> {
        c.sb(index, 0);
        call(
            c,
            UI_LIST_BOX_FIND_ITEM_BY_VALUE,
            &[list, (value != 0) as u64, sx(index)],
        )?;
        Ok(c.lbu(index))
    })?;
    call0(c, UI_LIST_BOX_SET_SELECTION, &[list, selected])
}

pub fn step1_set_inform_selection(c: &mut Cpu, this: u64) -> Flow {
    set_list_selection(c, this, 0x0046_4780, fields::INFORM)
}

pub fn step1_set_share_info_selection(c: &mut Cpu, this: u64) -> Flow {
    set_list_selection(c, this, 0x0046_4790, fields::SHARE_INFO)
}

/// The keyboard's text (at +116 of the keyboard popup) goes into the field the keyboard edited.
pub fn step1_on_keyboard_done(c: &mut Cpu, this: u64) -> Flow {
    let keyboard = rd(c, this, step1::KEYBOARD);
    let kind = rd(c, keyboard, 0x18);
    match kind {
        10 => {
            let widget = rd(c, this, step1::TEXT_WIDGET);
            if widget != 0 {
                call(c, UI_TEXT_SET_STRING, &[widget, sx(at(keyboard, 116))])?;
            }
            store_keyboard_text(c, this, fields::NAME)
        }
        11 | 12 => {
            let widget = rd(c, this, step1::TEXT_WIDGET);
            if widget != 0 {
                call(
                    c,
                    NET_FE_STATE_MAKE_PASSWORD_MASK,
                    &[this, sx(at(keyboard, 116))],
                )?;
                let widget = rd(c, this, step1::TEXT_WIDGET);
                call(
                    c,
                    UI_TEXT_SET_STRING,
                    &[widget, sx(at(this, step1::MASK_TEXT))],
                )?;
            }
            store_keyboard_text(
                c,
                this,
                if kind == 11 {
                    fields::PASSWORD
                } else {
                    fields::CONFIRM_PASSWORD
                },
            )
        }
        13 => {
            store_keyboard_text(c, this, fields::EMAIL)?;
            let record = rd(c, this, step1::FIELDS);
            let email = rd(c, record, fields::EMAIL);
            if c.lw(at(email, 0).wrapping_sub(8)) != 0 {
                let widget = rd(c, this, step1::TEXT_WIDGET);
                call(c, STEP1_SET_TRUNCATED_TEXT, &[this, widget, email])?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// `fields[field] = keyboard text`.
fn store_keyboard_text(c: &mut Cpu, this: u64, field: u32) -> Flow {
    let keyboard = rd(c, this, step1::KEYBOARD);
    let record = rd(c, this, step1::FIELDS);
    call0(
        c,
        BX_STRING_ASSIGN_CSTR,
        &[sx(at(record, field)), sx(at(keyboard, 116))],
    )
}

pub const BX_STRING_ASSIGN: u32 = 0x0031_8448;
pub const BX_STRING_RELEASE: u32 = 0x0031_80b8;
pub const LOBBY_EDIT_ACCOUNT: u32 = 0x0025_bf18;
pub const UI_TEXT_GET_FONT: u32 = 0x003a_04f0;
pub const FONT_MEASURE_TEXT: u32 = 0x0039_1fb0;
/// The ASCII ellipsis appended to a truncated text.
pub const ELLIPSIS: u32 = 0x004a_1bd0;

/// The bytes of the guest C string at `at`, up to its NUL.
fn bytes_at(c: &mut Cpu, at: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    loop {
        let byte = c.lbu(at.wrapping_add(bytes.len() as u32)) as u8;
        if byte == 0 || bytes.len() >= 0x400 {
            return bytes;
        }
        bytes.push(byte);
    }
}

/// `Font_MeasureText(font, bytes, out, 0)` with the text's font and the font's scaled size
/// (`+0x38`/`+0x3c`) as the scale: the right edge `x1` of the measured rectangle (the only edge
/// the fitting loop reads), the rectangle itself an owned value.
fn measure_right_edge(c: &mut Cpu, text: u64, bytes: &[u8]) -> Result<FpuF32, Unwound> {
    let font = call(c, UI_TEXT_GET_FONT, &[text])?;
    let [scale_x, scale_y] = read_font(c, font as u32, |f| f.scale.map(|v| FpuF32(v.to_bits())));
    c.f[12] = scale_x.0;
    c.f[13] = scale_y.0;
    let (rectangle, _) = ssx3_game_render::text_draw::measure_bytes_value(
        c,
        font as u32,
        bytes,
        false,
        [scale_x, scale_y],
    );
    Ok(rectangle[2])
}

/// Fit `string` into the text widget `text`: measure it with the widget's font at the widget's
/// scale, cut characters off the end while the text plus an ellipsis is wider than the widget,
/// and set the (possibly cut) string. The copy of the string and the measured rectangles are
/// owned values; the only guest scratch is the size vector the widget's `getSize` virtual slot
/// fills (a real boundary: the lent buffer is read back after the call, an ABI view).
fn truncate_text_to_fit(c: &mut Cpu, entry: u32, text: u64, string: u64) -> Flow {
    let table = rd(c, text, 8) as u32;
    let scale_x = FpuF32(c.lwu(at(text, 80)) as u32);
    let scale_y = FpuF32(c.lwu(at(text, 84)) as u32);
    let delta = c.lh(table.wrapping_add(160));
    let method = c.lw(table.wrapping_add(164)) as u32;
    let size_x = lend(c, 0x10, |c, size| -> Result<FpuF32, Unwound> {
        call(c, method, &[sx(at(text, delta as u32)), sx(size)])?;
        Ok(FpuF32(c.lwu(size) as u32))
    })?;
    let font = call(c, UI_TEXT_GET_FONT, &[text])?;
    with_font(c, font as u32, |f| {
        f.scale[0] = f32::from_bits((FpuF32(f.base_scale[0].to_bits()) * scale_x).0);
        f.scale[1] = f32::from_bits((FpuF32(f.base_scale[1].to_bits()) * scale_y).0);
    });
    let length = call(c, STRLEN, &[string])?;
    let mut last = sx((length as u32).wrapping_sub(1));
    let original = bytes_at(c, string as u32);
    let mut copy = original.clone();
    let ellipsis = bytes_at(c, ELLIPSIS);
    let ellipsis_edge = measure_right_edge(c, text, &ellipsis)?;
    let mut measured = measure_right_edge(c, text, &copy)?;
    let mut cut = false;
    loop {
        let available = size_x - ellipsis_edge;
        if !abi::c_lt_s(c, available, measured) {
            break;
        }
        cut = true;
        if (last as i64) < 0 {
            (c.hooks.fatal)(c, entry, "text cannot be cut to fit");
            return Err(Unwound);
        }
        copy.truncate(last as usize);
        last = sx((last as u32).wrapping_sub(1));
        measured = measure_right_edge(c, text, &copy)?;
    }
    if cut {
        copy.extend_from_slice(&ellipsis);
        copy.push(0);
        // The cut text is an owned value; it is lent as a C string to the one setter.
        lend(c, 0x90, |c, buffer| {
            for (offset, &byte) in copy.iter().enumerate() {
                c.sb(buffer.wrapping_add(32 + offset as u32), u64::from(byte));
            }
            call0(c, UI_TEXT_SET_STRING, &[text, sx(buffer.wrapping_add(32))])
        })
    } else {
        call0(c, UI_TEXT_SET_STRING, &[text, string])
    }
}

pub fn step1_set_truncated_text(c: &mut Cpu, text: u64, string: u64) -> Flow {
    truncate_text_to_fit(c, STEP1_SET_TRUNCATED_TEXT, text, string)
}

/// A one-option popup: the message `key`, the "OK" title and the event id `id`.
fn single_option_popup(c: &mut Cpu, this: u64, key: u32, id: u64) -> Flow {
    let popup = call(c, NET_FE_STATE_GET_POPUP, &[this])?;
    wr(c, popup, 188, 1);
    let message = call(c, STR_HASH, &[key as u64])?;
    wr(c, popup, 192, 3);
    wr(c, popup, 196, message);
    let title = call(c, STR_HASH, &[0x0046_1618])?;
    call(
        c,
        POPUP_CONFIRM_SET_OPTION_TEXT_ID,
        &[sx(at(popup, 188)), 0, title],
    )?;
    wr(c, popup, 336, id);
    call0(c, NET_FE_STATE_SHOW_POPUP, &[this, popup])
}

/// A "field is invalid" popup of the account editor.
fn field_error_popup(c: &mut Cpu, this: u64, key: u32) -> Flow {
    single_option_popup(c, this, key, 0x80d)
}

// The validators once wrapped their popups in a `cFEPopupConfirm` configuration object (a
// 0xd0-byte guest local: `CfgCtor` before, `CfgDtor(object, 2)` after). Nothing else ever touched
// it: the popups are built on the state's own popup object, and the constructor and the
// non-freeing destructor write only that local, so the native bodies have no such object.

pub fn step1_validate_email(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    let mut valid = 1;
    let record = rd(c, this, step1::FIELDS);
    let email = rd(c, record, fields::EMAIL);
    let length = call(c, STRLEN, &[email])?;
    if length == 0 {
        field_error_popup(c, this, 0x0046_2bf0)?;
        valid = 0;
    }
    if (length as i64) < 7 {
        field_error_popup(c, this, 0x0046_24d0)?;
        valid = 0;
    } else {
        let record = rd(c, this, step1::FIELDS);
        let email = rd(c, record, fields::EMAIL);
        if call(c, STEP1_IS_EMAIL_FORMAT_VALID, &[this, email])? == 0 {
            field_error_popup(c, this, 0x0046_4960)?;
            valid = 0;
        }
    }
    Ok(valid)
}

/// An address needs an `@` and a `.` somewhere in it.
pub fn step1_is_email_format_valid(c: &mut Cpu, _this: u64, email: u64) -> Result<u64, Unwound> {
    let length = call(c, STRLEN, &[email])? as i64;
    let mut at_sign = false;
    let mut dot = false;
    let mut index = 0i64;
    while index < length {
        let character = c.lb(at(email, 0).wrapping_add(index as u32)) as i64;
        if character == 64 {
            at_sign = true;
        } else if character == 0x2e {
            dot = true;
        }
        index += 1;
    }
    Ok((at_sign && dot) as u64)
}

/// `lo <= value <= hi` as signed bytes.
pub fn step1_char_in_range(value: u64, lo: u64, hi: u64) -> u64 {
    let (value, lo, hi) = (value as u8 as i8, lo as u8 as i8, hi as u8 as i8);
    (value >= lo && value <= hi) as u64
}

pub fn step1_validate_account_name(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    let mut valid = 1;
    let record = rd(c, this, step1::FIELDS);
    let name = rd(c, record, fields::NAME);
    let length = call(c, STRLEN, &[name])?;
    if length == 0 {
        field_error_popup(c, this, 0x0046_2bd0)?;
        return Ok(0);
    }
    if (length as u32).wrapping_sub(4) >= 13 {
        field_error_popup(c, this, 0x0046_24b0)?;
        return Ok(0);
    }
    let record = rd(c, this, step1::FIELDS);
    let name = rd(c, record, fields::NAME);
    let first = c.lb(at(name, 0)) as i64;
    if (49..57).contains(&first) {
        field_error_popup(c, this, 0x0046_4978)?;
        return Ok(0);
    }
    let mut index = 0u32;
    while (index as i64) < (length as i64) {
        let record = rd(c, this, step1::FIELDS);
        let name = rd(c, record, fields::NAME);
        let character = c.lb(at(name, 0).wrapping_add(index));
        if character != 32 {
            let mut accepted = false;
            for (lo, hi) in [(48u64, 57u64), (97, 122), (65, 90)] {
                if call(c, STEP1_CHAR_IN_RANGE, &[this, character, lo, hi])? != 0 {
                    accepted = true;
                    break;
                }
            }
            if !accepted {
                field_error_popup(c, this, 0x0046_4978)?;
                valid = 0;
                break;
            }
        }
        index += 1;
    }
    Ok(valid)
}

pub fn step1_validate_password(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    let record = rd(c, this, step1::FIELDS);
    let password = rd(c, record, fields::PASSWORD);
    let length = call(c, STRLEN, &[password])?;
    if length == 0 {
        field_error_popup(c, this, 0x0046_2bb0)?;
        return Ok(0);
    }
    if (length as u32).wrapping_sub(4) >= 13 {
        field_error_popup(c, this, 0x0046_4998)?;
        return Ok(0);
    }
    let record = rd(c, this, step1::FIELDS);
    let confirm = rd(c, record, fields::CONFIRM_PASSWORD);
    let password = rd(c, record, fields::PASSWORD);
    if call(c, STRCMP, &[password, confirm])? != 0 {
        field_error_popup(c, this, 0x0046_49b8)?;
        return Ok(0);
    }
    Ok(1)
}

pub fn step1_validate_fields(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    let mut valid = 0;
    if call(c, STEP1_VALIDATE_ACCOUNT_NAME, &[this])? != 0 {
        valid = (call(c, STEP1_VALIDATE_PASSWORD, &[this])? != 0) as u64;
    }
    if valid != 0 {
        valid = (call(c, STEP1_VALIDATE_EMAIL, &[this])? != 0) as u64;
    }
    Ok(valid)
}

/// The editor's backups of the three strings and the two list answers (offline), released
/// (online); the change flags of the field record are cleared.
pub fn step1_backup_account_info(c: &mut Cpu, this: u64) -> Flow {
    let online = rd(c, this, step1::ONLINE);
    if online == 0 {
        for (backup, field) in [
            (1748u32, fields::PASSWORD),
            (1752, fields::CONFIRM_PASSWORD),
            (1756, fields::EMAIL),
        ] {
            let record = rd(c, this, step1::FIELDS);
            call(
                c,
                BX_STRING_ASSIGN,
                &[sx(at(this, backup)), sx(at(record, field))],
            )?;
        }
        let record = rd(c, this, step1::FIELDS);
        let inform = rd(c, record, fields::INFORM);
        wr(c, this, 1760, inform);
        let share = rd(c, record, fields::SHARE_INFO);
        wr(c, this, 1764, share);
    } else {
        for backup in [1748u32, 1752, 1756] {
            call(c, BX_STRING_RELEASE, &[sx(at(this, backup))])?;
        }
    }
    let record = rd(c, this, step1::FIELDS);
    wr(c, record, 76, 0);
    let record = rd(c, this, step1::FIELDS);
    wr(c, record, 68, 0);
    let record = rd(c, this, step1::FIELDS);
    wr(c, record, 72, 0);
    Ok(())
}

pub fn step1_restore_account_info(c: &mut Cpu, this: u64) -> Flow {
    for (backup, field) in [
        (1748u32, fields::PASSWORD),
        (1752, fields::CONFIRM_PASSWORD),
        (1756, fields::EMAIL),
    ] {
        let record = rd(c, this, step1::FIELDS);
        call(
            c,
            BX_STRING_ASSIGN,
            &[sx(at(record, field)), sx(at(this, backup))],
        )?;
    }
    let inform = rd(c, this, 1760);
    let record = rd(c, this, step1::FIELDS);
    wr(c, record, fields::INFORM, inform);
    let share = rd(c, this, 1764);
    let record = rd(c, this, step1::FIELDS);
    wr(c, record, fields::SHARE_INFO, share);
    Ok(())
}

pub fn step1_submit_edits(c: &mut Cpu, this: u64) -> Flow {
    call(c, STEP1_DETECT_CHANGES, &[this])?;
    let record = rd(c, this, step1::FIELDS);
    let changed = rd(c, record, 76) != 0 || rd(c, record, 68) != 0 || rd(c, record, 72) != 0;
    if !changed {
        let persona = call(c, EA_MEM_ALLOC_NAMED, &[1752, 0x0046_2d68, 0, 0])?;
        let engine = rd(c, this, step1::UI_ENGINE);
        let next = call(c, SELECT_PERSONA_CTOR, &[persona, engine])?;
        return call0(c, NET_FE_STATE_GOTO_NEXT_STATE, &[this, next]);
    }
    let popup = call(c, NET_FE_STATE_GET_POPUP, &[this])?;
    wr(c, popup, 188, 0);
    let message = call(c, STR_HASH, &[0x0046_49d8])?;
    wr(c, popup, 356, 0);
    wr(c, popup, 196, message);
    wr(c, popup, 192, 3);
    wr(c, popup, 336, 0x81d);
    call(c, NET_FE_STATE_SHOW_POPUP, &[this, popup])?;
    let record = rd(c, this, step1::FIELDS);
    let lobby = c.lw(global(c, -200));
    call0(c, LOBBY_EDIT_ACCOUNT, &[lobby, record])
}

pub fn step1_detect_changes(c: &mut Cpu, this: u64) -> Flow {
    // Strings: the record's value against its backup; the first difference sets its flag.
    for (field, backup, flag) in [
        (fields::PASSWORD, 1748u32, 68u32),
        (fields::EMAIL, 1756, 76),
    ] {
        let record = rd(c, this, step1::FIELDS);
        let current = rd(c, record, field);
        let saved = rd(c, this, backup);
        if call(c, STRCMP, &[current, saved])? != 0 {
            let record = rd(c, this, step1::FIELDS);
            wr(c, record, flag, 1);
        }
    }
    let record = rd(c, this, step1::FIELDS);
    let saved_inform = rd(c, this, 1760);
    let inform = rd(c, record, fields::INFORM);
    if inform != saved_inform {
        wr(c, record, 72, 1);
    } else {
        let saved_share = rd(c, this, 1764);
        let share = rd(c, record, fields::SHARE_INFO);
        if share != saved_share {
            wr(c, record, 72, 1);
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- cFEStateNetSSXWorld

pub const SSX_WORLD_VTABLE: u32 = 0x0046_aa18;
pub const NET_NEWS_CTOR: u32 = 0x001c_5018;
pub const QUICK_MESSAGES_CTOR: u32 = 0x001c_20f8;
pub const OPTIONS_CTOR: u32 = 0x0018_87a0;
pub const ONLINE_MAIN_MENU_CTOR: u32 = 0x001b_fbb8;

/// The state base fields the world and message states read.
pub mod net_state {
    pub const VTABLE: u32 = 0x08;
    pub const KIND: u32 = 0x0c;
    pub const UI_ENGINE: u32 = 0x10;
    pub const FLAGS: u32 = 0x1c;
    pub const SCREEN: u32 = 0x40;
}

pub fn ssx_world_ctor(c: &mut Cpu, this: u64, ui: u64) -> Result<u64, Unwound> {
    call(c, NET_FE_STATE_CTOR, &[this, ui, 0])?;
    wr(c, this, net_state::KIND, 74);
    wr(c, this, net_state::VTABLE, SSX_WORLD_VTABLE as u64);
    Ok(this)
}

pub fn ssx_world_init(c: &mut Cpu, this: u64) -> Flow {
    let engine = rd(c, this, net_state::UI_ENGINE);
    let name = call(c, STR_HASH, &[0x0046_5a38])?;
    let screen = call(c, UI_ENGINE_CREATE_SCREEN, &[engine, this, name, 0])?;
    wr(c, this, net_state::SCREEN, screen);
    if screen != 0 {
        call(c, UI_SCREEN_START_THREAD, &[screen, 0, 0])?;
    }
    let lobby = c.lw(global(c, -200));
    if rd(c, lobby, 0) == 0 {
        call(c, NET_FE_STATE_SHOW_DISCONNECTED_POPUP, &[this])?;
    }
    Ok(())
}

pub fn ssx_world_update(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    call(c, NET_FE_STATE_UPDATE, &[this])
}

pub fn ssx_world_fill_help_popup(c: &mut Cpu, popup: u64) -> Flow {
    call(c, HELP_POPUP_SET_NUM_BUTTONS, &[popup, 4])?;
    let hash = call(c, STR_HASH, &[0x0046_5a48])?;
    wr(c, popup, 84, hash);
    let hash = call(c, STR_HASH, &[0x0046_5a60])?;
    call(c, HELP_POPUP_SET_BODY_TEXT, &[popup, 0, hash])?;
    for (index, key, argument) in [
        (0u64, 0x0045_fe60u32, 3u64),
        (1, 0x0046_2c50, 0),
        (2, 0x0046_1458, 2),
        (3, 0x0046_14e8, 1),
    ] {
        let hash = call(c, STR_HASH, &[key as u64])?;
        call(
            c,
            HELP_POPUP_SET_BUTTON_HELP,
            &[popup, index, hash, argument],
        )?;
    }
    Ok(())
}

/// The world menu's items carry the entry they open in their value field (+0x18).
pub fn ssx_world_on_widget_created(c: &mut Cpu, widget: u64) -> Flow {
    for (key, value) in [
        (0x0046_5a80u32, 0u64),
        (0x0046_5a90, 1),
        (0x0046_5aa8, 2),
        (0x0046_5ac0, 3),
    ] {
        let id = rd(c, widget, 0x38);
        let hash = call(c, STR_HASH, &[key as u64])?;
        if id == hash {
            wr(c, widget, 0x18, value);
            return Ok(());
        }
    }
    Ok(())
}

/// Push the state `ctor` builds from a fresh allocation: the net state's next-state call.
fn goto_new_state(
    c: &mut Cpu,
    this: u64,
    size: u64,
    name: u32,
    alignment: u64,
    ctor: u32,
) -> Result<u64, Unwound> {
    let state = call(c, EA_MEM_ALLOC_NAMED, &[size, name as u64, alignment, 0])?;
    let engine = rd(c, this, net_state::UI_ENGINE);
    call(c, ctor, &[state, engine])
}

/// A virtual call `fn(widget + delta, colour*)` of slot 11 (+88/+92) with a colour in a buffer.
fn set_widget_colour(c: &mut Cpu, widget: u64, colour: [u32; 4]) -> Flow {
    let table = rd(c, widget, 8) as u32;
    lend(c, 0x10, |c, buffer| {
        let delta = c.lh(table.wrapping_add(88));
        for (index, value) in colour.into_iter().enumerate() {
            c.sw(buffer.wrapping_add(4 * index as u32), value as u64);
        }
        let method = c.lw(table.wrapping_add(92)) as u32;
        call0(c, method, &[sx(at(widget, delta as u32)), sx(buffer)])
    })
}

pub fn ssx_world_on_widget_action(c: &mut Cpu, this: u64, widget: u64, message: u64) -> Flow {
    if widget == 0 {
        return Ok(());
    }
    let index = (message as u32).wrapping_sub(1);
    if index >= 8 {
        return call0(c, NET_FE_STATE_ON_WIDGET_ACTION, &[this, widget, message]);
    }
    match index + 1 {
        1 => set_widget_colour(c, widget, [0x3f80_0000; 4]),
        2 => set_widget_colour(c, widget, [0x3f80_0000, 0, 0, 0]),
        5 => {
            let entry = rd(c, widget, 0x18);
            match entry {
                0 => {
                    let next = goto_new_state(c, this, 1744, 0x0046_5ad0, 0, NET_NEWS_CTOR)?;
                    call0(c, NET_FE_STATE_GOTO_NEXT_STATE, &[this, next])
                }
                1 => {
                    let next = goto_new_state(c, this, 1788, 0x0046_5ae0, 0, QUICK_MESSAGES_CTOR)?;
                    call0(c, NET_FE_STATE_GOTO_NEXT_STATE, &[this, next])
                }
                2 => {
                    let next =
                        goto_new_state(c, this, 1756, 0x0046_4860, 256, ONLINE_AGREEMENT_CTOR)?;
                    wr(c, next, 0x18, 19);
                    call0(c, NET_FE_STATE_GOTO_NEXT_STATE, &[this, next])
                }
                3 => {
                    if rd(c, this, net_state::FLAGS) & 6 != 0 {
                        return Ok(());
                    }
                    let options = call(c, EA_MEM_ALLOC_NAMED, &[84, 0x0045_d698, 256, 0])?;
                    let engine = rd(c, this, net_state::UI_ENGINE);
                    let options = call(c, OPTIONS_CTOR, &[options, engine, 0])?;
                    let flags = rd(c, options, net_state::FLAGS);
                    wr(c, options, net_state::FLAGS, (flags & 0xffff_c0ff) | 0x100);
                    let engine = rd(c, this, net_state::UI_ENGINE);
                    call0(
                        c,
                        UI_STATE_SWITCH_IMMEDIATE,
                        &[sx(at(engine, 24)), options, 0, 0],
                    )
                }
                _ => Ok(()),
            }
        }
        6 => {
            let next = goto_new_state(c, this, 1744, 0x0045_ff28, 0, ONLINE_MAIN_MENU_CTOR)?;
            call0(c, NET_FE_STATE_GOTO_NEXT_STATE, &[this, next])
        }
        8 => {
            if rd(c, this, net_state::FLAGS) & 6 == 0 {
                call0(c, NET_FE_STATE_OPEN_MESSENGER, &[this])
            } else {
                Ok(())
            }
        }
        _ => call0(c, NET_FE_STATE_ON_WIDGET_ACTION, &[this, widget, message]),
    }
}

// ---------------------------------------------------------------- cFEStateNetQuickMessages

pub const QUICK_MESSAGES_VTABLE: u32 = 0x0046_a908;
pub const BE_LIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
pub const BE_LIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
pub const BE_OPTION_GET_QUICK_MESSAGE: u32 = 0x0014_f6a8;
pub const BE_OPTION_GET_QUICK_MESSAGE_KEY: u32 = 0x0014_f678;
pub const BE_OPTION_RESET_QUICK_MESSAGE: u32 = 0x0014_f6e8;
pub const BE_OPTION_RESET_QUICK_MESSAGES: u32 = 0x0014_f758;
pub const USTR_TO_ESCAPED_ASCII: u32 = 0x003d_cb20;
pub const BX_STRING_CTOR_CSTR: u32 = 0x0031_82d8;
pub const BX_STRING_APPEND_CSTR: u32 = 0x0031_8910;
pub const BX_STRING_DTOR: u32 = 0x0031_8260;
pub const BX_STRING_FORMAT: u32 = 0x0031_94a8;
pub const BX_STRING_CTOR_COPY: u32 = 0x0031_7fe8;
pub const OPTIONS_DEVICE_SELECT_CTOR: u32 = 0x0018_d7f0;
pub const QUICK_REFRESH_ALL: u32 = 0x001c_2418;
pub const QUICK_REFRESH_MESSAGE: u32 = 0x001c_2468;
pub const QUICK_SET_TEXT_ELLIPSIZED: u32 = 0x001c_2578;
pub const QUICK_STORE_EDITED_MESSAGE: u32 = 0x001c_2a18;
pub const QUICK_ON_SAVE_POPUP_EVENT: u32 = 0x001c_2c50;
pub const QUICK_ON_RESET_POPUP_EVENT: u32 = 0x001c_2ba8;
/// The ten stored quick messages (64 bytes each).
pub const QUICK_MESSAGE_STORE: u32 = 0x0053_5617;

/// Layout of the quick-message state (a `NetFEState` subclass).
pub mod quick {
    pub const KEYBOARD: u32 = 0x69c;
    /// The ten message-row text widgets, filled in as the screen creates them.
    pub const ROWS: u32 = 0x6d4;
    /// Non-zero once a message was edited, reset or stored.
    pub const DIRTY: u32 = 0x6d0;
}

pub fn quick_messages_ctor(c: &mut Cpu, this: u64, ui: u64) -> Result<u64, Unwound> {
    call(c, NET_FE_STATE_CTOR, &[this, ui, 0])?;
    wr(c, this, net_state::KIND, 75);
    wr(c, this, net_state::VTABLE, QUICK_MESSAGES_VTABLE as u64);
    Ok(this)
}

pub fn quick_messages_init(c: &mut Cpu, this: u64) -> Flow {
    let engine = rd(c, this, net_state::UI_ENGINE);
    let name = call(c, STR_HASH, &[0x0046_5b20])?;
    let screen = call(c, UI_ENGINE_CREATE_SCREEN, &[engine, this, name, 0])?;
    wr(c, this, net_state::SCREEN, screen);
    if screen != 0 {
        call(c, UI_SCREEN_START_THREAD, &[screen, 0, 0])?;
    }
    wr(c, this, quick::DIRTY, 0);
    Ok(())
}

pub fn quick_messages_update(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    call(c, NET_FE_STATE_UPDATE, &[this])
}

pub fn quick_messages_fill_help_popup(c: &mut Cpu, popup: u64) -> Flow {
    call(c, HELP_POPUP_SET_NUM_BUTTONS, &[popup, 4])?;
    let hash = call(c, STR_HASH, &[0x0046_5b38])?;
    wr(c, popup, 84, hash);
    let hash = call(c, STR_HASH, &[0x0046_5b50])?;
    call(c, HELP_POPUP_SET_BODY_TEXT, &[popup, 0, hash])?;
    for (index, key, argument) in [
        (0u64, 0x0045_fe60u32, 3u64),
        (1, 0x0046_5b70, 0),
        (2, 0x0046_14e8, 1),
        (3, 0x0046_5b88, 7),
    ] {
        let hash = call(c, STR_HASH, &[key as u64])?;
        call(
            c,
            HELP_POPUP_SET_BUTTON_HELP,
            &[popup, index, hash, argument],
        )?;
    }
    Ok(())
}

/// The message rows are the widgets named `username`-like (hidden title), `Menu` (flag) and
/// the ten `message%02d` texts, each remembered in `quick::ROWS`.
pub fn quick_messages_on_widget_created(c: &mut Cpu, this: u64, widget: u64) -> Flow {
    let id = rd(c, widget, 0x38);
    let hash = call(c, STR_HASH, &[0x0046_5ba0])?;
    if id == hash {
        call(c, UI_TEXT_SET_STRING, &[widget, 0x004a_1390])?;
        return widget_call(c, widget, 72, 1);
    }
    let id = rd(c, widget, 0x38);
    let hash = call(c, STR_HASH, &[0x004a_1398])?;
    if id == hash {
        let flags = rd(c, widget, 0x14);
        wr(c, widget, 0x14, flags | 1);
        return Ok(());
    }
    // Each row name (`sprintf` of the row number) is an owned value hashed natively; no guest
    // buffer is involved.
    for row in 0..10u64 {
        let name = sprintf_guest_format(c, MESSAGE_NAME_FORMAT, &[Arg::Int(row)]);
        let id = rd(c, widget, 0x38);
        let hash = sx(crate::ui_boundaries::str_hash_bytes(&name));
        if id == hash {
            call(c, UI_TEXT_SET_STRING, &[widget, 0x004a_1390])?;
            widget_call(c, widget, 72, 1)?;
            wr(c, widget, 0x18, row);
            wr(c, this, quick::ROWS + 4 * row as u32, widget);
        }
    }
    Ok(())
}

pub fn quick_messages_transition_in(c: &mut Cpu, this: u64, active: u64) -> Result<u64, Unwound> {
    let table = rd(c, this, 8) as u32;
    let delta = c.lh(table.wrapping_add(256));
    let method = c.lw(table.wrapping_add(260)) as u32;
    call(c, method, &[sx(at(this, delta as u32)), active])?;
    if active != 0 {
        call(c, QUICK_REFRESH_ALL, &[this])?;
    }
    Ok(0)
}

pub fn quick_messages_refresh_all(c: &mut Cpu, this: u64) -> Flow {
    for row in 0..10u64 {
        call(c, QUICK_REFRESH_MESSAGE, &[this, row])?;
    }
    Ok(())
}

/// The quick-message interface of the BE library (interface 4).
fn quick_message_interface(c: &mut Cpu) -> Result<u64, Unwound> {
    let library = call(c, BE_LIBRARY_GET_INSTANCE, &[])?;
    call(c, BE_LIBRARY_GET_INTERFACE, &[library, 4])
}

/// The format `UStr_ToEscapedAscii` gives units that do not fit a byte (`\x%04x`).
const ESCAPE_FORMAT: u32 = 0x0049_5d18;

/// `UStr_ToEscapedAscii` (0x3dcb20) as an owned value: the UTF-16 string at `source` as bytes;
/// units of `0x100` and above, and a backslash before an `x`, become an escape.
fn escaped_ascii(c: &mut Cpu, source: u64) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut at = source as u32;
    loop {
        let unit = c.lhu(at);
        if unit == 0 || bytes.len() >= 0x400 {
            return bytes;
        }
        let next = c.lhu(at.wrapping_add(2));
        if unit >= 0x100 || (unit == 0x5c && next == 0x78) {
            bytes.extend(sprintf_guest_format(c, ESCAPE_FORMAT, &[Arg::Int(unit)]));
        } else {
            bytes.push(unit as u8);
        }
        at = at.wrapping_add(2);
    }
}

/// [`default_quick_message`] as an owned value: the escaped default text of message `index`.
/// (The old buffer held 64 bytes; a longer text overran it and is not reproduced.)
fn default_quick_message_text(c: &mut Cpu, interface: u64, index: u64) -> Result<Vec<u8>, Unwound> {
    let application = app(c);
    let manager = rd(c, application, APP_LOCALE);
    let table = rd(c, manager, 4) as u32;
    let delta = c.lh(table.wrapping_add(32));
    let key = call(c, BE_OPTION_GET_QUICK_MESSAGE_KEY, &[interface, index])?;
    let receiver = sx(at(manager, delta as u32));
    let method = c.lw(table.wrapping_add(36)) as u32;
    let localized = call(c, method, &[receiver, key])?;
    Ok(escaped_ascii(c, localized))
}

/// The format of a message row's label (`"message %d"`).
const MESSAGE_LABEL_FORMAT: u32 = 0x004a_1c08;

/// `cFEStateNetQuickMessages_RefreshMessage(this, index)` (0x1c2468): the text of row `index`
/// is its label followed by the stored message, or by the escaped default text when none is
/// stored. The label, the escaped default and the row's `cBXString` are owned values: the label
/// and the escaped text are lent as C strings to the one call that copies them into the string.
pub fn quick_messages_refresh_message(c: &mut Cpu, this: u64, index: u64) -> Flow {
    let interface = quick_message_interface(c)?;
    let mut label = sprintf_guest_format(
        c,
        MESSAGE_LABEL_FORMAT,
        &[Arg::Int(sx((index as u32).wrapping_add(1)))],
    );
    label.push(0);
    let mut text = lend(c, (label.len() as u32).max(0x10), |c, buffer| {
        for (offset, &byte) in label.iter().enumerate() {
            c.sb(buffer.wrapping_add(offset as u32), u64::from(byte));
        }
        bx_string_ctor_cstr_value(c, sx(buffer))
    })?;
    let stored = call(c, BE_OPTION_GET_QUICK_MESSAGE, &[interface, index])?;
    if stored != 0 {
        text = bx_string_append_cstr_value(c, text, stored)?;
    } else {
        let mut escaped = default_quick_message_text(c, interface, index)?;
        escaped.push(0);
        text = lend(c, (escaped.len() as u32).max(0x40), |c, buffer| {
            for (offset, &byte) in escaped.iter().enumerate() {
                c.sb(buffer.wrapping_add(offset as u32), u64::from(byte));
            }
            bx_string_append_cstr_value(c, text, sx(buffer))
        })?;
    }
    let row = rd(
        c,
        this,
        quick::ROWS.wrapping_add((index as u32).wrapping_shl(2)),
    );
    call(c, QUICK_SET_TEXT_ELLIPSIZED, &[this, row, sx(text)])?;
    bx_string_dtor_value(c, text)?;
    Ok(())
}

pub fn quick_messages_set_text_ellipsized(c: &mut Cpu, text: u64, string: u64) -> Flow {
    truncate_text_to_fit(c, QUICK_SET_TEXT_ELLIPSIZED, text, string)
}

/// The interface's save slot (`{delta, fn}` at +8/+12 of the vtable at +12).
fn save_quick_messages(c: &mut Cpu, interface: u64) -> Flow {
    let table = rd(c, interface, 12) as u32;
    let delta = c.lh(table.wrapping_add(8));
    let method = c.lw(table.wrapping_add(12)) as u32;
    call0(c, method, &[sx(at(interface, delta as u32))])
}

pub fn quick_messages_on_widget_action(c: &mut Cpu, this: u64, widget: u64, message: u64) -> Flow {
    let index = (message as u32).wrapping_sub(4);
    if index >= 10 {
        return call0(c, NET_FE_STATE_ON_WIDGET_ACTION, &[this, widget, message]);
    }
    match index + 4 {
        // Accept on a message row: open the keyboard on it.
        5 => {
            let row = rd(c, widget, 0x18);
            if row >= 10 {
                return Ok(());
            }
            let interface = quick_message_interface(c)?;
            let stored = call(c, BE_OPTION_GET_QUICK_MESSAGE, &[interface, row])?;
            if stored != 0 {
                let title = call(c, STR_HASH, &[0x0046_5bc0])?;
                call(
                    c,
                    NET_FE_STATE_OPEN_KEYBOARD_TEXT_ID,
                    &[this, 0, title, stored, 0, row, 63],
                )?;
            } else {
                let mut text = default_quick_message_text(c, interface, row)?;
                let title = call(c, STR_HASH, &[0x0046_5bc0])?;
                // The escaped default is an owned value; it is lent as a C string to the one
                // call that opens the keyboard on it.
                text.push(0);
                lend(c, (text.len() as u32).max(0x40), |c, buffer| {
                    for (offset, &byte) in text.iter().enumerate() {
                        c.sb(buffer.wrapping_add(offset as u32), u64::from(byte));
                    }
                    call(
                        c,
                        NET_FE_STATE_OPEN_KEYBOARD_TEXT_ID,
                        &[this, 0, title, sx(buffer), 0, row, 63],
                    )
                })?;
            }
            let keyboard = rd(c, this, quick::KEYBOARD);
            call0(c, KEYBOARD_SET_KEY_ENABLED, &[keyboard, 75, 1, 2])
        }
        // Back: ask before dropping edits.
        6 => {
            if rd(c, this, quick::DIRTY) != 0 {
                let popup = call(c, NET_FE_STATE_GET_POPUP, &[this])?;
                prepare_two_option_popup(c, popup, 0x0046_5be0)?;
                wr(c, popup, 360, 0);
                wr(c, popup, 336, 0x83a);
                call0(c, NET_FE_STATE_SHOW_POPUP, &[this, popup])
            } else {
                let next = goto_new_state(c, this, 1744, 0x0046_11a8, 0, SSX_WORLD_CTOR)?;
                call0(c, NET_FE_STATE_GOTO_NEXT_STATE, &[this, next])
            }
        }
        8 => {
            if rd(c, this, net_state::FLAGS) & 6 == 0 {
                call0(c, NET_FE_STATE_OPEN_MESSENGER, &[this])
            } else {
                Ok(())
            }
        }
        13 => call0(c, QUICK_STORE_EDITED_MESSAGE, &[this]),
        // Reset all messages: ask first.
        4 => {
            let popup = call(c, NET_FE_STATE_GET_POPUP, &[this])?;
            prepare_two_option_popup(c, popup, 0x0046_5c00)?;
            wr(c, popup, 336, 0x83b);
            wr(c, popup, 360, 1);
            call0(c, NET_FE_STATE_SHOW_POPUP, &[this, popup])
        }
        _ => call0(c, NET_FE_STATE_ON_WIDGET_ACTION, &[this, widget, message]),
    }
}

pub const SSX_WORLD_CTOR: u32 = 0x001c_1c50;

pub fn quick_messages_store_edited_message(c: &mut Cpu, this: u64) -> Flow {
    let keyboard = rd(c, this, quick::KEYBOARD);
    let row = rd(c, keyboard, 0x18);
    if row >= 10 {
        return Ok(());
    }
    let interface = quick_message_interface(c)?;
    let length = call(c, STRLEN, &[sx(at(keyboard, 116))])?;
    if length != 0 {
        let keyboard = rd(c, this, quick::KEYBOARD);
        let slot = QUICK_MESSAGE_STORE.wrapping_add((row as u32).wrapping_shl(6));
        call(c, STRCPY, &[sx(slot), sx(at(keyboard, 116))])?;
    } else {
        single_option_popup(c, this, 0x0046_5c48, 0x83c)?;
        call(c, BE_OPTION_RESET_QUICK_MESSAGE, &[interface, row])?;
    }
    wr(c, this, quick::DIRTY, 1);
    save_quick_messages(c, interface)?;
    call0(c, QUICK_REFRESH_MESSAGE, &[this, row])
}

pub fn quick_messages_on_child_event(c: &mut Cpu, this: u64, child: u64, message: u64) -> Flow {
    let id = rd(c, child, 0x18);
    if id == 2106 {
        call0(c, QUICK_ON_SAVE_POPUP_EVENT, &[this, child, message])
    } else if id == 2107 {
        call0(c, QUICK_ON_RESET_POPUP_EVENT, &[this, child, message])
    } else {
        call0(c, NET_FE_STATE_ON_CHILD_EVENT, &[this, child, message])
    }
}

pub fn quick_messages_on_reset_popup_event(
    c: &mut Cpu,
    this: u64,
    child: u64,
    message: u64,
) -> Flow {
    if message != 15 {
        return call0(c, NET_FE_STATE_ON_CHILD_EVENT, &[this, child, message]);
    }
    let interface = quick_message_interface(c)?;
    call(c, BE_OPTION_RESET_QUICK_MESSAGES, &[interface])?;
    wr(c, this, quick::DIRTY, 1);
    save_quick_messages(c, interface)?;
    call(c, QUICK_REFRESH_ALL, &[this])?;
    call0(c, NET_FE_STATE_ON_CHILD_EVENT, &[this, child, 15])
}

pub fn quick_messages_on_save_popup_event(
    c: &mut Cpu,
    this: u64,
    child: u64,
    message: u64,
) -> Flow {
    if message == 15 {
        call(c, NET_FE_STATE_ON_CHILD_EVENT, &[this, child, 15])?;
        let state = call(c, EA_MEM_ALLOC_NAMED, &[572, 0x0046_0d90, 0, 0])?;
        let engine = rd(c, this, net_state::UI_ENGINE);
        let next = call(c, OPTIONS_DEVICE_SELECT_CTOR, &[state, engine, 2, 1, 1])?;
        call0(c, NET_FE_STATE_GOTO_NEXT_STATE, &[this, next])
    } else if message == 16 {
        call(c, NET_FE_STATE_ON_CHILD_EVENT, &[this, child, 16])?;
        let next = goto_new_state(c, this, 1744, 0x0046_11a8, 0, SSX_WORLD_CTOR)?;
        call0(c, NET_FE_STATE_GOTO_NEXT_STATE, &[this, next])
    } else {
        call0(c, NET_FE_STATE_ON_CHILD_EVENT, &[this, child, message])
    }
}

// ---------------------------------------------------------------- small members

/// `cFEStateNetAccountMem::v29`: answers 0.
pub fn account_mem_v29() -> u64 {
    0
}

/// `cFEStateNetAccountMem::v32`: nothing.
pub fn account_mem_v32() {}

/// The format of the text for an unknown error tag.
const UNKNOWN_ERROR_FORMAT: u32 = 0x0048_0e20;
/// The buffer size `cBXString_FormatV`'s size scan estimates for [`UNKNOWN_ERROR_FORMAT`]: 1 for
/// the terminator, 19 literal characters before the first conversion, `%08x` (the minimum 0x20),
/// 2 literal characters (` '`), four `%c` (2 each) and 2 literal characters (`'` and the newline):
/// `1 + 19 + 0x20 + 2 + 4 * 2 + 2 = 0x40`.
const UNKNOWN_ERROR_BUFFER: u64 = 0x40;

/// The text `cBXString_Format(&text, fmt, ...)` leaves in a fresh string: a buffer of the scan's
/// estimated size holding the formatted bytes, terminated, with the length of the C string in it.
fn formatted_text(c: &mut Cpu, bytes: &[u8]) -> Result<u32, Unwound> {
    let text = bx_string_alloc_buffer_value(c, UNKNOWN_ERROR_BUFFER)?;
    for (offset, &byte) in bytes.iter().enumerate() {
        c.sb(text.wrapping_add(offset as u32), u64::from(byte));
    }
    c.sb(text.wrapping_add(bytes.len() as u32), 0);
    let length = bytes
        .iter()
        .position(|&byte| byte == 0)
        .unwrap_or(bytes.len());
    c.sw(text.wrapping_sub(8), length as u64);
    Ok(text)
}

/// `LobbyMan::GetErrorString(result, this, tag)`: the text for an error tag packed as four
/// characters; unknown tags become the formatted characters. `result` is the caller's string
/// object, constructed here; the unknown tag's text is an owned value (formatted natively,
/// `ctor_copy` into `result` and the temporary's `dtor` net to the result sharing its buffer).
pub fn lobby_man_get_error_string(
    c: &mut Cpu,
    result: u64,
    _lobby: u64,
    tag: u64,
) -> Result<u64, Unwound> {
    if tag == 0x6475_706c {
        call(c, BX_STRING_CTOR_CSTR, &[result, 0x0048_0e10])?;
    } else if tag == 0x7469_6d65 {
        call(c, BX_STRING_CTOR_CSTR, &[result, 0x004a_3320])?;
    } else {
        let word = tag as u32;
        let bytes = sprintf_guest_format(
            c,
            UNKNOWN_ERROR_FORMAT,
            &[
                Arg::Int(tag),
                Arg::Int(u64::from(word >> 24)),
                Arg::Int(u64::from((word >> 16) & 0xff)),
                Arg::Int(u64::from((word >> 8) & 0xff)),
                Arg::Int(u64::from(word & 0xff)),
            ],
        );
        let text = formatted_text(c, &bytes)?;
        c.sw(result as u32, sx(text));
    }
    Ok(result)
}

// ---------------------------------------------------------------- register adapters

macro_rules! pure_adapter {
    ($adapter:ident, $native:ident $(, $argument:ident = $index:literal)*) => {
        pub fn $adapter(c: &mut Cpu) {
            $(let $argument = abi::arg64(c, $index);)*
            c.g[V0][0] = $native($($argument),*);
            abi::ret(c);
        }
    };
}

pub fn account_mem_ctor_a(c: &mut Cpu) {
    adapt(c, account_mem_ctor_a_entry)
}

fn account_mem_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let ui = a.d(1);
    let owner = a.d(2);
    let mode = a.d(3);
    let name = a.d(4);
    let password = a.d(5);
    Ok(Out::raw(account_mem_ctor(
        c, this, ui, owner, mode, name, password,
    )?))
}

pub fn account_mem_dtor_a(c: &mut Cpu) {
    adapt(c, account_mem_dtor_a_entry)
}

fn account_mem_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    account_mem_dtor(c, this, flags)?;
    Ok(Out::VOID)
}

pub fn account_mem_init_a(c: &mut Cpu) {
    adapt(c, account_mem_init_a_entry)
}

fn account_mem_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(account_mem_init(c, this)?))
}

pub fn account_mem_clear_account_strings_a(c: &mut Cpu) {
    adapt(c, account_mem_clear_account_strings_a_entry)
}

fn account_mem_clear_account_strings_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(account_mem_clear_account_strings(c, this)?))
}

pub fn account_mem_set_state_a(c: &mut Cpu) {
    adapt(c, account_mem_set_state_a_entry)
}

fn account_mem_set_state_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let state = a.d(1);
    account_mem_set_state(c, this, state)?;
    Ok(Out::VOID)
}

pub fn account_mem_show_popup_a(c: &mut Cpu) {
    adapt(c, account_mem_show_popup_a_entry)
}

fn account_mem_show_popup_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let id = a.d(1);
    let a2 = a.d(2);
    let first_text = a.d(3);
    let second_text = a.d(4);
    let a5 = a.d(5);
    let a6 = a.d(6);
    account_mem_show_popup(c, this, id, a2, first_text, second_text, a5, a6)?;
    Ok(Out::VOID)
}

pub fn account_mem_store_account_strings_a(c: &mut Cpu) {
    adapt(c, account_mem_store_account_strings_a_entry)
}

fn account_mem_store_account_strings_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(account_mem_store_account_strings(c, this)?))
}

pub fn account_mem_update_state_01_a(c: &mut Cpu) {
    adapt(c, account_mem_update_state_01_a_entry)
}

fn account_mem_update_state_01_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    account_mem_update_state_01(c, this)?;
    Ok(Out::VOID)
}

pub fn account_mem_update_state_02_a(c: &mut Cpu) {
    adapt(c, account_mem_update_state_02_a_entry)
}

fn account_mem_update_state_02_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    account_mem_update_state_02(c, this)?;
    Ok(Out::VOID)
}

pub fn account_mem_update_state_06_a(c: &mut Cpu) {
    adapt(c, account_mem_update_state_06_a_entry)
}

fn account_mem_update_state_06_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    account_mem_update_state_06(c, this)?;
    Ok(Out::VOID)
}

pub fn account_mem_update_state_08_a(c: &mut Cpu) {
    adapt(c, account_mem_update_state_08_a_entry)
}

fn account_mem_update_state_08_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    account_mem_update_state_08(c, this)?;
    Ok(Out::VOID)
}

pub fn account_mem_update_state_0c_a(c: &mut Cpu) {
    adapt(c, account_mem_update_state_0c_a_entry)
}

fn account_mem_update_state_0c_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    account_mem_update_state_0c(c, this)?;
    Ok(Out::VOID)
}

pub fn account_mem_update_state_0e_a(c: &mut Cpu) {
    adapt(c, account_mem_update_state_0e_a_entry)
}

fn account_mem_update_state_0e_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    account_mem_update_state_0e(c, this)?;
    Ok(Out::VOID)
}

pub fn account_mem_update_state_10_a(c: &mut Cpu) {
    adapt(c, account_mem_update_state_10_a_entry)
}

fn account_mem_update_state_10_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    account_mem_update_state_10(c, this)?;
    Ok(Out::VOID)
}

pub fn account_mem_update_state_14_a(c: &mut Cpu) {
    adapt(c, account_mem_update_state_14_a_entry)
}

fn account_mem_update_state_14_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    account_mem_update_state_14(c, this)?;
    Ok(Out::VOID)
}

pub fn account_mem_update_state_16_a(c: &mut Cpu) {
    adapt(c, account_mem_update_state_16_a_entry)
}

fn account_mem_update_state_16_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    account_mem_update_state_16(c, this)?;
    Ok(Out::VOID)
}

pub fn account_mem_update_state_1a_a(c: &mut Cpu) {
    adapt(c, account_mem_update_state_1a_a_entry)
}

fn account_mem_update_state_1a_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    account_mem_update_state_1a(c, this)?;
    Ok(Out::VOID)
}

pub fn account_mem_update_state_1b_a(c: &mut Cpu) {
    adapt(c, account_mem_update_state_1b_a_entry)
}

fn account_mem_update_state_1b_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    account_mem_update_state_1b(c, this)?;
    Ok(Out::VOID)
}

pub fn account_mem_update_a(c: &mut Cpu) {
    adapt(c, account_mem_update_a_entry)
}

fn account_mem_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    account_mem_update(c, this)?;
    Ok(Out::VOID)
}

pub fn account_mem_show_error_popup_a(c: &mut Cpu) {
    adapt(c, account_mem_show_error_popup_a_entry)
}

fn account_mem_show_error_popup_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let kind = a.d(1);
    account_mem_show_error_popup(c, this, kind)?;
    Ok(Out::VOID)
}

pub fn account_mem_format_not_detected_text_a(c: &mut Cpu) {
    adapt(c, account_mem_format_not_detected_text_a_entry)
}

fn account_mem_format_not_detected_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    account_mem_format_not_detected_text(c, this)?;
    Ok(Out::VOID)
}

pub fn account_mem_format_failed_text_a(c: &mut Cpu) {
    adapt(c, account_mem_format_failed_text_a_entry)
}

fn account_mem_format_failed_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    account_mem_format_failed_text(c, this)?;
    Ok(Out::VOID)
}

pub fn account_mem_on_child_event_a(c: &mut Cpu) {
    adapt(c, account_mem_on_child_event_a_entry)
}

fn account_mem_on_child_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let message = a.d(2);
    account_mem_on_child_event(c, this, child, message)?;
    Ok(Out::VOID)
}

pub fn account_mem_v24_a(c: &mut Cpu) {
    adapt(c, account_mem_v24_a_entry)
}

fn account_mem_v24_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    Ok(Out::raw(account_mem_v24(c, this, a1, a2)?))
}

pure_adapter!(
    account_mem_popup_id_to_state_a,
    account_mem_popup_id_to_state,
    id = 1
);
pub fn step1_ctor_a(c: &mut Cpu) {
    adapt(c, step1_ctor_a_entry)
}

fn step1_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let ui = a.d(1);
    let online = a.d(2);
    Ok(Out::raw(step1_ctor(c, this, ui, online)?))
}

pub fn step1_init_a(c: &mut Cpu) {
    adapt(c, step1_init_a_entry)
}

fn step1_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(step1_init(c, this)?))
}

pub fn step1_update_a(c: &mut Cpu) {
    adapt(c, step1_update_a_entry)
}

fn step1_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(step1_update(c, this)?))
}

pub fn step1_transition_in_a(c: &mut Cpu) {
    adapt(c, step1_transition_in_a_entry)
}

fn step1_transition_in_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let active = a.d(1);
    Ok(Out::raw(step1_transition_in(c, this, active)?))
}

pub fn step1_on_widget_created_a(c: &mut Cpu) {
    adapt(c, step1_on_widget_created_a_entry)
}

fn step1_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    step1_on_widget_created(c, this, widget)?;
    Ok(Out::VOID)
}

pub fn step1_on_widget_action_a(c: &mut Cpu) {
    adapt(c, step1_on_widget_action_a_entry)
}

fn step1_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let message = a.d(2);
    step1_on_widget_action(c, this, widget, message)?;
    Ok(Out::VOID)
}

pub fn step1_fill_help_popup_a(c: &mut Cpu) {
    adapt(c, step1_fill_help_popup_a_entry)
}

fn step1_fill_help_popup_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let menu = a.d(1);
    step1_fill_help_popup(c, menu)?;
    Ok(Out::VOID)
}

pub fn step1_on_save_account_answer_a(c: &mut Cpu) {
    adapt(c, step1_on_save_account_answer_a_entry)
}

fn step1_on_save_account_answer_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let kind = a.d(2);
    step1_on_save_account_answer(c, this, child, kind)?;
    Ok(Out::VOID)
}

pub fn step1_on_edit_done_popup_event_a(c: &mut Cpu) {
    adapt(c, step1_on_edit_done_popup_event_a_entry)
}

fn step1_on_edit_done_popup_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let message = a.d(2);
    step1_on_edit_done_popup_event(c, this, child, message)?;
    Ok(Out::VOID)
}

pub fn step1_on_child_event_a(c: &mut Cpu) {
    adapt(c, step1_on_child_event_a_entry)
}

fn step1_on_child_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let message = a.d(2);
    step1_on_child_event(c, this, child, message)?;
    Ok(Out::VOID)
}

pub fn step1_on_net_event_a(c: &mut Cpu) {
    adapt(c, step1_on_net_event_a_entry)
}

fn step1_on_net_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let event = a.d(1);
    let a2 = a.d(2);
    Ok(Out::raw(step1_on_net_event(c, this, event, a2)?))
}

pub fn step1_all_fields_filled_a(c: &mut Cpu) {
    adapt(c, step1_all_fields_filled_a_entry)
}

fn step1_all_fields_filled_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(step1_all_fields_filled(c, this)))
}

pub fn step1_set_account_name_text_a(c: &mut Cpu) {
    adapt(c, step1_set_account_name_text_a_entry)
}

fn step1_set_account_name_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    step1_set_account_name_text(c, this)?;
    Ok(Out::VOID)
}

pub fn step1_set_password_text_a(c: &mut Cpu) {
    adapt(c, step1_set_password_text_a_entry)
}

fn step1_set_password_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    step1_set_password_text(c, this)?;
    Ok(Out::VOID)
}

pub fn step1_set_confirm_password_text_a(c: &mut Cpu) {
    adapt(c, step1_set_confirm_password_text_a_entry)
}

fn step1_set_confirm_password_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    step1_set_confirm_password_text(c, this)?;
    Ok(Out::VOID)
}

pub fn step1_set_email_text_a(c: &mut Cpu) {
    adapt(c, step1_set_email_text_a_entry)
}

fn step1_set_email_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    step1_set_email_text(c, this)?;
    Ok(Out::VOID)
}

pub fn step1_set_inform_selection_a(c: &mut Cpu) {
    adapt(c, step1_set_inform_selection_a_entry)
}

fn step1_set_inform_selection_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    step1_set_inform_selection(c, this)?;
    Ok(Out::VOID)
}

pub fn step1_set_share_info_selection_a(c: &mut Cpu) {
    adapt(c, step1_set_share_info_selection_a_entry)
}

fn step1_set_share_info_selection_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    step1_set_share_info_selection(c, this)?;
    Ok(Out::VOID)
}

pub fn step1_on_keyboard_done_a(c: &mut Cpu) {
    adapt(c, step1_on_keyboard_done_a_entry)
}

fn step1_on_keyboard_done_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    step1_on_keyboard_done(c, this)?;
    Ok(Out::VOID)
}

pub fn step1_set_truncated_text_a(c: &mut Cpu) {
    adapt(c, step1_set_truncated_text_a_entry)
}

fn step1_set_truncated_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let text = a.d(1);
    let string = a.d(2);
    step1_set_truncated_text(c, text, string)?;
    Ok(Out::VOID)
}

pub fn step1_validate_email_a(c: &mut Cpu) {
    adapt(c, step1_validate_email_a_entry)
}

fn step1_validate_email_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(step1_validate_email(c, this)?))
}

pub fn step1_is_email_format_valid_a(c: &mut Cpu) {
    adapt(c, step1_is_email_format_valid_a_entry)
}

fn step1_is_email_format_valid_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let email = a.d(1);
    Ok(Out::raw(step1_is_email_format_valid(c, this, email)?))
}

pub fn step1_validate_account_name_a(c: &mut Cpu) {
    adapt(c, step1_validate_account_name_a_entry)
}

fn step1_validate_account_name_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(step1_validate_account_name(c, this)?))
}

pure_adapter!(
    step1_char_in_range_a,
    step1_char_in_range,
    value = 1,
    lo = 2,
    hi = 3
);
pub fn step1_validate_password_a(c: &mut Cpu) {
    adapt(c, step1_validate_password_a_entry)
}

fn step1_validate_password_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(step1_validate_password(c, this)?))
}

pub fn step1_validate_fields_a(c: &mut Cpu) {
    adapt(c, step1_validate_fields_a_entry)
}

fn step1_validate_fields_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(step1_validate_fields(c, this)?))
}

pub fn step1_backup_account_info_a(c: &mut Cpu) {
    adapt(c, step1_backup_account_info_a_entry)
}

fn step1_backup_account_info_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    step1_backup_account_info(c, this)?;
    Ok(Out::VOID)
}

pub fn step1_restore_account_info_a(c: &mut Cpu) {
    adapt(c, step1_restore_account_info_a_entry)
}

fn step1_restore_account_info_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    step1_restore_account_info(c, this)?;
    Ok(Out::VOID)
}

pub fn step1_submit_edits_a(c: &mut Cpu) {
    adapt(c, step1_submit_edits_a_entry)
}

fn step1_submit_edits_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    step1_submit_edits(c, this)?;
    Ok(Out::VOID)
}

pub fn step1_detect_changes_a(c: &mut Cpu) {
    adapt(c, step1_detect_changes_a_entry)
}

fn step1_detect_changes_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    step1_detect_changes(c, this)?;
    Ok(Out::VOID)
}

pub fn ssx_world_ctor_a(c: &mut Cpu) {
    adapt(c, ssx_world_ctor_a_entry)
}

fn ssx_world_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let ui = a.d(1);
    Ok(Out::raw(ssx_world_ctor(c, this, ui)?))
}

pub fn ssx_world_init_a(c: &mut Cpu) {
    adapt(c, ssx_world_init_a_entry)
}

fn ssx_world_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    ssx_world_init(c, this)?;
    Ok(Out::VOID)
}

pub fn ssx_world_update_a(c: &mut Cpu) {
    adapt(c, ssx_world_update_a_entry)
}

fn ssx_world_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ssx_world_update(c, this)?))
}

pub fn ssx_world_fill_help_popup_a(c: &mut Cpu) {
    adapt(c, ssx_world_fill_help_popup_a_entry)
}

fn ssx_world_fill_help_popup_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let popup = a.d(1);
    ssx_world_fill_help_popup(c, popup)?;
    Ok(Out::VOID)
}

pub fn ssx_world_on_widget_created_a(c: &mut Cpu) {
    adapt(c, ssx_world_on_widget_created_a_entry)
}

fn ssx_world_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let widget = a.d(1);
    ssx_world_on_widget_created(c, widget)?;
    Ok(Out::VOID)
}

pub fn ssx_world_on_widget_action_a(c: &mut Cpu) {
    adapt(c, ssx_world_on_widget_action_a_entry)
}

fn ssx_world_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let message = a.d(2);
    ssx_world_on_widget_action(c, this, widget, message)?;
    Ok(Out::VOID)
}

pub fn quick_messages_ctor_a(c: &mut Cpu) {
    adapt(c, quick_messages_ctor_a_entry)
}

fn quick_messages_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let ui = a.d(1);
    Ok(Out::raw(quick_messages_ctor(c, this, ui)?))
}

pub fn quick_messages_init_a(c: &mut Cpu) {
    adapt(c, quick_messages_init_a_entry)
}

fn quick_messages_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    quick_messages_init(c, this)?;
    Ok(Out::VOID)
}

pub fn quick_messages_update_a(c: &mut Cpu) {
    adapt(c, quick_messages_update_a_entry)
}

fn quick_messages_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(quick_messages_update(c, this)?))
}

pub fn quick_messages_fill_help_popup_a(c: &mut Cpu) {
    adapt(c, quick_messages_fill_help_popup_a_entry)
}

fn quick_messages_fill_help_popup_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let popup = a.d(1);
    quick_messages_fill_help_popup(c, popup)?;
    Ok(Out::VOID)
}

pub fn quick_messages_on_widget_created_a(c: &mut Cpu) {
    adapt(c, quick_messages_on_widget_created_a_entry)
}

fn quick_messages_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    quick_messages_on_widget_created(c, this, widget)?;
    Ok(Out::VOID)
}

pub fn quick_messages_transition_in_a(c: &mut Cpu) {
    adapt(c, quick_messages_transition_in_a_entry)
}

fn quick_messages_transition_in_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let active = a.d(1);
    Ok(Out::raw(quick_messages_transition_in(c, this, active)?))
}

pub fn quick_messages_refresh_all_a(c: &mut Cpu) {
    adapt(c, quick_messages_refresh_all_a_entry)
}

fn quick_messages_refresh_all_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    quick_messages_refresh_all(c, this)?;
    Ok(Out::VOID)
}

pub fn quick_messages_refresh_message_a(c: &mut Cpu) {
    adapt(c, quick_messages_refresh_message_a_entry)
}

fn quick_messages_refresh_message_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let index = a.d(1);
    quick_messages_refresh_message(c, this, index)?;
    Ok(Out::VOID)
}

pub fn quick_messages_set_text_ellipsized_a(c: &mut Cpu) {
    adapt(c, quick_messages_set_text_ellipsized_a_entry)
}

fn quick_messages_set_text_ellipsized_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let text = a.d(1);
    let string = a.d(2);
    quick_messages_set_text_ellipsized(c, text, string)?;
    Ok(Out::VOID)
}

pub fn quick_messages_on_widget_action_a(c: &mut Cpu) {
    adapt(c, quick_messages_on_widget_action_a_entry)
}

fn quick_messages_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let message = a.d(2);
    quick_messages_on_widget_action(c, this, widget, message)?;
    Ok(Out::VOID)
}

pub fn quick_messages_store_edited_message_a(c: &mut Cpu) {
    adapt(c, quick_messages_store_edited_message_a_entry)
}

fn quick_messages_store_edited_message_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    quick_messages_store_edited_message(c, this)?;
    Ok(Out::VOID)
}

pub fn quick_messages_on_child_event_a(c: &mut Cpu) {
    adapt(c, quick_messages_on_child_event_a_entry)
}

fn quick_messages_on_child_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let message = a.d(2);
    quick_messages_on_child_event(c, this, child, message)?;
    Ok(Out::VOID)
}

pub fn quick_messages_on_reset_popup_event_a(c: &mut Cpu) {
    adapt(c, quick_messages_on_reset_popup_event_a_entry)
}

fn quick_messages_on_reset_popup_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let message = a.d(2);
    quick_messages_on_reset_popup_event(c, this, child, message)?;
    Ok(Out::VOID)
}

pub fn quick_messages_on_save_popup_event_a(c: &mut Cpu) {
    adapt(c, quick_messages_on_save_popup_event_a_entry)
}

fn quick_messages_on_save_popup_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let message = a.d(2);
    quick_messages_on_save_popup_event(c, this, child, message)?;
    Ok(Out::VOID)
}

pub fn account_mem_v29_a(c: &mut Cpu) {
    adapt(c, account_mem_v29_a_entry)
}

fn account_mem_v29_a_entry(c: &mut Cpu, _: &Args) -> Done {
    abi::set_ret(c, 0);
    Ok(Out::VOID)
}
pub fn account_mem_v32_a(c: &mut Cpu) {
    account_mem_v32();
    abi::ret(c);
}
pub fn lobby_man_get_error_string_a(c: &mut Cpu) {
    adapt(c, lobby_man_get_error_string_a_entry)
}

fn lobby_man_get_error_string_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let result = a.d(0);
    let lobby = a.d(1);
    let tag = a.d(2);
    Ok(Out::raw(lobby_man_get_error_string(c, result, lobby, tag)?))
}

/// Authored adapters of this unit, held back from `TYPED` until the n15 argument audit closes.
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &'static str)] = &[
    (0x001b6ed0, account_mem_ctor_a, "cFEStateNetAccountMem_ctor"),
    (0x001b7030, account_mem_dtor_a, "cFEStateNetAccountMem_dtor"),
    (0x001b7088, account_mem_init_a, "cFEStateNetAccountMem_Init"),
    (
        0x001b70a8,
        account_mem_clear_account_strings_a,
        "cFEStateNetAccountMem_ClearAccountStrings",
    ),
    (
        0x001b7650,
        account_mem_show_popup_a,
        "cFEStateNetAccountMem_ShowPopup",
    ),
    (
        0x001b7778,
        account_mem_store_account_strings_a,
        "cFEStateNetAccountMem_StoreAccountStrings",
    ),
    (
        0x001b77a8,
        account_mem_update_state_01_a,
        "cFEStateNetAccountMem_UpdateState01",
    ),
    (
        0x001b77c8,
        account_mem_update_state_02_a,
        "cFEStateNetAccountMem_UpdateState02",
    ),
    (
        0x001b7820,
        account_mem_update_state_06_a,
        "cFEStateNetAccountMem_UpdateState06",
    ),
    (
        0x001b78f0,
        account_mem_update_state_08_a,
        "cFEStateNetAccountMem_UpdateState08",
    ),
    (
        0x001b7938,
        account_mem_update_state_0c_a,
        "cFEStateNetAccountMem_UpdateState0C",
    ),
    (
        0x001b7a08,
        account_mem_update_state_0e_a,
        "cFEStateNetAccountMem_UpdateState0E",
    ),
    (
        0x001b7a50,
        account_mem_update_state_10_a,
        "cFEStateNetAccountMem_UpdateState10",
    ),
    (
        0x001b7a98,
        account_mem_update_state_14_a,
        "cFEStateNetAccountMem_UpdateState14",
    ),
    (
        0x001b7bc0,
        account_mem_update_state_16_a,
        "cFEStateNetAccountMem_UpdateState16",
    ),
    (
        0x001b7c28,
        account_mem_update_state_1a_a,
        "cFEStateNetAccountMem_UpdateState1A",
    ),
    (
        0x001b7c70,
        account_mem_update_state_1b_a,
        "cFEStateNetAccountMem_UpdateState1B",
    ),
    (
        0x001b7cb8,
        account_mem_update_a,
        "cFEStateNetAccountMem_Update",
    ),
    (
        0x001b84d8,
        account_mem_on_child_event_a,
        "cFEStateNetAccountMem_OnChildEvent",
    ),
    (0x001b8860, account_mem_v24_a, "cFEStateNetAccountMem_v24"),
    (
        0x001b8890,
        account_mem_popup_id_to_state_a,
        "cFEStateNetAccountMem_PopupIdToState",
    ),
    (0x001b88f0, step1_ctor_a, "cFEStateCreateStep1_ctor"),
    (0x001b8960, step1_init_a, "cFEStateCreateStep1_Init"),
    (0x001b89e8, step1_update_a, "cFEStateCreateStep1_Update"),
    (
        0x001b8a08,
        step1_transition_in_a,
        "cFEStateCreateStep1_TransitionIn",
    ),
    (
        0x001b8aa0,
        step1_on_widget_created_a,
        "cFEStateCreateStep1_OnWidgetCreated",
    ),
    (
        0x001b8c38,
        step1_on_widget_action_a,
        "cFEStateCreateStep1_OnWidgetAction",
    ),
    (
        0x001b9088,
        step1_fill_help_popup_a,
        "cFEStateCreateStep1_v25",
    ),
    (
        0x001b91c8,
        step1_on_save_account_answer_a,
        "cFEStateCreateStep1_OnSaveAccountAnswer",
    ),
    (
        0x001b92c8,
        step1_on_edit_done_popup_event_a,
        "cFEStateCreateStep1_OnEditDonePopupEvent",
    ),
    (
        0x001b9428,
        step1_on_child_event_a,
        "cFEStateCreateStep1_OnChildEvent",
    ),
    (0x001b9488, step1_on_net_event_a, "cFEStateCreateStep1_v31"),
    (
        0x001b9558,
        step1_all_fields_filled_a,
        "cFEStateCreateStep1_AllFieldsFilled",
    ),
    (
        0x001b95c0,
        step1_set_account_name_text_a,
        "cFEStateCreateStep1_SetAccountNameText",
    ),
    (
        0x001b9610,
        step1_set_password_text_a,
        "cFEStateCreateStep1_SetPasswordText",
    ),
    (
        0x001b9678,
        step1_set_confirm_password_text_a,
        "cFEStateCreateStep1_SetConfirmPasswordText",
    ),
    (
        0x001b96e0,
        step1_set_email_text_a,
        "cFEStateCreateStep1_SetEmailText",
    ),
    (
        0x001b9740,
        step1_set_inform_selection_a,
        "cFEStateCreateStep1_SetInformSelection",
    ),
    (
        0x001b97b0,
        step1_set_share_info_selection_a,
        "cFEStateCreateStep1_SetShareInfoSelection",
    ),
    (
        0x001b9820,
        step1_on_keyboard_done_a,
        "cFEStateCreateStep1_OnKeyboardDone",
    ),
    (
        0x001b9950,
        step1_set_truncated_text_a,
        "cFEStateCreateStep1_SetTruncatedText",
    ),
    (
        0x001b9b18,
        step1_validate_email_a,
        "cFEStateCreateStep1_ValidateEmail",
    ),
    (
        0x001b9cd8,
        step1_is_email_format_valid_a,
        "cFEStateCreateStep1_IsEmailFormatValid",
    ),
    (
        0x001b9d68,
        step1_validate_account_name_a,
        "cFEStateCreateStep1_ValidateAccountName",
    ),
    (
        0x001b9f68,
        step1_char_in_range_a,
        "cFEStateCreateStep1_CharInRange",
    ),
    (
        0x001b9fa0,
        step1_validate_password_a,
        "cFEStateCreateStep1_ValidatePassword",
    ),
    (
        0x001ba110,
        step1_validate_fields_a,
        "cFEStateCreateStep1_ValidateFields",
    ),
    (
        0x001ba178,
        step1_backup_account_info_a,
        "cFEStateCreateStep1_BackupAccountInfo",
    ),
    (
        0x001ba218,
        step1_restore_account_info_a,
        "cFEStateCreateStep1_RestoreAccountInfo",
    ),
    (
        0x001ba280,
        step1_submit_edits_a,
        "cFEStateCreateStep1_SubmitEdits",
    ),
    (
        0x001ba358,
        step1_detect_changes_a,
        "cFEStateCreateStep1_DetectChanges",
    ),
    (0x001c1c50, ssx_world_ctor_a, "cFEStateNetSSXWorld_ctor"),
    (0x001c1c90, ssx_world_init_a, "cFEStateNetSSXWorld_Init"),
    (0x001c1d10, ssx_world_update_a, "cFEStateNetSSXWorld_Update"),
    (
        0x001c1d30,
        ssx_world_fill_help_popup_a,
        "cFEStateNetSSXWorld_v25",
    ),
    (
        0x001c1e08,
        ssx_world_on_widget_created_a,
        "cFEStateNetSSXWorld_OnWidgetCreated",
    ),
    (
        0x001c1ea8,
        ssx_world_on_widget_action_a,
        "cFEStateNetSSXWorld_OnWidgetAction",
    ),
    (
        0x001c20f8,
        quick_messages_ctor_a,
        "cFEStateNetQuickMessages_ctor",
    ),
    (
        0x001c2138,
        quick_messages_init_a,
        "cFEStateNetQuickMessages_Init",
    ),
    (
        0x001c21a0,
        quick_messages_update_a,
        "cFEStateNetQuickMessages_Update",
    ),
    (
        0x001c21c0,
        quick_messages_fill_help_popup_a,
        "cFEStateNetQuickMessages_v25",
    ),
    (
        0x001c2298,
        quick_messages_on_widget_created_a,
        "cFEStateNetQuickMessages_OnWidgetCreated",
    ),
    (
        0x001c23c0,
        quick_messages_transition_in_a,
        "cFEStateNetQuickMessages_TransitionIn",
    ),
    (
        0x001c2418,
        quick_messages_refresh_all_a,
        "cFEStateNetQuickMessages_RefreshAll",
    ),
    (
        0x001c2578,
        quick_messages_set_text_ellipsized_a,
        "cFEStateNetQuickMessages_SetTextEllipsized",
    ),
    (
        0x001c2740,
        quick_messages_on_widget_action_a,
        "cFEStateNetQuickMessages_OnWidgetAction",
    ),
    (
        0x001c2a18,
        quick_messages_store_edited_message_a,
        "cFEStateNetQuickMessages_StoreEditedMessage",
    ),
    (
        0x001c2b48,
        quick_messages_on_child_event_a,
        "cFEStateNetQuickMessages_OnChildEvent",
    ),
    (
        0x001c2ba8,
        quick_messages_on_reset_popup_event_a,
        "cFEStateNetQuickMessages_OnResetPopupEvent",
    ),
    (
        0x001c2c50,
        quick_messages_on_save_popup_event_a,
        "cFEStateNetQuickMessages_OnSavePopupEvent",
    ),
    (0x001de908, account_mem_v29_a, "cFEStateNetAccountMem_v29"),
    (0x001de910, account_mem_v32_a, "cFEStateNetAccountMem_v32"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, GAME_GP, Rng, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3};

    // This module's private range: the gate word, the magic and every fixture object.
    const DATA8: u32 = 0x011c_0000;
    const GATE: u32 = 0x011c_f000;
    const MAGIC: u32 = 0x4e31_3508;

    const THIS: u32 = DATA8; // 0x1000 bytes: the state under test
    const CHILD: u32 = DATA8 + 0x1000;
    const ENGINE: u32 = DATA8 + 0x1100;
    const OWNER: u32 = DATA8 + 0x1200;
    const MANAGER: u32 = DATA8 + 0x1300;
    const POPUP: u32 = DATA8 + 0x1400; // 0x200 bytes
    const LOCALE: u32 = DATA8 + 0x1600;
    const APP_OBJECT: u32 = DATA8 + 0x1640; // 0x100 bytes
    const RECORD: u32 = DATA8 + 0x1800; // 0x100 bytes
    const STRINGS: u32 = DATA8 + 0x1900; // 8 strings of 0x40 bytes: length word, then the text
    const WIDGET: u32 = DATA8 + 0x1b00;
    const SCREEN: u32 = DATA8 + 0x1c00;
    const SCREEN_OWNER: u32 = DATA8 + 0x1d00;
    const STATES: u32 = DATA8 + 0x1d80;
    const KEYBOARD: u32 = DATA8 + 0x1e00;
    const FONT: u32 = DATA8 + 0x1f00;
    const LOBBY: u32 = DATA8 + 0x1f80;
    const CONFIRM: u32 = DATA8 + 0x2000;
    const TEXT_WIDGET: u32 = DATA8 + 0x2100;
    const ROW_WIDGETS: u32 = DATA8 + 0x2200; // ten widgets of 0x100 bytes
    const INSTANCE: u32 = DATA8 + 0x2c00;
    const INTERFACE: u32 = DATA8 + 0x2c40;
    const STORED_MESSAGE: u32 = DATA8 + 0x2d00;
    const TABLE: u32 = DATA8 + 0x2e00; // the shared vtable (0x120 bytes)
    const RESULT: u32 = DATA8 + 0x7000;
    const JOURNAL: u32 = DATA8 + 0x8000;
    const SCRIPT: u32 = DATA8 + 0xa000;
    const CALL_COUNT: u32 = DATA8 + 0xb000;
    const UNWIND_AT: u32 = DATA8 + 0xb004;
    const BOX_WIDTH: u32 = DATA8 + 0xb008;
    const FOUND_INDEX: u32 = DATA8 + 0xb00c;
    /// The entry under test (the fake treats `OnWidgetCreated`'s private text differently).
    const ENTRY_WORD: u32 = DATA8 + 0xb010;
    /// Nonzero: the account-memory text fixture. `UStr_Sprintf` and `UStr_SprintfAsciiFmt` run
    /// as the real generated bodies (folded: the typed side formats natively) and the
    /// localization method answers real wide texts and formats.
    const OWN_TEXT: u32 = DATA8 + 0xb014;
    /// The wide texts of the account-memory fixture, 0x100 bytes each.
    const LOC_TEXT: u32 = DATA8 + 0x4000;
    const SENTINEL_VALUE: u32 = 0x1357_9bdf;
    /// The next free address of the bump heap the string-text fixtures allocate from.
    const BUMP: u32 = DATA8 + 0xb018;
    const HEAP: u32 = DATA8 + 0xc000;
    /// `D_0048DCD4`, the shared empty string of the string library.
    const BX_EMPTY: u32 = 0x0048_dcd4;
    const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
    const EA_MEM_FREE: u32 = 0x0031_7e98;
    const MEMCPY: u32 = 0x0041_605c;
    /// The synthetic target of widget slot 20 (`getSize`): the fixture table maps every slot
    /// at offset `n` to `fakes::FAKE + n`.
    const SYN_GET_SIZE: u32 = fakes::FAKE + 160;

    // The string at 0..8 (`strings`): its data pointer is `STRINGS + 0x40 * n + 8`.
    fn string_at(n: u32) -> u32 {
        STRINGS + 0x40 * n + 8
    }

    fn w32(c: &mut Cpu, address: u32, value: u32) {
        c.bus.write32(address, value);
    }

    fn r32(c: &mut Cpu, address: u32) -> u32 {
        c.bus.read32(address)
    }

    fn put_str(c: &mut Cpu, address: u32, text: &str) {
        for (index, byte) in text.bytes().enumerate() {
            c.bus.write8(address + index as u32, byte);
        }
        c.bus.write8(address + text.len() as u32, 0);
    }

    fn get_bytes(c: &mut Cpu, address: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        while bytes.len() < 255 {
            let byte = c.bus.read8(address + bytes.len() as u32);
            if byte == 0 {
                break;
            }
            bytes.push(byte);
        }
        bytes
    }

    fn text_hash(text: &[u8]) -> u32 {
        crate::ui_boundaries::str_hash_bytes(text)
    }

    fn put_wide(c: &mut Cpu, address: u32, text: &str) {
        for (index, unit) in text.encode_utf16().enumerate() {
            c.bus.write16(address + 2 * index as u32, unit);
        }
        c.bus
            .write16(address + 2 * text.encode_utf16().count() as u32, 0);
    }

    /// The localized texts the account-memory fixture answers by key (the address of the key
    /// string in the image): formats whose conversions match what each caller passes
    /// (`%d` for the literal numbers, `%s` for the slot-number text and the names).
    const LOC_KEYS: [(u32, &str); 21] = [
        (0x0046_42e0, "Big Login"),
        (0x0046_3f20, "slot %d: %s missing"),
        (0x0046_4588, "%d of %d too small"),
        (0x0046_44d8, "no card %s"),
        (0x0046_4608, "load failed %s"),
        (0x0046_4628, "save failed %s"),
        (0x0046_4640, "delete failed %s"),
        (0x0046_44f0, "format failed %s"),
        (0x0046_3f58, "loading %s"),
        (0x0046_42f8, "login %s?"),
        (0x0046_4310, "working %s"),
        (0x0046_4330, "format %s?"),
        (0x0046_4348, "finishing %s"),
        (0x0046_4360, "delete?"),
        (0x0046_4380, "deleting"),
        (0x0046_4398, "remove %s?"),
        (0x0045_dc90, "unformatted %s"),
        (0x0046_44a8, "%s too long (%d)"),
        (0x0046_44c0, "%s: %s"),
        (0x0046_4508, "pending %s"),
        (0, "other"),
    ];

    /// The account-memory text fixture: real wide texts, folded producers.
    fn own_text(c: &mut Cpu) {
        w32(c, OWN_TEXT, 1);
        for (index, (_, text)) in LOC_KEYS.iter().enumerate() {
            put_wide(c, LOC_TEXT + 0x100 * index as u32, text);
        }
    }

    /// The wide text answering the localization key with hash `hash`.
    fn loc_answer(c: &mut Cpu, hash: u32) -> u32 {
        for (index, (key, _)) in LOC_KEYS.iter().enumerate() {
            if *key != 0 && hash_string(c, *key) == hash {
                return LOC_TEXT + 0x100 * index as u32;
            }
        }
        LOC_TEXT + 0x100 * (LOC_KEYS.len() as u32 - 1)
    }

    /// What the fake `StrHash` answers for the string at `address`.
    fn hash_string(c: &mut Cpu, address: u32) -> u32 {
        let bytes = get_bytes(c, address);
        text_hash(&bytes)
    }

    /// A string object: length word, text; its data pointer.
    fn put_string(c: &mut Cpu, n: u32, text: &str) -> u32 {
        let data = string_at(n);
        w32(c, data - 8, text.len() as u32);
        put_str(c, data, text);
        data
    }

    fn wide(address: u32, seed: u32) -> u64 {
        match seed % 3 {
            0 => address as u64,
            1 => 0x1234_5678_0000_0000 | address as u64,
            _ => 0xffff_ffff_0000_0000 | address as u64,
        }
    }

    /// A word whose low half is zero but which is not zero.
    const WIDE_NONZERO: u64 = 0x1_0000_0000;

    // ------------------------------------------------------------ scripted callee answers

    /// Calls `values.len()` answers of `target`, cycling.
    fn script(c: &mut Cpu, target: u32, values: &[u64]) {
        assert!(!values.is_empty() && values.len() <= 3);
        for slot in 0..24u32 {
            let entry = SCRIPT + 0x28 * slot;
            let used = r32(c, entry);
            if used == 0 || used == target {
                w32(c, entry, target);
                w32(c, entry + 4, values.len() as u32);
                w32(c, entry + 8, 0);
                for (index, value) in values.iter().enumerate() {
                    c.bus.write64(entry + 0x10 + 8 * index as u32, *value);
                }
                return;
            }
        }
        panic!("script table full");
    }

    fn scripted(c: &mut Cpu, target: u32) -> Option<u64> {
        for slot in 0..24u32 {
            let entry = SCRIPT + 0x28 * slot;
            if r32(c, entry) == target {
                let count = r32(c, entry + 4);
                let nth = r32(c, entry + 8);
                w32(c, entry + 8, nth + 1);
                return Some(c.bus.read64(entry + 0x10 + 8 * (nth % count)));
            }
        }
        None
    }

    // ------------------------------------------------------------ the fake callee

    /// Callees with more than four register arguments: how many are journalled in RAM (the
    /// oracle itself compares a0..a3).
    fn wide_arguments(target: u32) -> usize {
        match target {
            SHOW_POPUP | NET_FE_STATE_OPEN_KEYBOARD_TEXT_ID | BX_STRING_FORMAT => 7,
            ACCOUNT_MEM_CTOR => 6,
            OPTIONS_DEVICE_SELECT_CTOR => 5,
            _ => 0,
        }
    }

    fn private_stack(pointer: u32) -> bool {
        (difftest::SP - 0x4000..difftest::SP).contains(&pointer)
    }

    /// The entries whose `cBXString` code runs for real on both sides (the old body's calls and
    /// the typed side's owned-text cores).
    fn text_entry(c: &mut Cpu) -> bool {
        matches!(r32(c, ENTRY_WORD), 0x001c_2468 | 0x0026_0e50)
    }

    /// The string-library callees the old body of a text entry runs as their generated bodies.
    fn real_string_body(target: u32) -> Option<fn(&mut Cpu)> {
        Some(match target {
            0x0031_7fe8 => ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_80b8 => ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_8260 => ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_82d8 => ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_8448 => ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_84e8 => ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_8910 => ssx3_game_base::difftest::fakes::deleted_body,
            _ => return None,
        })
    }

    /// The allocator and string leaves (`new`, `free`, `memcpy`, `strlen`): a text entry gets a
    /// bump allocator (both sides advance it alike) and plain `memcpy`/`strlen`; every other
    /// entry runs the generated body, as before these slots were hooked.
    fn leaf(c: &mut Cpu, target: u32) -> bool {
        let text = text_entry(c);
        let ra = c.g[RA][0] as u32;
        match target {
            OPERATOR_NEW_NAMED if text => {
                let size = c.g[A0][0] as u32;
                let at = r32(c, BUMP);
                w32(c, BUMP, at + ((size + 0xf) & !0xf));
                c.g[V0][0] = at as u64;
                c.pc = ra;
            }
            EA_MEM_FREE if text => {
                c.g[V0][0] = 0;
                c.pc = ra;
            }
            MEMCPY if text => {
                let destination = c.g[A0][0] as u32;
                let source = c.g[A1][0] as u32;
                let count = u32::min(c.g[A2][0] as u32, 0x400);
                for index in 0..count {
                    let byte = c.bus.read8(source.wrapping_add(index));
                    c.bus.write8(destination.wrapping_add(index), byte);
                }
                c.g[V0][0] = c.g[A0][0];
                c.pc = ra;
            }
            STRLEN if text => {
                let at = c.g[A0][0] as u32;
                let mut length = 0u32;
                while length < 0x400 && c.bus.read8(at.wrapping_add(length)) != 0 {
                    length += 1;
                }
                c.g[V0][0] = length as u64;
                c.pc = ra;
            }
            OPERATOR_NEW_NAMED => ssx3_game_base::difftest::fakes::deleted_body(c),
            EA_MEM_FREE => ssx3_game_base::difftest::fakes::deleted_body(c),
            MEMCPY => ssx3_game_base::difftest::fakes::deleted_body(c),
            // `strlen`'s port (the slot's body before the hook): the text fittings' typed side
            // calls it, and the typed side runs no generated code (replay has none).
            STRLEN => fakes::fall_back_from(c, fake_00416810),
            _ => return false,
        }
        true
    }

    fn fake(c: &mut Cpu, target: u32) {
        if leaf(c, target) {
            return;
        }
        if text_entry(c) {
            // `Format` is folded (the typed side formats natively); the other string-library
            // callees run as generated bodies, their entries dropped by the test's map.
            if target == BX_STRING_FORMAT {
                return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
            }
            if target == BX_STRING_CTOR_CSTR && r32(c, ENTRY_WORD) == 0x0026_0e50 {
                // Both sides call the same public constructor for the two named errors.
                return fakes::fall_back_from(c, fake_003182d8);
            }
            if let Some(body) = real_string_body(target) {
                return body(c);
            }
        }
        // The old body of `RefreshMessage` formats the row label with `sprintf`; the typed side
        // formats natively.
        if r32(c, ENTRY_WORD) == 0x001c_2468 && target == SPRINTF {
            return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
        }
        // `OnWidgetCreated` formats each row name privately and hashes it: the old body's
        // `sprintf` and the `StrHash` of that stack text run as the real generated bodies (they
        // take no call index, answer or unwind point; the typed side formats and hashes natively).
        if r32(c, ENTRY_WORD) == 0x001c_2298 {
            if target == SPRINTF {
                return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
            }
            if target == STR_HASH && private_stack(c.g[A0][0] as u32) {
                return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
            }
        }
        // The validators' popup configuration object is gone from the typed bodies: the old
        // body's constructor and destructor run for real (they touch only that stack local) with
        // their calls out of the comparison.
        if matches!(r32(c, ENTRY_WORD), 0x001b_9b18 | 0x001b_9d68 | 0x001b_9fa0) {
            if target == POPUP_CONFIRM_CFG_CTOR {
                return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
            }
            if target == POPUP_CONFIRM_CFG_DTOR {
                return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
            }
        }
        // The fitting loop measures natively: the old body's `Font_MeasureText` runs for real
        // (folded) on the planted font.
        if matches!(r32(c, ENTRY_WORD), 0x001b_9950 | 0x001c_2578) && target == FONT_MEASURE_TEXT {
            return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
        }
        // The default quick message is escaped natively by the typed side.
        if matches!(r32(c, ENTRY_WORD), 0x001c_2740 | 0x001c_2468)
            && target == USTR_TO_ESCAPED_ASCII
        {
            return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
        }
        if r32(c, OWN_TEXT) != 0 {
            if target == USTR_SPRINTF {
                return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
            }
            if target == USTR_SPRINTF_ASCII_FMT {
                return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
            }
        }
        let n = r32(c, CALL_COUNT);
        // The text fitting cuts one character per round, each round asking for the font.
        let limit = if matches!(r32(c, ENTRY_WORD), 0x001b_9950 | 0x001c_2578) {
            600
        } else {
            96
        };
        assert!(n < limit, "unbounded front-end fixture");
        w32(c, CALL_COUNT, n + 1);
        let words = wide_arguments(target);
        if words != 0 {
            let record = JOURNAL + n * 0x40;
            w32(c, record, target);
            for index in 0..words {
                let mut value = c.g[A0 + index][0];
                // The "stack pointers are equal" rule of the oracle: the old body's local
                // buffers and the typed scratch window live at different offsets of the test
                // stack window, so a pointer into it is journaled as a marker, not its address.
                let window = difftest::SP - 0x4000..difftest::SP;
                if window.contains(&(value as u32)) {
                    value = 0x5354_4143_4b00_0000;
                }
                c.bus.write64(record + 8 + 8 * index as u32, value);
            }
        }
        let a0 = c.g[A0][0] as u32;
        let a1 = c.g[A1][0] as u32;
        let a2 = c.g[A2][0] as u32;
        // Callees that write through a pointer argument do it before they answer.
        match target {
            SPRINTF => {
                let text = format!("row{}", a2);
                put_str(c, a0, &text);
            }
            FONT_MEASURE_TEXT => {
                let length = get_bytes(c, a1).len() as f32;
                w32(c, a2, 0);
                w32(c, a2 + 4, 0);
                w32(c, a2 + 8, (length * 10.0).to_bits());
                w32(c, a2 + 12, 0);
            }
            SYN_GET_SIZE => {
                let width = r32(c, BOX_WIDTH);
                w32(c, a1, width);
                w32(c, a1 + 4, 0);
                w32(c, a1 + 8, 0);
                w32(c, a1 + 12, 0);
            }
            UI_LIST_BOX_FIND_ITEM_BY_VALUE => {
                let index = c.bus.read8(FOUND_INDEX);
                c.bus.write8(a2, index);
            }
            BX_STRING_CTOR_CSTR => w32(c, a0, string_at(7)),
            _ => {}
        }
        fakes::fake_call(c, target);
        let mut answer = c.g[V0][0];
        match target {
            STR_HASH => answer = sx(hash_string(c, a0)),
            t if t == fakes::FAKE + 32 && r32(c, OWN_TEXT) != 0 => {
                answer = loc_answer(c, a1) as u64
            }
            NET_FE_STATE_GET_POPUP => answer = POPUP as u64,
            UI_TEXT_GET_FONT => answer = FONT as u64,
            BE_LIBRARY_GET_INSTANCE => answer = INSTANCE as u64,
            BE_LIBRARY_GET_INTERFACE => answer = INTERFACE as u64,
            _ => {}
        }
        if let Some(value) = scripted(c, target) {
            answer = value;
        }
        for (index, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix((target as u64) << 32 ^ (n as u64) << 8 ^ index as u64);
        }
        c.f[12] = fakes::mix(target as u64 ^ n as u64) as u32;
        c.f[13] = fakes::mix(target as u64 ^ n as u64 ^ 0x1234) as u32;
        c.g[V0][0] = answer;
        if n == r32(c, UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    /// Calls to the synthetic vtable targets.
    fn miss(c: &mut Cpu, target: u32) {
        fake(c, target);
    }

    macro_rules! gated_fakes {
        ($(($fake:ident, $slot:path, $old:path, $address:expr)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c);
                    }
                    fake(c, $address);
                }
            )*

            fn install_fakes() {
                $(fakes::hook(ssx3_game_base::ports::named(stringify!($slot)), $fake);)*
            }
        };
    }

    gated_fakes!(
        (
            fake_00317e30,
            ssx3_ee::s10::OVERRIDE_00317E30,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_7e30
        ), // operator_new_named
        (
            fake_00317e98,
            ssx3_ee::s10::OVERRIDE_00317E98,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_7e98
        ), // EA_MemFree
        (
            fake_0041605c,
            ssx3_ee::s15::OVERRIDE_0041605C,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_605c
        ), // memcpy
        (
            fake_00416810,
            ssx3_ee::s15::OVERRIDE_00416810,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_6810
        ), // strlen
        (
            fake_0014dc80,
            ssx3_ee::s01::OVERRIDE_0014DC80,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_dc80
        ), // BELibrary_GetInstance
        (
            fake_0014dd58,
            ssx3_ee::s01::OVERRIDE_0014DD58,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_dd58
        ), // BELibrary_GetInterface
        (
            fake_0014f678,
            ssx3_ee::s01::OVERRIDE_0014F678,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_f678
        ), // BEOptionInt_GetQuickMessageKey
        (
            fake_0014f6a8,
            ssx3_ee::s01::OVERRIDE_0014F6A8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_f6a8
        ), // BEOptionInt_GetQuickMessage
        (
            fake_0014f6e8,
            ssx3_ee::s01::OVERRIDE_0014F6E8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_f6e8
        ), // BEOptionInt_ResetQuickMessage
        (
            fake_0014f758,
            ssx3_ee::s01::OVERRIDE_0014F758,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_f758
        ), // BEOptionInt_ResetQuickMessages
        (
            fake_001887a0,
            ssx3_ee::s02::OVERRIDE_001887A0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0018_87a0
        ), // cFEStateOptions_ctor
        (
            fake_0018d7f0,
            ssx3_ee::s02::OVERRIDE_0018D7F0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0018_d7f0
        ), // cFEStateOptionsDeviceSelect_ctor
        (
            fake_001a8500,
            ssx3_ee::s03::OVERRIDE_001A8500,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_8500
        ), // NetFEState_ctor
        (
            fake_001a85d0,
            ssx3_ee::s03::OVERRIDE_001A85D0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_85d0
        ), // NetFEState_dtor
        (
            fake_001a8768,
            ssx3_ee::s03::OVERRIDE_001A8768,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_8768
        ), // NetFEState_Init
        (
            fake_001a8770,
            ssx3_ee::s03::OVERRIDE_001A8770,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_8770
        ), // NetFEState_Update
        (
            fake_001a8918,
            ssx3_ee::s03::OVERRIDE_001A8918,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_8918
        ), // NetFEState_OnWidgetAction
        (
            fake_001a8a40,
            ssx3_ee::s03::OVERRIDE_001A8A40,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_8a40
        ), // NetFEState_GotoNextState
        (
            fake_001a8e40,
            ssx3_ee::s03::OVERRIDE_001A8E40,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_8e40
        ), // NetFEState_HandleNetEvent
        (
            fake_001a9150,
            ssx3_ee::s03::OVERRIDE_001A9150,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_9150
        ), // NetFEState_OpenKeyboardTextId
        (
            fake_001a97b8,
            ssx3_ee::s03::OVERRIDE_001A97B8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_97b8
        ), // NetFEState_OnChildEvent
        (
            fake_001a98b8,
            ssx3_ee::s03::OVERRIDE_001A98B8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_98b8
        ), // NetFEState_MakePasswordMask
        (
            fake_001a9930,
            ssx3_ee::s03::OVERRIDE_001A9930,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_9930
        ), // NetFEState_ShowDisconnectedPopup
        (
            fake_001a9a18,
            ssx3_ee::s03::OVERRIDE_001A9A18,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_9a18
        ), // NetFEState_FillYesNoList
        (
            fake_001a9b58,
            ssx3_ee::s03::OVERRIDE_001A9B58,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_9b58
        ), // NetFEState_OpenMessenger
        (
            fake_001a9bc0,
            ssx3_ee::s03::OVERRIDE_001A9BC0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_9bc0
        ), // NetFEState_ShowPopup
        (
            fake_001a9c50,
            ssx3_ee::s03::OVERRIDE_001A9C50,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_9c50
        ), // NetFEState_GetPopup
        (
            fake_001abf70,
            ssx3_ee::s03::OVERRIDE_001ABF70,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_bf70
        ), // FEScreenBlank_ctor
        (
            fake_001abfa8,
            ssx3_ee::s03::OVERRIDE_001ABFA8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_bfa8
        ), // FEScreenBlank_Init
        (
            fake_001ad130,
            ssx3_ee::s03::OVERRIDE_001AD130,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_d130
        ), // cFEStateSelectPersona_ctor
        (
            fake_001b6ed0,
            ssx3_ee::s03::OVERRIDE_001B6ED0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_6ed0
        ), // cFEStateNetAccountMem_ctor
        (
            fake_001b70a8,
            ssx3_ee::s03::OVERRIDE_001B70A8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_70a8
        ), // cFEStateNetAccountMem_ClearAccountStrings
        (
            fake_001b70d0,
            ssx3_ee::s03::OVERRIDE_001B70D0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_70d0
        ), // cFEStateNetAccountMem_SetState
        (
            fake_001b7650,
            ssx3_ee::s03::OVERRIDE_001B7650,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_7650
        ), // cFEStateNetAccountMem_ShowPopup
        (
            fake_001b7778,
            ssx3_ee::s03::OVERRIDE_001B7778,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_7778
        ), // cFEStateNetAccountMem_StoreAccountStrings
        (
            fake_001b77a8,
            ssx3_ee::s03::OVERRIDE_001B77A8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_77a8
        ), // cFEStateNetAccountMem_UpdateState01
        (
            fake_001b77c8,
            ssx3_ee::s03::OVERRIDE_001B77C8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_77c8
        ), // cFEStateNetAccountMem_UpdateState02
        (
            fake_001b7820,
            ssx3_ee::s03::OVERRIDE_001B7820,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_7820
        ), // cFEStateNetAccountMem_UpdateState06
        (
            fake_001b78f0,
            ssx3_ee::s03::OVERRIDE_001B78F0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_78f0
        ), // cFEStateNetAccountMem_UpdateState08
        (
            fake_001b7938,
            ssx3_ee::s03::OVERRIDE_001B7938,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_7938
        ), // cFEStateNetAccountMem_UpdateState0C
        (
            fake_001b7a08,
            ssx3_ee::s03::OVERRIDE_001B7A08,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_7a08
        ), // cFEStateNetAccountMem_UpdateState0E
        (
            fake_001b7a50,
            ssx3_ee::s03::OVERRIDE_001B7A50,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_7a50
        ), // cFEStateNetAccountMem_UpdateState10
        (
            fake_001b7a98,
            ssx3_ee::s03::OVERRIDE_001B7A98,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_7a98
        ), // cFEStateNetAccountMem_UpdateState14
        (
            fake_001b7bc0,
            ssx3_ee::s03::OVERRIDE_001B7BC0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_7bc0
        ), // cFEStateNetAccountMem_UpdateState16
        (
            fake_001b7c28,
            ssx3_ee::s03::OVERRIDE_001B7C28,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_7c28
        ), // cFEStateNetAccountMem_UpdateState1A
        (
            fake_001b7c70,
            ssx3_ee::s03::OVERRIDE_001B7C70,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_7c70
        ), // cFEStateNetAccountMem_UpdateState1B
        (
            fake_001b7e40,
            ssx3_ee::s03::OVERRIDE_001B7E40,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_7e40
        ), // cFEStateNetAccountMem_ShowErrorPopup
        (
            fake_001b8238,
            ssx3_ee::s03::OVERRIDE_001B8238,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_8238
        ), // cFEStateNetAccountMem_FormatNotDetectedText
        (
            fake_001b83c0,
            ssx3_ee::s03::OVERRIDE_001B83C0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_83c0
        ), // cFEStateNetAccountMem_FormatFailedText
        (
            fake_001b8890,
            ssx3_ee::s03::OVERRIDE_001B8890,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_8890
        ), // cFEStateNetAccountMem_PopupIdToState
        (
            fake_001b91c8,
            ssx3_ee::s03::OVERRIDE_001B91C8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_91c8
        ), // cFEStateCreateStep1_OnSaveAccountAnswer
        (
            fake_001b92c8,
            ssx3_ee::s03::OVERRIDE_001B92C8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_92c8
        ), // cFEStateCreateStep1_OnEditDonePopupEvent
        (
            fake_001b9558,
            ssx3_ee::s03::OVERRIDE_001B9558,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_9558
        ), // cFEStateCreateStep1_AllFieldsFilled
        (
            fake_001b95c0,
            ssx3_ee::s03::OVERRIDE_001B95C0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_95c0
        ), // cFEStateCreateStep1_SetAccountNameText
        (
            fake_001b9610,
            ssx3_ee::s03::OVERRIDE_001B9610,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_9610
        ), // cFEStateCreateStep1_SetPasswordText
        (
            fake_001b9678,
            ssx3_ee::s03::OVERRIDE_001B9678,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_9678
        ), // cFEStateCreateStep1_SetConfirmPasswordText
        (
            fake_001b96e0,
            ssx3_ee::s03::OVERRIDE_001B96E0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_96e0
        ), // cFEStateCreateStep1_SetEmailText
        (
            fake_001b9740,
            ssx3_ee::s03::OVERRIDE_001B9740,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_9740
        ), // cFEStateCreateStep1_SetInformSelection
        (
            fake_001b97b0,
            ssx3_ee::s03::OVERRIDE_001B97B0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_97b0
        ), // cFEStateCreateStep1_SetShareInfoSelection
        (
            fake_001b9820,
            ssx3_ee::s03::OVERRIDE_001B9820,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_9820
        ), // cFEStateCreateStep1_OnKeyboardDone
        (
            fake_001b9950,
            ssx3_ee::s03::OVERRIDE_001B9950,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_9950
        ), // cFEStateCreateStep1_SetTruncatedText
        (
            fake_001b9b18,
            ssx3_ee::s03::OVERRIDE_001B9B18,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_9b18
        ), // cFEStateCreateStep1_ValidateEmail
        (
            fake_001b9cd8,
            ssx3_ee::s03::OVERRIDE_001B9CD8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_9cd8
        ), // cFEStateCreateStep1_IsEmailFormatValid
        (
            fake_001b9d68,
            ssx3_ee::s03::OVERRIDE_001B9D68,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_9d68
        ), // cFEStateCreateStep1_ValidateAccountName
        (
            fake_001b9f68,
            ssx3_ee::s03::OVERRIDE_001B9F68,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_9f68
        ), // cFEStateCreateStep1_CharInRange
        (
            fake_001b9fa0,
            ssx3_ee::s03::OVERRIDE_001B9FA0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_9fa0
        ), // cFEStateCreateStep1_ValidatePassword
        (
            fake_001ba110,
            ssx3_ee::s03::OVERRIDE_001BA110,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_a110
        ), // cFEStateCreateStep1_ValidateFields
        (
            fake_001ba178,
            ssx3_ee::s03::OVERRIDE_001BA178,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_a178
        ), // cFEStateCreateStep1_BackupAccountInfo
        (
            fake_001ba218,
            ssx3_ee::s03::OVERRIDE_001BA218,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_a218
        ), // cFEStateCreateStep1_RestoreAccountInfo
        (
            fake_001ba280,
            ssx3_ee::s03::OVERRIDE_001BA280,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_a280
        ), // cFEStateCreateStep1_SubmitEdits
        (
            fake_001ba358,
            ssx3_ee::s03::OVERRIDE_001BA358,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_a358
        ), // cFEStateCreateStep1_DetectChanges
        (
            fake_001ba3e0,
            ssx3_ee::s03::OVERRIDE_001BA3E0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_a3e0
        ), // cFEStateCreateStep2_ctor
        (
            fake_001bfbb8,
            ssx3_ee::s03::OVERRIDE_001BFBB8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001b_fbb8
        ), // cFEStateOnlineMainMenu_ctor
        (
            fake_001c0418,
            ssx3_ee::s03::OVERRIDE_001C0418,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_0418
        ), // cFEStateOnlineAgreement_ctor
        (
            fake_001c1c50,
            ssx3_ee::s03::OVERRIDE_001C1C50,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_1c50
        ), // cFEStateNetSSXWorld_ctor
        (
            fake_001c20f8,
            ssx3_ee::s03::OVERRIDE_001C20F8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_20f8
        ), // cFEStateNetQuickMessages_ctor
        (
            fake_001c2418,
            ssx3_ee::s03::OVERRIDE_001C2418,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_2418
        ), // cFEStateNetQuickMessages_RefreshAll
        (
            fake_001c2468,
            ssx3_ee::s03::OVERRIDE_001C2468,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_2468
        ), // cFEStateNetQuickMessages_RefreshMessage
        (
            fake_001c2578,
            ssx3_ee::s03::OVERRIDE_001C2578,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_2578
        ), // cFEStateNetQuickMessages_SetTextEllipsized
        (
            fake_001c2a18,
            ssx3_ee::s03::OVERRIDE_001C2A18,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_2a18
        ), // cFEStateNetQuickMessages_StoreEditedMessage
        (
            fake_001c2ba8,
            ssx3_ee::s03::OVERRIDE_001C2BA8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_2ba8
        ), // cFEStateNetQuickMessages_OnResetPopupEvent
        (
            fake_001c2c50,
            ssx3_ee::s03::OVERRIDE_001C2C50,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_2c50
        ), // cFEStateNetQuickMessages_OnSavePopupEvent
        (
            fake_001c5018,
            ssx3_ee::s03::OVERRIDE_001C5018,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_5018
        ), // cFEStateNetNews_ctor
        (
            fake_001c55f8,
            ssx3_ee::s03::OVERRIDE_001C55F8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_55f8
        ), // cFEPopupConfirm_CfgCtor
        (
            fake_001c5750,
            ssx3_ee::s03::OVERRIDE_001C5750,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_5750
        ), // cFEPopupConfirm_CfgDtor
        (
            fake_001c57c0,
            ssx3_ee::s03::OVERRIDE_001C57C0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_57c0
        ), // cFEPopupConfirm_CfgSetOptionTextId
        (
            fake_001ce3c8,
            ssx3_ee::s04::OVERRIDE_001CE3C8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_e3c8
        ), // cKeyboardPopup_SetKeyEnabled
        (
            fake_001da510,
            ssx3_ee::s04::OVERRIDE_001DA510,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_a510
        ), // cFEStateNetHelpPopup_SetButtonHelp
        (
            fake_001da528,
            ssx3_ee::s04::OVERRIDE_001DA528,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_a528
        ), // cFEStateNetHelpPopup_SetNumButtons
        (
            fake_001da530,
            ssx3_ee::s04::OVERRIDE_001DA530,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_a530
        ), // cFEStateNetHelpPopup_SetBodyText
        (
            fake_0025bf18,
            ssx3_ee::s06::OVERRIDE_0025BF18,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_bf18
        ), // LobbyMan_EditAccount
        (
            fake_00265880,
            ssx3_ee::s07::OVERRIDE_00265880,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_5880
        ), // cSharedLoginMan_Create
        (
            fake_002658b8,
            ssx3_ee::s07::OVERRIDE_002658B8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_58b8
        ), // cSharedLoginMan_Destroy
        (
            fake_002659e8,
            ssx3_ee::s07::OVERRIDE_002659E8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_59e8
        ), // cSharedLoginMan_RequestCardInfoIfIdle
        (
            fake_00265a38,
            ssx3_ee::s07::OVERRIDE_00265A38,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_5a38
        ), // cSharedLoginMan_CardSlot20
        (
            fake_00265a68,
            ssx3_ee::s07::OVERRIDE_00265A68,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_5a68
        ), // cSharedLoginMan_Update
        (
            fake_00265cb0,
            ssx3_ee::s07::OVERRIDE_00265CB0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_5cb0
        ), // cSharedLoginMan_IsCardUnformatted
        (
            fake_00265d08,
            ssx3_ee::s07::OVERRIDE_00265D08,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_5d08
        ), // cSharedLoginMan_CardSlot47
        (
            fake_00265d38,
            ssx3_ee::s07::OVERRIDE_00265D38,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_5d38
        ), // cSharedLoginMan_CardSlot63
        (
            fake_00265d68,
            ssx3_ee::s07::OVERRIDE_00265D68,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_5d68
        ), // cSharedLoginMan_IsCardMissing
        (
            fake_00265df0,
            ssx3_ee::s07::OVERRIDE_00265DF0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_5df0
        ), // cSharedLoginMan_RequestLoad
        (
            fake_00265e00,
            ssx3_ee::s07::OVERRIDE_00265E00,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_5e00
        ), // cSharedLoginMan_RequestUpdate
        (
            fake_00265e10,
            ssx3_ee::s07::OVERRIDE_00265E10,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_5e10
        ), // cSharedLoginMan_RequestCreate
        (
            fake_00265e20,
            ssx3_ee::s07::OVERRIDE_00265E20,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_5e20
        ), // cSharedLoginMan_RequestDelete
        (
            fake_00265e30,
            ssx3_ee::s07::OVERRIDE_00265E30,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_5e30
        ), // cSharedLoginMan_RequestFinish
        (
            fake_00265f18,
            ssx3_ee::s07::OVERRIDE_00265F18,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_5f18
        ), // cSharedLoginMan_SetAccountName
        (
            fake_00265f68,
            ssx3_ee::s07::OVERRIDE_00265F68,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_5f68
        ), // cSharedLoginMan_SetAccountPassword
        (
            fake_002c2508,
            ssx3_ee::s08::OVERRIDE_002C2508,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_2508
        ), // UStr_Copy
        (
            fake_002c26d0,
            ssx3_ee::s08::OVERRIDE_002C26D0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_26d0
        ), // UStr_Sprintf
        (
            fake_002c2718,
            ssx3_ee::s08::OVERRIDE_002C2718,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_2718
        ), // UStr_SprintfAsciiFmt
        (
            fake_00317670,
            ssx3_ee::s10::OVERRIDE_00317670,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_7670
        ), // StrHash
        (
            fake_00317d70,
            ssx3_ee::s10::OVERRIDE_00317D70,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_7d70
        ), // EA_MemAllocNamed
        (
            fake_00317fe8,
            ssx3_ee::s10::OVERRIDE_00317FE8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_7fe8
        ), // cBXString_ctor_copy
        (
            fake_003180b8,
            ssx3_ee::s10::OVERRIDE_003180B8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_80b8
        ), // cBXString_Release
        (
            fake_00318260,
            ssx3_ee::s10::OVERRIDE_00318260,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_8260
        ), // cBXString_dtor
        (
            fake_003182d8,
            ssx3_ee::s10::OVERRIDE_003182D8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_82d8
        ), // cBXString_ctor_cstr
        (
            fake_00318448,
            ssx3_ee::s10::OVERRIDE_00318448,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_8448
        ), // cBXString_assign
        (
            fake_003184e8,
            ssx3_ee::s10::OVERRIDE_003184E8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_84e8
        ), // cBXString_assign_cstr
        (
            fake_00318910,
            ssx3_ee::s10::OVERRIDE_00318910,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_8910
        ), // cBXString_AppendCStr
        (
            fake_003194a8,
            ssx3_ee::s10::OVERRIDE_003194A8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_94a8
        ), // cBXString_Format
        (
            fake_00391fb0,
            ssx3_ee::s12::OVERRIDE_00391FB0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_1fb0
        ), // Font_MeasureText
        (
            fake_00397cc0,
            ssx3_ee::s13::OVERRIDE_00397CC0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_7cc0
        ), // UIEngine_CreateScreen
        (
            fake_0039a738,
            ssx3_ee::s13::OVERRIDE_0039A738,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_a738
        ), // UIListBox_GetSelectedValue
        (
            fake_0039a768,
            ssx3_ee::s13::OVERRIDE_0039A768,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_a768
        ), // UIListBox_FindItemByValue
        (
            fake_0039a7a8,
            ssx3_ee::s13::OVERRIDE_0039A7A8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_a7a8
        ), // UIListBox_SetSelection
        (
            fake_0039c870,
            ssx3_ee::s13::OVERRIDE_0039C870,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_c870
        ), // UIScreen_StartThread
        (
            fake_0039d860,
            ssx3_ee::s13::OVERRIDE_0039D860,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_d860
        ), // UIScreen_FindObject
        (
            fake_0039f190,
            ssx3_ee::s13::OVERRIDE_0039F190,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_f190
        ), // UIStateMgr_CloseTopStates
        (
            fake_0039f290,
            ssx3_ee::s13::OVERRIDE_0039F290,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_f290
        ), // UIStateMgr_PushPopup
        (
            fake_0039f320,
            ssx3_ee::s13::OVERRIDE_0039F320,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_f320
        ), // UIStateMgr_SwitchStateImmediate
        (
            fake_003a04f0,
            ssx3_ee::s13::OVERRIDE_003A04F0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_04f0
        ), // UIText_GetFont
        (
            fake_003a0c50,
            ssx3_ee::s13::OVERRIDE_003A0C50,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_0c50
        ), // UIText_SetString
        (
            fake_003a1000,
            ssx3_ee::s13::OVERRIDE_003A1000,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_1000
        ), // UIText_SetTextId
        (
            fake_003dcb20,
            ssx3_ee::s14::OVERRIDE_003DCB20,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003d_cb20
        ), // UStr_ToEscapedAscii
        (
            fake_00417828,
            ssx3_ee::s15::OVERRIDE_00417828,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_7828
        ), // sprintf
    );

    // ------------------------------------------------------------ the fixture world

    fn fill_table(c: &mut Cpu) {
        for offset in (0..0x120u32).step_by(8) {
            let delta = ((offset / 8) % 3) as i32 * 4 - 4;
            c.bus.write16(TABLE + offset, delta as i16 as u16);
            w32(c, TABLE + offset + 4, fakes::FAKE + offset);
        }
    }

    /// Everything the states reach, linked the way the game links it; the tests then set the
    /// fields their function reads.
    fn world(c: &mut Cpu, rng: &mut Rng) {
        for offset in (0..0x1000u32).step_by(4) {
            let word = rng.next_u32();
            w32(c, THIS + offset, word);
        }
        fill_table(c);
        let gp = GAME_GP;
        w32(c, gp.wrapping_sub(0x848), APP_OBJECT);
        w32(c, gp + LOGIN_MAN_GP as u32, MANAGER);
        w32(c, gp.wrapping_sub(200), LOBBY);
        w32(c, gp + 3488, SENTINEL_VALUE);
        w32(c, APP_OBJECT + APP_LOCALE, LOCALE);
        w32(c, LOCALE + 4, TABLE);
        w32(c, THIS + 8, TABLE);
        w32(c, THIS + 0x10, ENGINE);
        w32(c, THIS + 0x20, OWNER);
        w32(c, OWNER + 8, TABLE);
        w32(c, THIS + 0x40, SCREEN);
        w32(c, SCREEN + 208, SCREEN_OWNER);
        w32(c, SCREEN_OWNER + 16, STATES);
        w32(c, THIS + 0x69c, KEYBOARD);
        w32(c, THIS + 0x6a4, TEXT_WIDGET);
        w32(c, THIS + 0x6d0, RECORD);
        for widget in [CHILD, WIDGET, CONFIRM, TEXT_WIDGET] {
            w32(c, widget + 8, TABLE);
        }
        for row in 0..10u32 {
            w32(c, ROW_WIDGETS + 0x100 * row + 8, TABLE);
        }
        w32(c, INTERFACE + 12, TABLE);
        // The font the widgets measure with.
        w32(c, FONT + 0x30, 1.0f32.to_bits());
        w32(c, FONT + 0x34, 2.0f32.to_bits());
        put_str(c, STORED_MESSAGE, "stored");
        put_str(c, KEYBOARD + 116, "typed");
        w32(c, BOX_WIDTH, 120.0f32.to_bits());
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32, prepare: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        let mut rng = fakes::machine(c, seed, 0x4e31_3508_0000_0000 ^ entry as u64, 0);
        difftest::elf_image(c);
        put_str(c, SLOT_FORMAT, "%d");
        put_str(c, MESSAGE_NAME_FORMAT, "message%02d");
        install_fakes();
        c.hooks.miss = miss;
        w32(c, GATE, MAGIC);
        c.pc = entry;
        w32(c, CALL_COUNT, 0);
        w32(c, ENTRY_WORD, entry);
        w32(c, OWN_TEXT, 0);
        // A quarter of the fixtures unwind at one of the first calls.
        let unwind = if seed >= 240 {
            fakes::late_stop(seed)
        } else if seed % 4 == 3 {
            (seed / 4) % 10
        } else {
            u32::MAX
        };
        w32(c, UNWIND_AT, unwind);
        world(c, &mut rng);
        prepare(c, &mut rng, seed);
    }

    fn boundary(typed: GuestFn, entry: u32, seeds: u32, prepare: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary(typed, seeds, &|c, seed| setup(c, seed, entry, prepare));
    }

    /// A function that makes no call: through the kernel map (a leaf has no fake calls).
    fn leaf_boundary(
        typed: GuestFn,
        entry: u32,
        seeds: u32,
        prepare: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| setup(c, seed, entry, prepare),
            fakes::kernel_map,
            &[],
        );
    }

    /// The old body and the adapter, each leaving the whole `v0` where the oracle sees it.
    macro_rules! result_pair {
        ($new:ident, $adapter:ident) => {
            fn $new(c: &mut Cpu) {
                $adapter(c);
                let value = c.g[V0][0];
                c.bus.write64(RESULT, value);
            }
        };
    }

    fn arguments(c: &mut Cpu, values: &[u64]) {
        for (index, value) in values.iter().enumerate() {
            c.g[A0 + index][0] = *value;
        }
    }

    fn pick<T: Copy>(table: &[T], index: u32) -> T {
        table[index as usize % table.len()]
    }

    // ------------------------------------------------------------ account-memory fixtures

    const ACCT_KIND: u32 = THIS + acct::KIND;
    const ACCT_PENDING: u32 = THIS + acct::PENDING;
    const ACCT_STATE: u32 = THIS + acct::STATE;
    const ACCT_BUSY: u32 = THIS + acct::BUSY;
    const ACCT_MISMATCH: u32 = THIS + acct::MISMATCH;

    /// The state's own fields, the account strings, the login manager and the scripted answers
    /// of the card questions.
    fn acct_base(c: &mut Cpu, rng: &mut Rng) {
        let words = [
            (THIS + acct::ANSWER, rng.next_u32() & 1),
            (
                THIS + acct::POPUP_EVENT,
                pick(&[0u32, 15, 16, 17], rng.next_u32()),
            ),
            (ACCT_KIND, pick(&[0u32, 1, 2, 5, 6, 3], rng.next_u32())),
            (ACCT_PENDING, rng.next_u32() & 1),
            (
                ACCT_STATE,
                pick(&[0u32, 3, 4, 5, 6, 7, 8, 12, 14, 20], rng.next_u32()),
            ),
            (ACCT_BUSY, rng.next_u32() & 1),
            (ACCT_MISMATCH, rng.next_u32() & 1),
            (THIS + acct::RESUME_STATE, rng.next_u32() % 30),
            (
                MANAGER,
                pick(
                    &[4u32, 5, 8, 9, 0xc, 0xd, 0x10, 0x11, 0x15, 0x16, 0, 7],
                    rng.next_u32(),
                ),
            ),
            (MANAGER + 4, pick(&[0u32, 1, 2, 3, 5], rng.next_u32())),
        ];
        for (address, value) in words {
            w32(c, address, value);
        }
        let name = pick(&["", "rider", "ab", "snowboarder99"], rng.next_u32());
        put_str(c, THIS + acct::NAME, name);
        put_str(
            c,
            THIS + acct::PASSWORD,
            pick(&["", "secret", "pw"], rng.next_u32()),
        );
        // The remembered login equals the typed one half of the time.
        if rng.next_u32() & 1 != 0 {
            put_str(c, LAST_LOGIN, name);
            let password = get_bytes(c, THIS + acct::PASSWORD);
            put_str(c, LAST_LOGIN_PASSWORD, &String::from_utf8_lossy(&password));
        } else {
            put_str(c, LAST_LOGIN, "other");
            put_str(c, LAST_LOGIN_PASSWORD, "different");
        }
        let bit = rng.next_u32();
        script(
            c,
            LOGIN_IS_CARD_UNFORMATTED,
            &[(bit & 1) as u64, ((bit >> 1) & 1) as u64],
        );
        script(
            c,
            LOGIN_IS_CARD_MISSING,
            &[((bit >> 2) & 1) as u64, ((bit >> 3) & 1) as u64],
        );
        script(
            c,
            LOGIN_CARD_SLOT20,
            &[pick(&[5u64, 20, u64::MAX, 0x1_0000_0005], bit >> 4), 20],
        );
        script(
            c,
            LOGIN_CARD_SLOT63,
            &[pick(&[0u64, 1, WIDE_NONZERO], bit >> 6), 1],
        );
        // The localized text hands back a text object pointer; the popup owner's slots are
        // synthetic targets.
    }

    fn prep_acct(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        acct_base(c, rng);
        arguments(c, &[wide(THIS, seed)]);
    }

    /// `SetState(this, state)`: every state 0..31 (30 and 31 are out of range), and a state
    /// whose upper word is set.
    fn prep_acct_set_state(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        acct_base(c, rng);
        let state = (seed % 32) as u64;
        let state = if seed / 32 % 4 == 3 {
            state | WIDE_NONZERO
        } else {
            state
        };
        arguments(c, &[wide(THIS, seed), state]);
        script(
            c,
            LOGIN_CARD_SLOT20,
            &[pick(&[5u64, 20, u64::MAX, WIDE_NONZERO | 5], seed / 32), 20],
        );
        w32(c, ACCT_PENDING, (seed / 128) & 1);
        own_text(c);
    }

    /// The step functions look at the manager's answer and the error kind.
    fn prep_acct_manager(c: &mut Cpu, rng: &mut Rng, seed: u32, answers: &[u32]) {
        acct_base(c, rng);
        let count = answers.len() as u32 + 1;
        let answer = if seed % count < answers.len() as u32 {
            answers[(seed % count) as usize]
        } else {
            0x63
        };
        w32(c, MANAGER, answer);
        w32(c, ACCT_KIND, pick(&[0u32, 1, 2, 5, 6, 3], seed / count));
        arguments(c, &[wide(THIS, seed)]);
    }

    fn prep_acct_update(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        acct_base(c, rng);
        w32(c, ACCT_STATE, seed % 32);
        w32(c, MANAGER + 4, pick(&[0u32, 1, 2, 5], seed / 32));
        arguments(c, &[wide(THIS, seed)]);
    }

    fn prep_acct_error(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        acct_base(c, rng);
        let kind = (seed % 28) as u64;
        let kind = if seed / 28 % 7 == 6 {
            kind | WIDE_NONZERO
        } else {
            kind
        };
        w32(c, ACCT_STATE, pick(&[3u32, 23, 9, 0, 17, 5], seed / 28));
        w32(c, ACCT_BUSY, (seed / 196) & 1);
        w32(c, ACCT_PENDING, (seed / 392) & 1);
        w32(c, MANAGER, pick(&[0x16u32, 0x16, 0x15], seed / 7));
        arguments(c, &[wide(THIS, seed), kind]);
        own_text(c);
    }

    fn prep_acct_text(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        acct_base(c, rng);
        w32(c, ACCT_STATE, seed % 34);
        arguments(c, &[wide(THIS, seed)]);
        own_text(c);
    }

    fn prep_acct_child(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        acct_base(c, rng);
        w32(c, ACCT_STATE, seed % 33);
        let message = pick(&[15u64, 16, 20, 22, 0, 17, 0x1_0000_000f, 21], seed / 33);
        w32(c, CHILD + 0x18, pick(&[0u32, 0x832, 7], seed / 5));
        w32(c, THIS + acct::POPUP_EVENT, pick(&[0u32, 15, 17], seed / 7));
        arguments(c, &[wide(THIS, seed), wide(CHILD, seed + 1), message]);
        if seed >= 5280 {
            // Each of a message's first calls stopped, in every state.
            w32(c, UNWIND_AT, seed / 264 % 4);
        }
    }

    fn prep_acct_ctor(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        acct_base(c, rng);
        let mode = pick(&[0u64, 1, 2, 3, 4, WIDE_NONZERO, 3], seed);
        put_string(c, 0, "alpha");
        put_string(c, 1, "beta99");
        let name = if seed / 7 % 2 == 0 {
            0
        } else {
            string_at(0) as u64
        };
        let password = if seed / 14 % 2 == 0 {
            0
        } else {
            wide(string_at(1), seed)
        };
        arguments(
            c,
            &[
                wide(THIS, seed),
                wide(ENGINE, seed + 1),
                wide(CHILD, seed + 2),
                mode,
                name,
                password,
            ],
        );
    }

    fn prep_acct_show_popup(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        acct_base(c, rng);
        let first = if seed & 1 == 0 {
            0
        } else {
            pick(&[0x1357u64, WIDE_NONZERO, 0xffff_ffff_8000_0001], seed)
        };
        let second = if seed & 2 == 0 {
            0
        } else {
            pick(&[0x2468u64, WIDE_NONZERO], seed / 3)
        };
        let a5 = if seed & 4 == 0 {
            0
        } else {
            pick(&[0x55u64, WIDE_NONZERO], seed)
        };
        let a6 = if seed & 8 == 0 {
            0
        } else {
            pick(&[0x66u64, WIDE_NONZERO], seed / 5)
        };
        arguments(
            c,
            &[
                wide(THIS, seed),
                0x1234_5678_0000_0009 ^ seed as u64,
                0x77,
                first,
                second,
                a5,
                a6,
            ],
        );
    }

    fn prep_acct_v24(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        acct_base(c, rng);
        arguments(
            c,
            &[
                wide(THIS, seed),
                rng.next_u32() as u64 | WIDE_NONZERO,
                0x1234_5678_9abc_def0,
            ],
        );
    }

    fn prep_acct_id(c: &mut Cpu, _rng: &mut Rng, seed: u32) {
        let ids = [
            13u64,
            21,
            7,
            25,
            0,
            28,
            14,
            WIDE_NONZERO | 13,
            WIDE_NONZERO | 7,
            1 << 63 | 21,
        ];
        arguments(c, &[wide(THIS, seed), pick(&ids, seed)]);
    }

    fn prep_nothing(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        acct_base(c, rng);
        arguments(
            c,
            &[
                wide(THIS, seed),
                wide(CHILD, seed + 1),
                rng.next_u32() as u64,
            ],
        );
    }

    // ------------------------------------------------------------ account-creation fixtures

    const NAMES: [&str; 11] = [
        "",
        "ab",
        "abcd",
        "1abcd",
        "9abcdef",
        "abc def",
        "ab_cdefg",
        "validName1",
        "abcdefghijklmnopq",
        "0abcd",
        "ABC xyz09",
    ];
    const PASSWORDS: [&str; 6] = [
        "",
        "abc",
        "abcd",
        "abcdefghijklm",
        "abcdefghijkl",
        "abcdefghijklmnopq",
    ];
    const EMAILS: [&str; 9] = [
        "",
        "a@b.c",
        "abcdef",
        "abcdefg",
        "a@b.com",
        "a@bcdef",
        "ab.cdefg",
        "john@doe.com",
        "@.@.@.x",
    ];
    const SPEECHES: [&str; 5] = [
        "",
        "short",
        "a bit longer text",
        "this is quite a long message indeed yes",
        "x",
    ];

    const S1_ONLINE: u32 = THIS + step1::ONLINE;
    const S1_EDIT_DONE: u32 = THIS + step1::EDIT_DONE;
    const S1_CONFIRM: u32 = THIS + step1::CONFIRM;

    /// The field record with its four strings and the backups, the keyboard kind, the widgets
    /// and the scripted answers of the screen/list callees.
    fn step1_base(c: &mut Cpu, rng: &mut Rng) {
        let name = pick(&NAMES, rng.next_u32());
        let password = pick(&PASSWORDS, rng.next_u32());
        let email = pick(&EMAILS, rng.next_u32());
        for (n, text) in [(0u32, name), (1, password), (2, password), (3, email)] {
            put_string(c, n, text);
            w32(c, RECORD + 4 * n, string_at(n));
        }
        // The backups equal the fields half of the time.
        let same = rng.next_u32();
        for (n, text, bit) in [(4u32, password, 1u32), (5, password, 2), (6, email, 4)] {
            let text = if same & bit != 0 { text } else { "changed" };
            put_string(c, n, text);
            w32(c, THIS + 0x6d0 + 4 * (n - 3), string_at(n));
        }
        w32(c, RECORD + fields::INFORM, rng.next_u32() & 1);
        w32(c, RECORD + fields::SHARE_INFO, rng.next_u32() & 1);
        w32(c, THIS + 1760, rng.next_u32() & 1);
        w32(c, THIS + 1764, rng.next_u32() & 1);
        w32(c, RECORD + 68, rng.next_u32() & 1);
        w32(c, RECORD + 72, rng.next_u32() & 1);
        w32(c, RECORD + 76, rng.next_u32() & 1);
        w32(c, S1_EDIT_DONE, rng.next_u32() & 1);
        w32(c, S1_ONLINE, rng.next_u32() & 1);
        w32(
            c,
            S1_CONFIRM,
            if rng.next_u32() & 1 != 0 { CONFIRM } else { 0 },
        );
        w32(
            c,
            KEYBOARD + 0x18,
            pick(&[10u32, 11, 12, 13, 9], rng.next_u32()),
        );
        w32(c, WIDGET + 0x38, rng.next_u32());
        w32(c, WIDGET + 0x18, rng.next_u32() % 20);
        w32(c, WIDGET + 0x50, rng.edge_f32());
        w32(c, WIDGET + 0x54, rng.edge_f32());
        w32(c, FOUND_INDEX, rng.next_u32() & 0xff);
        let bit = rng.next_u32();
        script(
            c,
            UI_SCREEN_FIND_OBJECT,
            &[pick(&[WIDGET as u64, 0], bit), WIDGET as u64],
        );
        script(
            c,
            UI_LIST_BOX_GET_SELECTED_VALUE,
            &[pick(&[1u64, 0, WIDE_NONZERO | 1], bit >> 1), 1],
        );
        script(
            c,
            STEP1_VALIDATE_FIELDS,
            &[pick(&[0u64, 1, WIDE_NONZERO], bit >> 3), 1],
        );
        script(
            c,
            UI_ENGINE_CREATE_SCREEN,
            &[pick(&[SCREEN as u64, 0], bit >> 5), SCREEN as u64],
        );
    }

    fn prep_step1(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        step1_base(c, rng);
        arguments(
            c,
            &[
                wide(THIS, seed),
                wide(WIDGET, seed + 1),
                0x1234_5678_0000_0000,
            ],
        );
    }

    fn prep_step1_ctor(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        step1_base(c, rng);
        arguments(
            c,
            &[
                wide(THIS, seed),
                wide(ENGINE, seed + 1),
                pick(&[0u64, 1, WIDE_NONZERO, 2], seed),
            ],
        );
    }

    fn prep_step1_init(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        step1_base(c, rng);
        w32(c, S1_ONLINE, pick(&[0u32, 1, 5], seed));
        script(
            c,
            UI_ENGINE_CREATE_SCREEN,
            &[pick(&[SCREEN as u64, 0, WIDE_NONZERO], seed / 3), 0],
        );
        arguments(c, &[wide(THIS, seed)]);
    }

    fn prep_step1_transition(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        step1_base(c, rng);
        w32(c, S1_CONFIRM, if seed / 3 % 2 == 0 { CONFIRM } else { 0 });
        arguments(c, &[wide(THIS, seed), pick(&[0u64, 1, WIDE_NONZERO], seed)]);
    }

    const CREATED_KEYS: [u32; 6] = [
        0x0046_1520,
        0x0046_4768,
        0x0046_2b88,
        0x0046_4780,
        0x0046_4790,
        0x0046_47a8,
    ];

    fn prep_step1_created(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        step1_base(c, rng);
        let which = seed % 7;
        let id = if which < 6 {
            hash_string(c, CREATED_KEYS[which as usize])
        } else {
            0x1111
        };
        w32(c, WIDGET + 0x38, id);
        w32(c, S1_ONLINE, (seed / 7) & 1);
        arguments(c, &[wide(THIS, seed), wide(WIDGET, seed + 1)]);
    }

    const ACTION_KEYS: [u32; 8] = [
        0x0046_4768,
        0x0046_47d0,
        0x0046_47e0,
        0x0046_4828,
        0x0046_47a8,
        0x0046_4780,
        0x0046_4790,
        0,
    ];

    fn prep_step1_action(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        step1_base(c, rng);
        let message = pick(&[5u64, 6, 8, 9, 13, 14, 7, WIDE_NONZERO | 5, 99], seed);
        let key = ACTION_KEYS[(seed / 9 % 8) as usize];
        let id = if key == 0 {
            0x2222
        } else {
            hash_string(c, key)
        };
        w32(c, WIDGET + 0x38, id);
        w32(c, S1_ONLINE, (seed / 72) & 1);
        let widget = if seed % 23 == 22 {
            0
        } else {
            wide(WIDGET, seed + 1)
        };
        arguments(c, &[wide(THIS, seed), widget, message]);
    }

    fn prep_step1_kind(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        step1_base(c, rng);
        let message = pick(
            &[15u64, 16, 17, 18, 19, 20, 21, 22, 23, WIDE_NONZERO | 17, 0],
            seed,
        );
        w32(c, CHILD + 0x18, pick(&[2078u32, 2092, 0, 5], seed / 11));
        arguments(c, &[wide(THIS, seed), wide(CHILD, seed + 1), message]);
    }

    fn prep_step1_net(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        step1_base(c, rng);
        arguments(
            c,
            &[
                wide(THIS, seed),
                pick(&[0xceu64, 1, WIDE_NONZERO | 0xce, 0xcf], seed),
                0x1234_5678_9abc_def0,
            ],
        );
    }

    fn prep_step1_menu(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        step1_base(c, rng);
        arguments(c, &[wide(THIS, seed), wide(POPUP, seed + 1)]);
    }

    fn prep_step1_filled(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        step1_base(c, rng);
        for n in 0..4u32 {
            let length = if seed >> n & 1 != 0 { 5 } else { 0 };
            w32(c, string_at(n) - 8, length);
        }
        arguments(c, &[wide(THIS, seed)]);
    }

    fn prep_step1_email_text(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        step1_base(c, rng);
        w32(c, string_at(3) - 8, if seed / 2 & 1 != 0 { 7 } else { 0 });
        arguments(c, &[wide(THIS, seed)]);
    }

    fn prep_step1_keyboard(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        step1_base(c, rng);
        w32(c, KEYBOARD + 0x18, pick(&[10u32, 11, 12, 13, 9, 14], seed));
        w32(
            c,
            THIS + 0x6a4,
            if seed / 6 & 1 != 0 { TEXT_WIDGET } else { 0 },
        );
        w32(c, string_at(3) - 8, if seed / 12 & 1 != 0 { 7 } else { 0 });
        arguments(c, &[wide(THIS, seed)]);
    }

    /// The glyph table `Font_MeasureText` reads: characters 0x20..=0x7e, 8 wide, 8 advance.
    const GLYPHS: u32 = DATA8 + 0x3800;

    fn plant_font(c: &mut Cpu) {
        w32(c, FONT, 95);
        w32(c, FONT + 4, GLYPHS);
        w32(c, FONT + 8, 0);
        w32(c, FONT + 0xc, 0x20);
        w32(c, FONT + 0x10, 0x7e);
        for index in 0..95u32 {
            let glyph = GLYPHS + 12 * index;
            c.bus.write16(glyph, 0x20 + index as u16);
            c.bus.write8(glyph + 2, 8);
            c.bus.write8(glyph + 3, 10);
            c.bus.write8(glyph + 8, 8);
            c.bus.write8(glyph + 9, 0);
            c.bus.write8(glyph + 10, 0);
        }
    }

    fn prep_truncate(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        step1_base(c, rng);
        // The real strcat reads whole words past the end of the text copy and hands them on to
        // its inner strcpy: the stack words the body never writes must be the same in the old
        // frame and in the typed scratch window, so the window starts zeroed.
        for offset in (0..0x400u32).step_by(4) {
            w32(c, difftest::SP - 0x400 + offset, 0);
        }
        w32(
            c,
            BOX_WIDTH,
            // Never narrower than the ellipsis at the largest scale: the old loop has no empty-text
            // exit and would cut forever below that (the typed side halts with a message).
            pick(&[100.0f32, 200.0, 120.0, 400.0, 160.0], seed / 5).to_bits(),
        );
        w32(
            c,
            WIDGET + 0x50,
            pick(&[1.0f32, 0.5, 2.0, 1.5], seed / 25).to_bits(),
        );
        w32(
            c,
            WIDGET + 0x54,
            pick(&[1.0f32, 0.25, 3.0, 1.0], seed / 25).to_bits(),
        );
        plant_font(c);
        // The ellipsis both sides append and measure (`ELLIPSIS`): on hash bytes it is a long
        // run of unknown glyphs, wider than any box, and the old loop cuts forever.
        put_str(c, ELLIPSIS, "...");
        put_string(c, 0, pick(&SPEECHES, seed));
        arguments(
            c,
            &[
                wide(THIS, seed),
                wide(WIDGET, seed + 1),
                wide(string_at(0), seed),
            ],
        );
    }

    fn prep_validate_name(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        step1_base(c, rng);
        put_string(c, 0, pick(&NAMES, seed));
        arguments(c, &[wide(THIS, seed)]);
    }

    fn prep_validate_password(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        step1_base(c, rng);
        put_string(c, 1, pick(&PASSWORDS, seed));
        put_string(
            c,
            2,
            if seed / 6 % 2 == 0 {
                pick(&PASSWORDS, seed)
            } else {
                "different"
            },
        );
        arguments(c, &[wide(THIS, seed)]);
    }

    fn prep_validate_email(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        step1_base(c, rng);
        put_string(c, 3, pick(&EMAILS, seed));
        arguments(c, &[wide(THIS, seed), wide(string_at(3), seed + 1)]);
    }

    fn prep_validate_fields(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        step1_base(c, rng);
        let answers = [0u64, 1, WIDE_NONZERO];
        script(
            c,
            STEP1_VALIDATE_ACCOUNT_NAME,
            &[answers[(seed % 3) as usize], 1],
        );
        script(
            c,
            STEP1_VALIDATE_PASSWORD,
            &[answers[(seed / 3 % 3) as usize], 1],
        );
        script(
            c,
            STEP1_VALIDATE_EMAIL,
            &[answers[(seed / 9 % 3) as usize], 1],
        );
        arguments(c, &[wide(THIS, seed)]);
    }

    fn prep_char_range(c: &mut Cpu, _rng: &mut Rng, seed: u32) {
        let values = [
            0x30u64,
            0x39,
            0x2f,
            0x3a,
            0x61,
            0x7a,
            0x80,
            0xffff_ffff_ffff_ff80,
            0x1_0000_0041,
            0x41,
            0x5a,
            0,
        ];
        arguments(
            c,
            &[
                wide(THIS, seed),
                pick(&values, seed),
                pick(&[0x30u64, 0x61, 0x41, 0x7f, 0x1_0000_0020], seed / 12),
                pick(
                    &[0x39u64, 0x7a, 0x5a, 0x80, 0xffff_ffff_ffff_ffa0],
                    seed / 5,
                ),
            ],
        );
    }

    fn prep_step1_submit(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        step1_base(c, rng);
        w32(c, RECORD + 76, seed & 1);
        w32(c, RECORD + 68, seed >> 1 & 1);
        w32(c, RECORD + 72, seed >> 2 & 1);
        arguments(c, &[wide(THIS, seed)]);
    }

    // ------------------------------------------------------------ world and message fixtures

    const WORLD_KEYS: [u32; 4] = [0x0046_5a80, 0x0046_5a90, 0x0046_5aa8, 0x0046_5ac0];

    fn prep_world_created(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        step1_base(c, rng);
        let which = seed % 5;
        let id = if which < 4 {
            hash_string(c, WORLD_KEYS[which as usize])
        } else {
            0x3333
        };
        w32(c, WIDGET + 0x38, id);
        arguments(c, &[wide(THIS, seed), wide(WIDGET, seed + 1)]);
    }

    fn prep_world_action(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        step1_base(c, rng);
        let message = pick(&[1u64, 2, 3, 4, 5, 6, 7, 8, 9, WIDE_NONZERO | 5, 0], seed);
        w32(c, WIDGET + 0x18, pick(&[0u32, 1, 2, 3, 4, 7], seed / 11));
        w32(
            c,
            THIS + net_state::FLAGS,
            pick(&[0u32, 2, 4, 6], seed / 66),
        );
        let widget = if seed % 17 == 16 {
            0
        } else {
            wide(WIDGET, seed + 1)
        };
        arguments(c, &[wide(THIS, seed), widget, message]);
    }

    fn prep_world_init(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        step1_base(c, rng);
        w32(c, LOBBY, seed / 3 & 1);
        script(
            c,
            UI_ENGINE_CREATE_SCREEN,
            &[pick(&[SCREEN as u64, 0, WIDE_NONZERO], seed), 0],
        );
        arguments(c, &[wide(THIS, seed)]);
    }

    fn quick_rows(c: &mut Cpu) {
        for row in 0..10u32 {
            w32(c, THIS + quick::ROWS + 4 * row, ROW_WIDGETS + 0x100 * row);
        }
    }

    fn quick_base(c: &mut Cpu, rng: &mut Rng) {
        step1_base(c, rng);
        quick_rows(c);
        w32(c, THIS + quick::DIRTY, rng.next_u32() & 1);
        let bit = rng.next_u32();
        script(
            c,
            BE_OPTION_GET_QUICK_MESSAGE,
            &[
                pick(
                    &[
                        0u64,
                        STORED_MESSAGE as u64,
                        WIDE_NONZERO | STORED_MESSAGE as u64,
                    ],
                    bit,
                ),
                0,
            ],
        );
        put_string(c, 7, "cbx");
    }

    fn prep_quick(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        quick_base(c, rng);
        arguments(
            c,
            &[
                wide(THIS, seed),
                wide(WIDGET, seed + 1),
                0x1234_5678_0000_0000,
            ],
        );
    }

    fn prep_quick_created(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        // `printf`'s sixteen zeros of padding, for `"message%02d"`.
        const ZEROES: u32 = 0x0049_a5b0;
        quick_base(c, rng);
        difftest::c_library(c);
        put_str(c, ZEROES, "0000000000000000");
        put_str(c, 0x0046_5bb0, "message%02d");
        let which = seed % 13;
        let id = match which {
            0 => hash_string(c, 0x0046_5ba0),
            1 => hash_string(c, 0x004a_1398),
            2..=11 => text_hash(format!("message{:02}", which - 2).as_bytes()),
            _ => 0x4444,
        };
        w32(c, WIDGET + 0x38, id);
        arguments(c, &[wide(THIS, seed), wide(WIDGET, seed + 1)]);
    }

    fn prep_quick_transition(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        quick_base(c, rng);
        arguments(c, &[wide(THIS, seed), pick(&[0u64, 1, WIDE_NONZERO], seed)]);
    }

    /// The shared empty string of the string library (the real one: the owned cores compare with
    /// its address) and a fresh bump heap for the `cBXString` buffers.
    fn bx_world(c: &mut Cpu) {
        let gp = difftest::GAME_GP;
        w32(c, gp.wrapping_add(0xda0), BX_EMPTY);
        w32(c, BX_EMPTY - 0xc, 0xffff_ffff);
        w32(c, BX_EMPTY - 8, 0);
        w32(c, BX_EMPTY - 4, 0);
        c.bus.write8(BX_EMPTY, 0);
        w32(c, BUMP, HEAP);
    }

    /// The old body's `cBXString` library calls (and what they call) are real code on both sides
    /// (typed: the owned cores); their records are not compared.
    fn text_map(c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        match call[0] as u32 {
            0x0031_7f00..=0x0031_9fff => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, call),
        }
    }

    /// [`text_map`], and the allocation the owned formatted text makes (the old body's
    /// `cBXString_Format` allocates inside the dropped call).
    fn lobby_error_map(c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        match call[0] as u32 {
            0x0031_7e30 => fakes::Map::Drop(0),
            _ => text_map(c, call),
        }
    }

    /// The text fitting: the old body's `strcpy` of the string into its local buffer and the
    /// `strcat` of the ellipsis are the typed side's owned byte value.
    fn truncate_map(c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        match call[0] as u32 {
            0x0041_66f4 | 0x0041_62d0 => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, call),
        }
    }

    fn truncate_boundary(typed: GuestFn, entry: u32, seeds: u32) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| setup(c, seed, entry, &prep_truncate),
            truncate_map,
            &[],
        );
    }

    fn text_boundary(
        typed: GuestFn,
        entry: u32,
        seeds: u32,
        prepare: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        text_boundary_with(typed, entry, seeds, prepare, text_map);
    }

    fn text_boundary_with(
        typed: GuestFn,
        entry: u32,
        seeds: u32,
        prepare: &dyn Fn(&mut Cpu, &mut Rng, u32),
        map: fakes::MapFn,
    ) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                setup(c, seed, entry, &|c, rng, seed| {
                    prepare(c, rng, seed);
                    bx_world(c);
                });
            },
            map,
            &[],
        );
    }

    fn prep_quick_refresh(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        quick_base(c, rng);
        // Real wide texts for the localizer: the old body's default-message escaping runs for
        // real (folded) and the typed side escapes the same text natively.
        own_text(c);
        // The row label's format (`MESSAGE_LABEL_FORMAT`), which the old body's real `sprintf`
        // and the typed side's native formatting read, and the C library state that `sprintf`
        // needs (on hash words its reent pointer leads it into a jump to a hash address).
        difftest::c_library(c);
        put_str(c, MESSAGE_LABEL_FORMAT, "message %d");
        let index = pick(&[0u64, 1, 2, 3, 4, 5, 6, 7, 8, 9], seed);
        w32(c, WIDGET + 0x50, 1.0f32.to_bits());
        w32(c, WIDGET + 0x54, 1.0f32.to_bits());
        arguments(c, &[wide(THIS, seed), index]);
    }

    fn prep_quick_action(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        quick_base(c, rng);
        // Real wide texts for the localizer: the old body's escaping runs for real (folded).
        own_text(c);
        let message = pick(
            &[4u64, 5, 6, 8, 13, 7, 9, 12, WIDE_NONZERO | 5, 0, 99],
            seed,
        );
        w32(
            c,
            WIDGET + 0x18,
            pick(&[0u32, 3, 9, 10, 12, 0xffff_ffff], seed / 11),
        );
        w32(c, THIS + net_state::FLAGS, pick(&[0u32, 2, 4], seed / 66));
        let widget = wide(WIDGET, seed + 1);
        arguments(c, &[wide(THIS, seed), widget, message]);
    }

    fn prep_quick_store(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        quick_base(c, rng);
        w32(
            c,
            KEYBOARD + 0x18,
            pick(&[0u32, 3, 9, 10, 0xffff_ffff, 5], seed),
        );
        put_str(c, KEYBOARD + 116, pick(&["", "hello world", "x"], seed / 6));
        arguments(c, &[wide(THIS, seed)]);
    }

    fn prep_quick_kind(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        quick_base(c, rng);
        let message = pick(
            &[15u64, 16, 17, 0, WIDE_NONZERO | 15, WIDE_NONZERO | 16],
            seed,
        );
        w32(c, CHILD + 0x18, pick(&[2106u32, 2107, 0, 5], seed / 6));
        arguments(c, &[wide(THIS, seed), wide(CHILD, seed + 1), message]);
    }

    fn prep_lobby_error(c: &mut Cpu, rng: &mut Rng, seed: u32) {
        // Keep 19 literal characters before %08x for the size scan.
        difftest::put_c_str(
            c,
            UNKNOWN_ERROR_FORMAT,
            "Test response code %08x '%c%c%c%c'\n",
        );
        difftest::put_c_str(c, 0x0048_0e10, "Repeated!");
        difftest::put_c_str(c, 0x004a_3320, "Expired");
        quick_base(c, rng);
        let tag = pick(
            &[
                0x6475_706cu64,
                0x7469_6d65,
                0x4142_4344,
                0x2a2b_2c2d,
                WIDE_NONZERO | 0x6475_706c,
                0xffff_ffff_7469_6d65,
                0x7f80_8182,
            ],
            seed,
        );
        arguments(c, &[wide(THIS + 0x400, seed), wide(LOBBY, seed + 1), tag]);
    }

    // modes 0..3, an unknown mode and a mode with only the upper word set; name and password absent or present (wide password pointer); the mode-3 branch copies the remembered login
    result_pair!(new_account_mem_ctor, account_mem_ctor_a);
    #[test]
    fn account_mem_ctor_boundary() {
        boundary(new_account_mem_ctor, 0x001b_6ed0, 56, &prep_acct_ctor);
    }

    // whole-word flags pass through to the base destructor; vtable stores in order
    #[test]
    fn account_mem_dtor_boundary() {
        boundary(account_mem_dtor_a, 0x001b_7030, 16, &prep_nothing);
    }

    // forwards to the blank screen init
    result_pair!(new_account_mem_init, account_mem_init_a);
    #[test]
    fn account_mem_init_boundary() {
        boundary(new_account_mem_init, 0x001b_7088, 16, &prep_acct);
    }

    // both name bytes cleared before the store call
    result_pair!(
        new_account_mem_clear_account_strings,
        account_mem_clear_account_strings_a
    );
    #[test]
    fn account_mem_clear_account_strings_boundary() {
        boundary(
            new_account_mem_clear_account_strings,
            0x001b_70a8,
            16,
            &prep_acct,
        );
    }

    // every state 0..31 (30 and 31 out of range) and a state with the upper word set; card-slot answers below, at and above 17 (also negative and upper-word-only); pending set and clear
    #[test]
    fn account_mem_set_state_boundary() {
        boundary(
            account_mem_set_state_a,
            0x001b_70d0,
            256,
            &prep_acct_set_state,
        );
    }

    // first text absent/present (also upper-word-only), second text absent/present, both extra words absent/present
    #[test]
    fn account_mem_show_popup_boundary() {
        boundary(
            account_mem_show_popup_a,
            0x001b_7650,
            64,
            &prep_acct_show_popup,
        );
    }

    // name then password
    result_pair!(
        new_account_mem_store_account_strings,
        account_mem_store_account_strings_a
    );
    #[test]
    fn account_mem_store_account_strings_boundary() {
        boundary(
            new_account_mem_store_account_strings,
            0x001b_7778,
            16,
            &prep_acct,
        );
    }

    // always state 2
    #[test]
    fn account_mem_update_state_01_boundary() {
        boundary(account_mem_update_state_01_a, 0x001b_77a8, 8, &prep_acct);
    }

    // manager answer 4, 5 (kind 1 and others) and neither
    #[test]
    fn account_mem_update_state_02_boundary() {
        boundary(
            account_mem_update_state_02_a,
            0x001b_77c8,
            36,
            &|c, rng, seed| prep_acct_manager(c, rng, seed, &[4, 5]),
        );
    }

    // manager 4, 5 (kinds 2 with unformatted/formatted, 1, 5, 6, others) and neither; unformatted answers include an upper-word-only value
    #[test]
    fn account_mem_update_state_06_boundary() {
        boundary(
            account_mem_update_state_06_a,
            0x001b_7820,
            72,
            &|c, rng, seed| prep_acct_manager(c, rng, seed, &[4, 5]),
        );
    }

    // manager 8, 9 and neither
    #[test]
    fn account_mem_update_state_08_boundary() {
        boundary(
            account_mem_update_state_08_a,
            0x001b_78f0,
            24,
            &|c, rng, seed| prep_acct_manager(c, rng, seed, &[8, 9]),
        );
    }

    // as state 06 with the other fallback
    #[test]
    fn account_mem_update_state_0c_boundary() {
        boundary(
            account_mem_update_state_0c_a,
            0x001b_7938,
            72,
            &|c, rng, seed| prep_acct_manager(c, rng, seed, &[4, 5]),
        );
    }

    // manager 0x15, 0x16 and neither
    #[test]
    fn account_mem_update_state_0e_boundary() {
        boundary(
            account_mem_update_state_0e_a,
            0x001b_7a08,
            24,
            &|c, rng, seed| prep_acct_manager(c, rng, seed, &[0x15, 0x16]),
        );
    }

    // manager 0xc, 0xd and neither
    #[test]
    fn account_mem_update_state_10_boundary() {
        boundary(
            account_mem_update_state_10_a,
            0x001b_7a50,
            24,
            &|c, rng, seed| prep_acct_manager(c, rng, seed, &[0xc, 0xd]),
        );
    }

    // manager 4 (remembered login equal/different for name and password) and 5 (kinds 1, 5, 6, 2 with unformatted/formatted, others) and neither
    #[test]
    fn account_mem_update_state_14_boundary() {
        boundary(
            account_mem_update_state_14_a,
            0x001b_7a98,
            96,
            &|c, rng, seed| prep_acct_manager(c, rng, seed, &[4, 5]),
        );
    }

    // manager 0x10, 0x11 and neither
    #[test]
    fn account_mem_update_state_16_boundary() {
        boundary(
            account_mem_update_state_16_a,
            0x001b_7bc0,
            24,
            &|c, rng, seed| prep_acct_manager(c, rng, seed, &[0x10, 0x11]),
        );
    }

    // manager 0x10, 0x11 and neither
    #[test]
    fn account_mem_update_state_1a_boundary() {
        boundary(
            account_mem_update_state_1a_a,
            0x001b_7c28,
            24,
            &|c, rng, seed| prep_acct_manager(c, rng, seed, &[0x10, 0x11]),
        );
    }

    // manager 0xc, 0xd and neither
    #[test]
    fn account_mem_update_state_1b_boundary() {
        boundary(
            account_mem_update_state_1b_a,
            0x001b_7c70,
            24,
            &|c, rng, seed| prep_acct_manager(c, rng, seed, &[0xc, 0xd]),
        );
    }

    // every state 0..31 with the manager kind 0, 1, 2, 5 and card-slot answers 0, 1, upper-word-only
    #[test]
    fn account_mem_update_boundary() {
        boundary(account_mem_update_a, 0x001b_7cb8, 128, &prep_acct_update);
    }

    // every kind 0..27 (and an upper-word kind), state 3/23/9/0/17/5, busy and pending set/clear, manager state 0x16/0x15, formatted/unformatted/missing card
    #[test]
    fn account_mem_show_error_popup_boundary() {
        boundary(
            account_mem_show_error_popup_a,
            0x001b_7e40,
            392,
            &prep_acct_error,
        );
    }

    // states 3..28 (the three text shapes and none) and out-of-range states
    #[test]
    fn account_mem_format_not_detected_text_boundary() {
        boundary(
            account_mem_format_not_detected_text_a,
            0x001b_8238,
            34,
            &prep_acct_text,
        );
    }

    // states 3, 9, 15, 17, 23, 28, the others and out-of-range states
    #[test]
    fn account_mem_format_failed_text_boundary() {
        boundary(
            account_mem_format_failed_text_a,
            0x001b_83c0,
            34,
            &prep_acct_text,
        );
    }

    // every state 0..32 against messages 15, 16, 20, 22, an upper-word 15, 17 and 0; missing/present card, pending, answer, mismatch and stored popup event
    #[test]
    fn account_mem_on_child_event_boundary() {
        boundary(
            account_mem_on_child_event_a,
            0x001b_84d8,
            7920,
            &prep_acct_child,
        );
    }

    // a1, a2 and the owner object forwarded to the slot-24 method
    result_pair!(new_account_mem_v24, account_mem_v24_a);
    #[test]
    fn account_mem_v24_boundary() {
        boundary(new_account_mem_v24, 0x001b_8860, 8, &prep_acct_v24);
    }

    // 13, 21, 7, 25, others and upper-word ids
    result_pair!(
        new_account_mem_popup_id_to_state,
        account_mem_popup_id_to_state_a
    );
    #[test]
    fn account_mem_popup_id_to_state_boundary() {
        leaf_boundary(
            new_account_mem_popup_id_to_state,
            0x001b_8890,
            20,
            &prep_acct_id,
        );
    }

    // online 0, 1, an upper-word-only value and 2
    result_pair!(new_step1_ctor, step1_ctor_a);
    #[test]
    fn step1_ctor_boundary() {
        boundary(new_step1_ctor, 0x001b_88f0, 24, &prep_step1_ctor);
    }

    // online flag 0, 1, 5; screen created or not (also upper-word-only)
    result_pair!(new_step1_init, step1_init_a);
    #[test]
    fn step1_init_boundary() {
        boundary(new_step1_init, 0x001b_8960, 36, &prep_step1_init);
    }

    // forwards to the base update
    result_pair!(new_step1_update, step1_update_a);
    #[test]
    fn step1_update_boundary() {
        boundary(new_step1_update, 0x001b_89e8, 8, &prep_step1);
    }

    // active 0, 1, upper-word-only; confirm button present or absent; fields filled or not
    result_pair!(new_step1_transition_in, step1_transition_in_a);
    #[test]
    fn step1_transition_in_boundary() {
        boundary(
            new_step1_transition_in,
            0x001b_8a08,
            24,
            &prep_step1_transition,
        );
    }

    // the six named widgets and an unnamed one, online and offline
    #[test]
    fn step1_on_widget_created_boundary() {
        boundary(
            step1_on_widget_created_a,
            0x001b_8aa0,
            28,
            &prep_step1_created,
        );
    }

    // messages 5, 6, 8, 9, 13, 14, 7, upper-word 5 and 99 against the seven widget names and an unnamed one, online and offline, with and without a widget, objects found or not, validation 0/1/upper-word-only
    #[test]
    fn step1_on_widget_action_boundary() {
        boundary(
            step1_on_widget_action_a,
            0x001b_8c38,
            7920,
            &prep_step1_action,
        );
    }

    // ten help-popup stores/calls in order
    #[test]
    fn step1_fill_help_popup_boundary() {
        boundary(step1_fill_help_popup_a, 0x001b_9088, 8, &prep_step1_menu);
    }

    // kinds 15, 16, 20, 22, upper-word 17 and others
    #[test]
    fn step1_on_save_account_answer_boundary() {
        boundary(
            step1_on_save_account_answer_a,
            0x001b_91c8,
            33,
            &prep_step1_kind,
        );
    }

    // messages 15..23, an upper-word 17 and 0; edit-done flag set and clear
    #[test]
    fn step1_on_edit_done_popup_event_boundary() {
        boundary(
            step1_on_edit_done_popup_event_a,
            0x001b_92c8,
            2900,
            &prep_step1_kind,
        );
    }

    // child ids 2078, 2092, 0 and 5
    #[test]
    fn step1_on_child_event_boundary() {
        boundary(step1_on_child_event_a, 0x001b_9428, 44, &prep_step1_kind);
    }

    // event 0xce, upper-word 0xce and others
    result_pair!(new_step1_on_net_event, step1_on_net_event_a);
    #[test]
    fn step1_on_net_event_boundary() {
        boundary(new_step1_on_net_event, 0x001b_9488, 16, &prep_step1_net);
    }

    // all 16 combinations of empty/non-empty strings
    result_pair!(new_step1_all_fields_filled, step1_all_fields_filled_a);
    #[test]
    fn step1_all_fields_filled_boundary() {
        leaf_boundary(
            new_step1_all_fields_filled,
            0x001b_9558,
            32,
            &prep_step1_filled,
        );
    }

    // object found or not
    #[test]
    fn step1_set_account_name_text_boundary() {
        boundary(step1_set_account_name_text_a, 0x001b_95c0, 24, &prep_step1);
    }

    // object found or not
    #[test]
    fn step1_set_password_text_boundary() {
        boundary(step1_set_password_text_a, 0x001b_9610, 24, &prep_step1);
    }

    // object found or not
    #[test]
    fn step1_set_confirm_password_text_boundary() {
        boundary(
            step1_set_confirm_password_text_a,
            0x001b_9678,
            24,
            &prep_step1,
        );
    }

    // object found or not; email empty or not
    #[test]
    fn step1_set_email_text_boundary() {
        boundary(
            step1_set_email_text_a,
            0x001b_96e0,
            24,
            &prep_step1_email_text,
        );
    }

    // list found or not; answer zero/non-zero; the byte the callee wrote
    #[test]
    fn step1_set_inform_selection_boundary() {
        boundary(step1_set_inform_selection_a, 0x001b_9740, 24, &prep_step1);
    }

    // list found or not; answer zero/non-zero; the byte the callee wrote
    #[test]
    fn step1_set_share_info_selection_boundary() {
        boundary(
            step1_set_share_info_selection_a,
            0x001b_97b0,
            24,
            &prep_step1,
        );
    }

    // keyboard kinds 10..13, 9 and 14; text widget present or absent; email empty or not
    #[test]
    fn step1_on_keyboard_done_boundary() {
        boundary(
            step1_on_keyboard_done_a,
            0x001b_9820,
            48,
            &prep_step1_keyboard,
        );
    }

    // five strings from empty to long, five widget widths, four scales: texts that fit and texts that are cut
    #[test]
    fn step1_set_truncated_text_boundary() {
        truncate_boundary(step1_set_truncated_text_a, 0x001b_9950, 100);
    }

    // nine addresses: empty (both popups), short, long without @ or ., valid
    result_pair!(new_step1_validate_email, step1_validate_email_a);
    #[test]
    fn step1_validate_email_boundary() {
        boundary(
            new_step1_validate_email,
            0x001b_9b18,
            36,
            &prep_validate_email,
        );
    }

    // nine addresses with and without @ and .
    result_pair!(
        new_step1_is_email_format_valid,
        step1_is_email_format_valid_a
    );
    #[test]
    fn step1_is_email_format_valid_boundary() {
        boundary(
            new_step1_is_email_format_valid,
            0x001b_9cd8,
            36,
            &prep_validate_email,
        );
    }

    // eleven names: empty, short, long, digit start, spaces, invalid character, valid
    result_pair!(
        new_step1_validate_account_name,
        step1_validate_account_name_a
    );
    #[test]
    fn step1_validate_account_name_boundary() {
        boundary(
            new_step1_validate_account_name,
            0x001b_9d68,
            44,
            &prep_validate_name,
        );
    }

    // signed-byte boundaries and whole-word values
    result_pair!(new_step1_char_in_range, step1_char_in_range_a);
    #[test]
    fn step1_char_in_range_boundary() {
        leaf_boundary(new_step1_char_in_range, 0x001b_9f68, 120, &prep_char_range);
    }

    // six passwords against matching and different confirmations
    result_pair!(new_step1_validate_password, step1_validate_password_a);
    #[test]
    fn step1_validate_password_boundary() {
        boundary(
            new_step1_validate_password,
            0x001b_9fa0,
            24,
            &prep_validate_password,
        );
    }

    // all 27 combinations of the three answers (zero, one, upper-word-only)
    result_pair!(new_step1_validate_fields, step1_validate_fields_a);
    #[test]
    fn step1_validate_fields_boundary() {
        boundary(
            new_step1_validate_fields,
            0x001b_a110,
            27,
            &prep_validate_fields,
        );
    }

    // online and offline
    #[test]
    fn step1_backup_account_info_boundary() {
        boundary(step1_backup_account_info_a, 0x001b_a178, 32, &prep_step1);
    }

    // copies the backups into the record
    #[test]
    fn step1_restore_account_info_boundary() {
        boundary(step1_restore_account_info_a, 0x001b_a218, 16, &prep_step1);
    }

    // all eight combinations of the three change flags
    #[test]
    fn step1_submit_edits_boundary() {
        boundary(step1_submit_edits_a, 0x001b_a280, 16, &prep_step1_submit);
    }

    // record strings equal or different from the backups; list answers equal or different
    #[test]
    fn step1_detect_changes_boundary() {
        boundary(step1_detect_changes_a, 0x001b_a358, 64, &prep_step1);
    }

    // kind 74 and the vtable
    result_pair!(new_ssx_world_ctor, ssx_world_ctor_a);
    #[test]
    fn ssx_world_ctor_boundary() {
        boundary(new_ssx_world_ctor, 0x001c_1c50, 8, &prep_step1_ctor);
    }

    // screen created or not; lobby answer zero or not
    #[test]
    fn ssx_world_init_boundary() {
        boundary(ssx_world_init_a, 0x001c_1c90, 24, &prep_world_init);
    }

    // forwards to the base update
    result_pair!(new_ssx_world_update, ssx_world_update_a);
    #[test]
    fn ssx_world_update_boundary() {
        boundary(new_ssx_world_update, 0x001c_1d10, 8, &prep_step1);
    }

    // help popup calls in order
    #[test]
    fn ssx_world_fill_help_popup_boundary() {
        boundary(
            ssx_world_fill_help_popup_a,
            0x001c_1d30,
            8,
            &prep_step1_menu,
        );
    }

    // the four named widgets and an unnamed one
    #[test]
    fn ssx_world_on_widget_created_boundary() {
        boundary(
            ssx_world_on_widget_created_a,
            0x001c_1e08,
            20,
            &prep_world_created,
        );
    }

    // messages 1..9, an upper-word 5 and 0; widget absent or present; entries 0..4 and 7; messenger flags
    #[test]
    fn ssx_world_on_widget_action_boundary() {
        boundary(
            ssx_world_on_widget_action_a,
            0x001c_1ea8,
            264,
            &prep_world_action,
        );
    }

    // kind 75 and the vtable
    result_pair!(new_quick_messages_ctor, quick_messages_ctor_a);
    #[test]
    fn quick_messages_ctor_boundary() {
        boundary(new_quick_messages_ctor, 0x001c_20f8, 8, &prep_step1_ctor);
    }

    // screen created or not; the dirty flag cleared
    #[test]
    fn quick_messages_init_boundary() {
        boundary(quick_messages_init_a, 0x001c_2138, 12, &prep_world_init);
    }

    // forwards to the base update
    result_pair!(new_quick_messages_update, quick_messages_update_a);
    #[test]
    fn quick_messages_update_boundary() {
        boundary(new_quick_messages_update, 0x001c_21a0, 8, &prep_quick);
    }

    // help popup calls in order
    #[test]
    fn quick_messages_fill_help_popup_boundary() {
        boundary(
            quick_messages_fill_help_popup_a,
            0x001c_21c0,
            8,
            &prep_step1_menu,
        );
    }

    // the title widget, the Menu widget, every message row and an unnamed one
    #[test]
    fn quick_messages_on_widget_created_boundary() {
        boundary(
            quick_messages_on_widget_created_a,
            0x001c_2298,
            52,
            &prep_quick_created,
        );
    }

    // active 0, 1 and upper-word-only
    result_pair!(
        new_quick_messages_transition_in,
        quick_messages_transition_in_a
    );
    #[test]
    fn quick_messages_transition_in_boundary() {
        boundary(
            new_quick_messages_transition_in,
            0x001c_23c0,
            24,
            &prep_quick_transition,
        );
    }

    // ten refresh calls
    #[test]
    fn quick_messages_refresh_all_boundary() {
        boundary(quick_messages_refresh_all_a, 0x001c_2418, 16, &prep_quick);
    }

    // rows 0..9; stored message absent (the escaped default is appended), present and
    // upper-word-only. The label, the append and the row string run as real `cBXString` code on the
    // old side and as the owned cores on the typed side.
    #[test]
    fn quick_messages_refresh_message_boundary() {
        text_boundary(
            quick_messages_refresh_message_a,
            0x001c_2468,
            80,
            &prep_quick_refresh,
        );
    }

    // as the step-1 text fitting
    #[test]
    fn quick_messages_set_text_ellipsized_boundary() {
        truncate_boundary(quick_messages_set_text_ellipsized_a, 0x001c_2578, 100);
    }

    // messages 4, 5, 6, 8, 13, 7, 9, 12, upper-word 5, 0 and 99; rows 0..12 and negative; stored message absent/present; dirty and messenger flags
    #[test]
    fn quick_messages_on_widget_action_boundary() {
        boundary(
            quick_messages_on_widget_action_a,
            0x001c_2740,
            264,
            &prep_quick_action,
        );
    }

    // row 0..10 and negative; text empty or not
    #[test]
    fn quick_messages_store_edited_message_boundary() {
        boundary(
            quick_messages_store_edited_message_a,
            0x001c_2a18,
            72,
            &prep_quick_store,
        );
    }

    // child ids 2106, 2107, 0 and 5
    #[test]
    fn quick_messages_on_child_event_boundary() {
        boundary(
            quick_messages_on_child_event_a,
            0x001c_2b48,
            48,
            &prep_quick_kind,
        );
    }

    // messages 15, others and upper-word 15
    #[test]
    fn quick_messages_on_reset_popup_event_boundary() {
        boundary(
            quick_messages_on_reset_popup_event_a,
            0x001c_2ba8,
            36,
            &prep_quick_kind,
        );
    }

    // messages 15, 16, others and upper-word 15/16
    #[test]
    fn quick_messages_on_save_popup_event_boundary() {
        boundary(
            quick_messages_on_save_popup_event_a,
            0x001c_2c50,
            36,
            &prep_quick_kind,
        );
    }

    // answers 0
    result_pair!(new_account_mem_v29, account_mem_v29_a);
    #[test]
    fn account_mem_v29_boundary() {
        leaf_boundary(new_account_mem_v29, 0x001d_e908, 8, &prep_acct);
    }

    // returns at once
    fn new_account_mem_v32(c: &mut Cpu) {
        account_mem_v32_a(c);
        let value = c.pc;
        w32(c, RESULT, value);
    }
    #[test]
    fn account_mem_v32_boundary() {
        leaf_boundary(new_account_mem_v32, 0x001d_e910, 8, &|c, rng, seed| {
            prep_acct(c, rng, seed);
            c.g[RA][0] = 0x0040_0000 + 8 * seed as u64;
        });
    }

    // the two named tags, formatted unknown tags, zero, upper-word tags
    result_pair!(new_lobby_man_get_error_string, lobby_man_get_error_string_a);
    // Named tags ("dupl", "time", with and without upper-word garbage) and unknown tags (the
    // formatted text with the characters). The tags have no zero byte: the old buffer keeps the
    // bytes after a NUL inside the 64-byte buffer, the owned text does not need them (an
    // undefined read), so the test stays off those paths.
    #[test]
    fn lobby_man_get_error_string_boundary() {
        text_boundary_with(
            new_lobby_man_get_error_string,
            0x0026_0e50,
            28,
            &prep_lobby_error,
            lobby_error_map,
        );
    }
}
