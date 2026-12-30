//! Front-end popup states, part 4: the small state constructors and destructors of the lobby
//! menu, chat room, reward-gallery videos, request line, multiplayer select, online character
//! select, duplicate-account, stats and read-message popup states, and the `MessageCenter`
//! (the human rider's inbox, the message flags and the event-driven message posters).
//!
//! Guest layouts (state objects, the inbox inside the player profile, the group and message
//! tables, gp-relative flags) stay where register-level code still reads them; locals, loops and
//! switches are native. Cycle charges, saved-register spills and guest stack frames are absent.
//! Calls into code that is still register-level go through [`call`] by address, with every
//! argument register the old body set (a0..a3, then t0..t3); same-unit calls stay by address so
//! the call logs match until the old bodies are deleted.

use crate::abi;
use crate::call::{Flow, Unwound};
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::{A0, T0};
use ssx3_ee_rt::cpu::reg::{GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::GameModule;
use ssx3_game_base::replay::{is_playback, replay_state};

/// A call into register-level code that can unwind.
pub type Res<T> = Result<T, Unwound>;

// ---------------------------------------------------------------------------------------------
// Shared helpers (this file only).

/// `base + field` as a guest address.
pub fn at(base: u64, field: u32) -> u32 {
    (base as u32).wrapping_add(field)
}

/// `addiu`: `base + field` sign-extended into a whole register (an interior pointer).
pub fn sub(base: u64, field: u32) -> u64 {
    sx(at(base, field))
}

/// `lw base+field`, sign-extended.
pub fn rd(c: &mut Cpu, base: u64, field: u32) -> u64 {
    c.lw(at(base, field))
}

/// `sw base+field` of the low word.
pub fn wr(c: &mut Cpu, base: u64, field: u32, value: u64) {
    c.sw(at(base, field), value);
}

/// `gp + offset` (a global's address).
pub fn gp_addr(c: &Cpu, offset: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(offset as u32)
}

/// `lw gp+offset`, sign-extended: the value of a gp-relative global.
pub fn gp_word(c: &mut Cpu, offset: i32) -> u64 {
    let address = gp_addr(c, offset);
    c.lw(address)
}

/// `x + 1` as a 32-bit sign-extended register value (`addiu x, x, 1`).
pub fn inc(x: u64) -> u64 {
    sx((x as u32).wrapping_add(1))
}

/// `x * k` as the low 32 bits (`mult`'s result register).
pub fn mul32(x: u64, k: u32) -> u32 {
    (x as u32).wrapping_mul(k)
}

/// `divu` remainder of the low words: `hi` for a nonzero divisor, the dividend for zero (the
/// R5900 does not trap), sign-extended.
pub fn remu(dividend: u64, divisor: u64) -> u64 {
    let n = dividend as u32;
    let d = divisor as u32;
    sx(if d == 0 { n } else { n % d })
}

/// A guest call with whole-register arguments (a0..a3, then t0..t3); unlisted a0..a3 are zero,
/// unlisted t0..t3 stay as they are. Returns the whole `v0`.
pub fn call(c: &mut Cpu, target: u32, args: &[u64]) -> Res<u64> {
    Ok(icall(c, target, &Args::whole_zeroed(args, 4))?.v0)
}

// ---------------------------------------------------------------------------------------------
// Guest callees (register-level code this unit still calls) and layouts.

pub const NET_FE_STATE_CTOR: u32 = 0x001a_8500;
pub const NET_FE_STATE_DTOR: u32 = 0x001a_85d0;
pub const UI_STATE_CTOR: u32 = 0x0039_e2a0;
pub const UI_STATE_DTOR: u32 = 0x0039_e390;
pub const STRING_DTOR: u32 = 0x0031_8260;
pub const GALLERY_V29: u32 = 0x001d_fac8;
pub const GALLERY_RELEASE_TEXTURES: u32 = 0x001d_00c0;

pub const BE_GET: u32 = 0x0014_dc80;
pub const BE_INTERFACE: u32 = 0x0014_dd58;
pub const BE_RIDER_MESSAGES: u32 = 0x0014_7908;
pub const BE_GET_FLAG: u32 = 0x0014_7980;
pub const BE_SET_FLAG: u32 = 0x0014_7a30;
pub const BE_SET_HELP_DONE: u32 = 0x0014_75c0;
pub const BE_GET_HELP_DONE: u32 = 0x0014_7580;
pub const BE_HUMAN_RIDER: u32 = 0x0014_6e98;
pub const BE_RIDER_CHARACTER: u32 = 0x0014_7398;
pub const BE_RIVAL_LOCKED: u32 = 0x0014_64d0;
pub const BE_HAS_PLAYED: u32 = 0x0014_5ef0;
pub const BE_PEAK_LOCKED: u32 = 0x0014_6008;
pub const BE_MONEY_EARNED: u32 = 0x0015_09f8;
pub const BE_EARNINGS_TARGET: u32 = 0x0015_88b0;
pub const BE_TROPHY_OWNED: u32 = 0x0015_7bf0;

pub const MC_INIT_GROUP_TABLE: u32 = 0x001e_12f0;
pub const MC_TRIGGER_GROUPS: u32 = 0x001e_14c0;
pub const MC_EMPTY_TRIGGER: u32 = 0x001e_1548;
pub const MC_MATCH_CHARACTER: u32 = 0x001e_1a30;
pub const MC_PICK_FORESHADOW: u32 = 0x001e_1ad0;
pub const MC_POST_PEAK_B: u32 = 0x001e_20d0;
pub const MC_POST_PEAK_A: u32 = 0x001e_2220;
pub const MC_BC_FINISH_A: u32 = 0x001e_2648;
pub const MC_BC_FINISH_B: u32 = 0x001e_2828;
pub const MC_CHARACTER_FLAG_ID: u32 = 0x001e_2b38;
pub const MC_COUNT_GROUP_MESSAGES: u32 = 0x001e_2bb8;
pub const MC_GROUP_MESSAGE_ID: u32 = 0x001e_2c80;
pub const MC_IS_MESSAGE_OF_TYPE: u32 = 0x001e_2d58;
pub const MC_POST_MESSAGE: u32 = 0x001e_2fe0;
pub const MC_PICK_VARIANT: u32 = 0x001e_3100;
pub const MC_REMOVE_MESSAGE: u32 = 0x001e_31b8;
pub const MC_REMOVE_MESSAGES_OF_GROUP: u32 = 0x001e_32c8;
pub const MC_FIND_MESSAGE: u32 = 0x001e_3388;
pub const MC_GET_MESSAGE_COUNT: u32 = 0x001e_33e8;
pub const MC_GET_MESSAGE_ID: u32 = 0x001e_3620;
pub const MC_GET_INBOX: u32 = 0x001e_39f8;
pub const MC_IS_FLAG_SET: u32 = 0x001e_3a30;
pub const MC_SET_FLAG: u32 = 0x001e_3a78;

pub const STR_HASH: u32 = 0x0031_7670;
pub const RAND: u32 = 0x0031_77f0;
pub const ALLOC_NAMED: u32 = 0x0031_7e30;
pub const FREE: u32 = 0x0031_7e98;
pub const UI_FIND_STATE: u32 = 0x0039_f9d8;

/// `cFEState` fields every state shares.
pub const STATE_VTABLE: u32 = 0x08;

// Vtable pointers the constructors and destructors store (addresses in the game's `.data`).
pub const CHAT_ROOM_VTABLE: u32 = 0x0047_0000 - 0x51a8;
pub const LOBBY_MENU_VTABLE: u32 = 0x0047_0000 - 0x5808;
pub const GALLERY_VIDEOS_VTABLE: u32 = 0x0047_0000 - 0x6238;
pub const GALLERY_VIDEOS_DTOR_VTABLE: u32 = 0x0047_0000 - 0x5c38;
pub const REQUEST_LINE_VTABLE: u32 = 0x0047_0000 - 0x6c88;
pub const SEL_MULTI_VTABLE: u32 = 0x0047_0000 - 0x6db8;
pub const UI_STATE_BASE_VTABLE: u32 = 0x0047_0000 - 0x2f30;
pub const ONLINE_SELECT_VTABLE: u32 = 0x0047_0000 - 0x73f0;
pub const CREATE_DUPLICATE_VTABLE: u32 = 0x0047_0000 - 0x7b60;
pub const STATS_VTABLE: u32 = 0x0047_0000 - 0x7d88;
pub const READ_MESSAGE_VTABLE: u32 = 0x0046_0000 + 0x7e18;

pub const CHAT_ROOM_F6F8: u32 = 0x6f8;
pub const LOBBY_STRING_A: u32 = 0xb80;
pub const LOBBY_STRING_B: u32 = 0x76c;
pub const ONLINE_SELECT_F6DC: u32 = 0x6dc;
pub const READ_MESSAGE_F6D0: u32 = 0x6d0;
pub const READ_MESSAGE_F6DC: u32 = 0x6dc;
pub const READ_MESSAGE_F6E0: u32 = 0x6e0;
pub const READ_MESSAGE_F6E4: u32 = 0x6e4;
/// The gp-relative word (`gp + 0xda0`) the lobby menu and the read-message popup copy.
pub const GP_STATE_TEXT: i32 = 0xda0;

/// The game's message-center globals (gp-relative).
pub const GP_APP: i32 = -0x848; // SSXApp
pub const GP_OPEN_FLAG: i32 = -0x1030; // the message center is open (suspends the update)
pub const GP_GROUPS_READY: i32 = -0x1028;
pub const GP_LAST_TRIGGER: i32 = -0x1034;
pub const GP_OPEN_REQUEST: i32 = -0x1024;
pub const GP_EXPAND_FOLDERS: i32 = -0x102c;
pub const GP_CLOCK_OWNER: i32 = 0x2a74; // the app manager whose +0x1c is the tick
pub const APP_GAME: u32 = 0x84;
#[cfg(test)]
pub const GAME_REPLAY: u32 = 0x28;
#[cfg(test)]
pub const GAME_UI: u32 = 0x48;
pub const APP_CLOCK: u32 = 0x1c;
/// Ticks between two runs of the periodic triggers.
pub const TRIGGER_PERIOD: i64 = 600;

/// Static tables: message groups (0x14-byte records) and messages (0x18-byte records).
pub const GROUP_TABLE: u32 = 0x0044_1630;
pub const GROUP_STRIDE: u32 = 0x14;
pub const GROUPS: u64 = 61;
pub const MESSAGE_TABLE: u32 = 0x004c_6c08;
pub const MESSAGE_STRIDE: u32 = 0x18;
pub mod group {
    pub const KIND: u32 = 0x0;
    pub const START: u32 = 0x4;
    pub const COUNT: u32 = 0x8;
    pub const CATEGORY: u32 = 0xc;
    pub const FOLDER: u32 = 0x10;
}
pub mod message {
    pub const GROUP: u32 = 0x4;
    pub const KIND: u32 = 0x8;
    pub const SENDER: u32 = 0xc;
}
/// The inbox inside the human rider's profile: 25 `{ id: u32, variant: u8 }` entries of 8 bytes,
/// then the read mask and the count byte.
pub const INBOX_VARIANT: u32 = 0x4;
pub const INBOX_MASK: u32 = 0xc8;
pub const INBOX_COUNT: u32 = 0xcc;
pub const INBOX_FULL: u64 = 0x19;

/// Messages per group, in group order (`initMessageGroups`).
pub const GROUP_COUNTS: [u32; 61] = [
    0, 6, 6, 6, 6, 6, 6, 11, 17, 7, 6, 8, // 0..11
    3, 3, 3, 3, 3, 3, 3, 3, 3, 3, // 12..21 (aggression)
    4, 4, 4, 4, 4, 4, // 22..27 (back-country results)
    16, 16, 16, 16, 16, 16, // 28..33 (foreshadowing)
    2, 2, 2, 2, 2, 2, // 34..39 (challenge results)
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, // 40..51 (pending challenge flags)
    1, 1, 1, 1, 1, 1, 1, 1, 1, // 52..60
];

/// The sender-name string ids (`kT_CHARMoby` ... `kT_FAQFolder`): 13 strings, 0x10 apart.
pub const SENDER_NAMES: u32 = 0x0047_0000 - 0x21a0;
/// The name `pickForeshadowMessage` allocates its list under.
pub const FORESHADOW_LIST_NAME: u32 = 0x0047_0000 - 0x2208;
/// `"hud_b"`: the HUD state `queueMessage` notifies.
pub const HUD_STATE_NAME: u32 = 0x004a_0000 + 0x20d0;
/// Byte flags `ResetNewPlayerFlag` and `IsNewPlayerFlagClear` read (the new race's `cGamePath`
/// and its block).
pub const NEW_RACE_PATH: u32 = 0x0053_5c11;
pub const NEW_RACE_BLOCK: u32 = 0x0053_5bc8;

// ---------------------------------------------------------------------------------------------
// Constructors, destructors and the small state accessors.

/// `cFEStateChatRoom_ctor_2(this)`: the net front-end base state, then the word at `+0x6f8`
/// cleared and the chat-room vtable.
pub fn chat_room_ctor_2(c: &mut Cpu, this: u64) -> Res<u64> {
    call(c, NET_FE_STATE_CTOR, &[this, 0, 0])?;
    wr(c, this, CHAT_ROOM_F6F8, 0);
    wr(c, this, STATE_VTABLE, CHAT_ROOM_VTABLE as u64);
    Ok(this)
}

/// `cFEStateChatRoom_v13`: an empty virtual.
pub fn chat_room_v13() {}

/// `cFEStateLobbyMenu_ctor_2(this)`: the net front-end base state, the lobby-menu vtable and the
/// shared text word (`gp + 0xda0`, read after the base constructor) in two string slots.
pub fn lobby_menu_ctor_2(c: &mut Cpu, this: u64) -> Res<u64> {
    call(c, NET_FE_STATE_CTOR, &[this, 0, 0])?;
    let text = gp_word(c, GP_STATE_TEXT);
    wr(c, this, STATE_VTABLE, LOBBY_MENU_VTABLE as u64);
    wr(c, this, LOBBY_STRING_A, text);
    wr(c, this, LOBBY_STRING_B, text);
    Ok(this)
}

/// `cFEStateLobbyMenu_dtor(this, flags)`: the two embedded strings, then the net front-end base
/// state (which gets the deletion flags).
pub fn lobby_menu_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    wr(c, this, STATE_VTABLE, LOBBY_MENU_VTABLE as u64);
    call(c, STRING_DTOR, &[sub(this, LOBBY_STRING_A), 2])?;
    call(c, STRING_DTOR, &[sub(this, LOBBY_STRING_B), 2])?;
    call(c, NET_FE_STATE_DTOR, &[this, flags])?;
    Ok(())
}

/// `cFEStateRewardGalleryVideos_ctor_2(this)`: the UI state base, then the videos vtable.
pub fn reward_gallery_videos_ctor_2(c: &mut Cpu, this: u64) -> Res<u64> {
    call(c, UI_STATE_CTOR, &[this, 0])?;
    wr(c, this, STATE_VTABLE, GALLERY_VIDEOS_VTABLE as u64);
    Ok(this)
}

/// `cFEStateRewardGalleryVideos_dtor(this, flags)`: the gallery's `v29` (an empty base virtual,
/// called statically with the incoming registers), its texture release (which reads only `this`:
/// it overwrites `a1` before using it), then the UI state base.
pub fn reward_gallery_videos_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    wr(c, this, STATE_VTABLE, GALLERY_VIDEOS_DTOR_VTABLE as u64);
    call(c, GALLERY_V29, &[this, flags])?;
    call(c, GALLERY_RELEASE_TEXTURES, &[this])?;
    wr(c, this, STATE_VTABLE, UI_STATE_BASE_VTABLE as u64);
    call(c, UI_STATE_DTOR, &[this, flags])?;
    Ok(())
}

/// `cFEStateRewardGalleryVideos_GetItemRecord(this, index)`: the record pointer in the table at
/// `this + 0xa28`.
pub fn reward_gallery_videos_get_item_record(c: &mut Cpu, this: u64, index: u64) -> u64 {
    let slot = (this as u32).wrapping_add((index as u32) << 2);
    c.lw(slot.wrapping_add(0xa28))
}

/// `cFEStateRewardGalleryVideos_GetItemPrice(this, record)`: the record's signed halfword at
/// `+0xc`, times ten unless it is zero or negative.
pub fn reward_gallery_videos_get_item_price(c: &mut Cpu, record: u64) -> u64 {
    let price = c.lh(at(record, 0xc));
    if (price as i64) <= 0 {
        price
    } else {
        sx(mul32(price, 10))
    }
}

/// `cFEStateRewardGalleryVideos_GetItemField0E(this, record)`: the record's signed byte at `+0xe`.
pub fn reward_gallery_videos_get_item_field0e(c: &mut Cpu, record: u64) -> u64 {
    c.lb(at(record, 0xe))
}

/// `cFEStateRewardGalleryVideos_GetItemName(this, record)`: the record's first word.
pub fn reward_gallery_videos_get_item_name(c: &mut Cpu, record: u64) -> u64 {
    c.lw(at(record, 0))
}

/// `cFEStateRequestLine_ctor_2(this)`: the UI state base, then the request-line vtable.
pub fn request_line_ctor_2(c: &mut Cpu, this: u64) -> Res<u64> {
    call(c, UI_STATE_CTOR, &[this, 0])?;
    wr(c, this, STATE_VTABLE, REQUEST_LINE_VTABLE as u64);
    Ok(this)
}

/// `cFEStateRequestLine_dtor(this, flags)`: the UI state base vtable, then its destructor.
/// `a2`/`a3` are the caller's incoming lanes, which the old body hands on untouched to the base
/// destructor (its list clear deletes arbitrary nodes through virtual destructors).
pub fn request_line_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> Flow {
    wr(c, this, STATE_VTABLE, UI_STATE_BASE_VTABLE as u64);
    call(c, UI_STATE_DTOR, &[this, flags, a2, a3])?;
    Ok(())
}

/// `FEScreenSelMulti_ctor_2(this)`: the UI state base, then the multiplayer-select vtable.
pub fn screen_sel_multi_ctor_2(c: &mut Cpu, this: u64) -> Res<u64> {
    call(c, UI_STATE_CTOR, &[this, 0])?;
    wr(c, this, STATE_VTABLE, SEL_MULTI_VTABLE as u64);
    Ok(this)
}

/// `FEScreenSelMulti_dtor(this, flags)`: the UI state base vtable, then its destructor.
/// `a2`/`a3` are the caller's incoming lanes, handed on untouched to the base destructor.
pub fn screen_sel_multi_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> Flow {
    wr(c, this, STATE_VTABLE, UI_STATE_BASE_VTABLE as u64);
    call(c, UI_STATE_DTOR, &[this, flags, a2, a3])?;
    Ok(())
}

/// `cFEStateOnlineCharacterSelect_ctor_2(this)`: the net front-end base state, the word at
/// `+0x6dc` cleared, then the online-select vtable.
pub fn online_character_select_ctor_2(c: &mut Cpu, this: u64) -> Res<u64> {
    call(c, NET_FE_STATE_CTOR, &[this, 0, 0])?;
    wr(c, this, ONLINE_SELECT_F6DC, 0);
    wr(c, this, STATE_VTABLE, ONLINE_SELECT_VTABLE as u64);
    Ok(this)
}

/// `cFEStateOnlineCharacterSelect_dtor(this, flags)`: the vtable, then the net front-end base
/// destructor. `a2`/`a3` are the caller's incoming lanes, handed on untouched to the base
/// destructor (its queue and list clears delete arbitrary nodes through virtual destructors).
pub fn online_character_select_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> Flow {
    wr(c, this, STATE_VTABLE, ONLINE_SELECT_VTABLE as u64);
    call(c, NET_FE_STATE_DTOR, &[this, flags, a2, a3])?;
    Ok(())
}

/// `cFEStateCreateDuplicate_ctor_2(this)`: the net front-end base state, then the vtable.
pub fn create_duplicate_ctor_2(c: &mut Cpu, this: u64) -> Res<u64> {
    call(c, NET_FE_STATE_CTOR, &[this, 0, 0])?;
    wr(c, this, STATE_VTABLE, CREATE_DUPLICATE_VTABLE as u64);
    Ok(this)
}

/// `cFEStateCreateDuplicate_dtor(this, flags)`: the vtable, then the net front-end base
/// destructor. `a2`/`a3` are the caller's incoming lanes, handed on untouched to the base
/// destructor.
pub fn create_duplicate_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> Flow {
    wr(c, this, STATE_VTABLE, CREATE_DUPLICATE_VTABLE as u64);
    call(c, NET_FE_STATE_DTOR, &[this, flags, a2, a3])?;
    Ok(())
}

/// `cFEStateCreateDuplicate_v29`: a virtual that answers 0.
pub fn create_duplicate_v29() -> u64 {
    0
}

/// `cFEStateStats_dtor(this, flags)`: the stats vtable, then the net front-end base destructor.
/// `a2`/`a3` are the caller's incoming lanes, handed on untouched to the base destructor.
pub fn stats_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> Flow {
    wr(c, this, STATE_VTABLE, STATS_VTABLE as u64);
    call(c, NET_FE_STATE_DTOR, &[this, flags, a2, a3])?;
    Ok(())
}

/// `cFEStateStats_v13`: an empty virtual.
pub fn stats_v13() {}

/// `cFEStateReadMessagePopup_ctor_2(this)`: the net front-end base state, the popup vtable and
/// the shared text word, with three flag words cleared.
pub fn read_message_popup_ctor_2(c: &mut Cpu, this: u64) -> Res<u64> {
    call(c, NET_FE_STATE_CTOR, &[this, 0, 0])?;
    let text = gp_word(c, GP_STATE_TEXT);
    wr(c, this, STATE_VTABLE, READ_MESSAGE_VTABLE as u64);
    wr(c, this, READ_MESSAGE_F6D0, text);
    wr(c, this, READ_MESSAGE_F6DC, 0);
    wr(c, this, READ_MESSAGE_F6E0, 0);
    wr(c, this, READ_MESSAGE_F6E4, 0);
    Ok(this)
}

/// `cFEStateReadMessagePopup_TransitionOut`: a virtual that answers 1.
pub fn read_message_popup_transition_out() -> u64 {
    1
}

// ---------------------------------------------------------------------------------------------
// MessageCenter: tables and flags.

/// The record of message group `index` in the group table (a 32-bit address computation).
pub fn group_record(index: u64) -> u32 {
    GROUP_TABLE.wrapping_add(mul32(index, GROUP_STRIDE))
}

/// The record of message `index` in the message table.
pub fn message_record(index: u64) -> u32 {
    MESSAGE_TABLE.wrapping_add(mul32(index, MESSAGE_STRIDE))
}

/// `BELibrary_Get()` then `GetInterface(be, kind)`: the interface the message center asks for
/// (1 is the new-player interface).
pub fn be_interface(c: &mut Cpu, kind: u64) -> Res<u64> {
    let be = call(c, BE_GET, &[])?;
    call(c, BE_INTERFACE, &[be, kind])
}

/// Whether a replay is playing (the first word of the game's replay block is 1..=9): the posters
/// are silent then.
pub fn replay_active(c: &mut Cpu) -> bool {
    let app = gp_word(c, GP_APP);
    let game = rd(c, app, APP_GAME);
    let replay = c.read_object::<GameModule, _>(game as u32, |g| g.replay);
    is_playback(replay_state(c, replay))
}

/// `MessageCenter_InitGroupTable()`: the per-group message counts, then each group's first message
/// as the running sum of the counts before it.
pub fn init_group_table(c: &mut Cpu) {
    for (index, &count) in GROUP_COUNTS.iter().enumerate() {
        c.sw(group_record(index as u64) + group::COUNT, count as u64);
    }
    c.sw(group_record(0) + group::START, 0);
    for index in 1..GROUPS {
        let previous = group_record(index - 1);
        let start = c.lw(previous + group::START);
        let count = c.lw(previous + group::COUNT);
        let sum = (start as u32).wrapping_add(count as u32);
        c.sw(group_record(index) + group::START, sum as u64);
    }
}

/// `MessageCenter_Update()`: unless the message center is open, build the group table once, then
/// every 600 clock ticks run the periodic (type 1) triggers and remember the clock.
pub fn update(c: &mut Cpu) -> Flow {
    if gp_word(c, GP_OPEN_FLAG) != 0 {
        return Ok(());
    }
    let ready = gp_word(c, GP_GROUPS_READY);
    let mut owner = gp_word(c, GP_CLOCK_OWNER);
    if ready == 0 {
        let address = gp_addr(c, GP_GROUPS_READY);
        c.sw(address, 1);
        call(c, MC_INIT_GROUP_TABLE, &[])?;
        owner = gp_word(c, GP_CLOCK_OWNER);
    }
    let last = gp_word(c, GP_LAST_TRIGGER);
    let now = rd(c, owner, APP_CLOCK);
    let elapsed = sx((now as u32).wrapping_sub(last as u32));
    if (elapsed as i64) < TRIGGER_PERIOD + 1 {
        return Ok(());
    }
    call(c, MC_TRIGGER_GROUPS, &[1])?;
    let address = gp_addr(c, GP_LAST_TRIGGER);
    c.sw(address, now);
    Ok(())
}

/// `MessageCenter_TriggerGroups(type)`: empty the trigger of every group of `kind` (or of kind 5)
/// whose flag is clear.
pub fn trigger_groups(c: &mut Cpu, kind: u64) -> Flow {
    for index in 0..GROUPS {
        if call(c, MC_IS_FLAG_SET, &[index])? != 0 {
            continue;
        }
        let group_kind = c.lw(group_record(index) + group::KIND);
        if group_kind == kind || group_kind == 5 {
            call(c, MC_EMPTY_TRIGGER, &[index])?;
        }
    }
    Ok(())
}

/// `MessageCenter_EmptyTrigger(group)`: the empty hook.
pub fn empty_trigger() {}

/// `MessageCenter_MatchCharacter(x, y)`: whether `x` is a character id (0..=9) equal to `y`.
pub fn match_character(x: u64, y: u64) -> u64 {
    if x < 10 { (y == x) as u64 } else { 0 }
}

/// `MessageCenter_GetCharacterFlagId(character)`: the aggression group of a character, 12 + id,
/// or 61.
pub fn character_flag_id(character: u64) -> u64 {
    if character < 10 { 12 + character } else { 0x3d }
}

/// `MessageCenter_GetInbox()`: the human rider's inbox (new-player interface, rider 0).
pub fn get_inbox(c: &mut Cpu) -> Res<u64> {
    let iface = be_interface(c, 1)?;
    call(c, BE_RIDER_MESSAGES, &[iface, 0])
}

/// `MessageCenter_IsFlagSet(group)`: whether the human rider's message flag is set.
pub fn is_flag_set(c: &mut Cpu, group: u64) -> Res<u64> {
    let iface = be_interface(c, 1)?;
    let value = call(c, BE_GET_FLAG, &[iface, 0, group])?;
    Ok((value != 0) as u64)
}

/// `MessageCenter_SetFlag(group, enabled)`.
pub fn set_flag(c: &mut Cpu, group: u64, enabled: u64) -> Flow {
    let iface = be_interface(c, 1)?;
    call(c, BE_SET_FLAG, &[iface, 0, group, enabled])?;
    Ok(())
}

/// `MessageCenter_ResetNewPlayerFlag()`: unless a race is set up, clear the open request and mark
/// the new-player help done.
pub fn reset_new_player_flag(c: &mut Cpu) -> Flow {
    be_interface(c, 0)?;
    if c.lb(NEW_RACE_PATH) != 0 {
        return Ok(());
    }
    let address = gp_addr(c, GP_OPEN_REQUEST);
    c.sw(address, 0);
    let iface = be_interface(c, 1)?;
    call(c, BE_SET_HELP_DONE, &[iface, 0, 1])?;
    Ok(())
}

/// `MessageCenter_IsNewPlayerFlagClear()`: whether the message center may open.
pub fn is_new_player_flag_clear(c: &mut Cpu) -> Res<u64> {
    be_interface(c, 0)?;
    if c.lb(NEW_RACE_BLOCK + 0x49) != 0 {
        return Ok(0);
    }
    let event = c.lb(NEW_RACE_BLOCK + 0x4a);
    if event == 6 || event == 9 {
        return Ok(0);
    }
    let iface = be_interface(c, 1)?;
    let done = call(c, BE_GET_HELP_DONE, &[iface, 0])?;
    Ok((done == 0) as u64)
}

// ---------------------------------------------------------------------------------------------
// MessageCenter: the inbox.

/// `MessageCenter_GetMessageCount()`: the inbox's count byte.
pub fn get_message_count(c: &mut Cpu) -> Res<u64> {
    let inbox = call(c, MC_GET_INBOX, &[])?;
    Ok(c.lbu(at(inbox, INBOX_COUNT)))
}

/// `MessageCenter_GetEntry(index)`: the address of inbox entry `index`.
pub fn get_entry(c: &mut Cpu, index: u64) -> Res<u64> {
    let inbox = call(c, MC_GET_INBOX, &[])?;
    Ok(sx((inbox as u32).wrapping_add((index as u32) << 3)))
}

/// `MessageCenter_GetMessageId(index)`: the message id of inbox entry `index`.
pub fn get_message_id(c: &mut Cpu, index: u64) -> Res<u64> {
    let inbox = call(c, MC_GET_INBOX, &[])?;
    Ok(c.lw((inbox as u32).wrapping_add((index as u32) << 3)))
}

/// `MessageCenter_GetMessageVariant(index)`: the variant byte of inbox entry `index`.
pub fn get_message_variant(c: &mut Cpu, index: u64) -> Res<u64> {
    let inbox = call(c, MC_GET_INBOX, &[])?;
    let entry = (inbox as u32).wrapping_add((index as u32) << 3);
    Ok(c.lbu(entry.wrapping_add(INBOX_VARIANT)))
}

/// `MessageCenter_FindMessage(id)`: the inbox position of message `id`, or -1.
pub fn find_message(c: &mut Cpu, id: u64) -> Res<u64> {
    let inbox = call(c, MC_GET_INBOX, &[])?;
    let count = c.lbu(at(inbox, INBOX_COUNT));
    if count == 0 {
        return Ok(u64::MAX);
    }
    let mut entry = inbox;
    let mut position: u64 = 0;
    loop {
        let found = c.lw(entry as u32);
        if id == found {
            return Ok(position);
        }
        position = inc(position);
        entry = sub(entry, 8);
        if !((position as i64) < (count as i64)) {
            return Ok(u64::MAX);
        }
    }
}

/// `MessageCenter_GetUnreadCount()`: the number of inbox entries whose read bit is clear.
pub fn get_unread_count(c: &mut Cpu) -> Res<u64> {
    let inbox = call(c, MC_GET_INBOX, &[])?;
    let count = c.lbu(at(inbox, INBOX_COUNT));
    let mut unread: u64 = 0;
    if count == 0 {
        return Ok(unread);
    }
    let mask = c.lw(at(inbox, INBOX_MASK));
    let mut index: u64 = 0;
    loop {
        let bit = sx(1u32 << ((index as u32) & 31));
        if (mask & bit) == 0 {
            unread = inc(unread);
        }
        index = inc(index);
        if !((index as i64) < (count as i64)) {
            return Ok(unread);
        }
    }
}

/// Owned-result core of `MessageCenter_GetFirstUnread`: the message id and the inbox position of
/// the first unread entry, or `(-1, None)` when every entry is read (the position is then never
/// written). A register-level caller passes its out word as `store`: the position is written
/// there before the id lookup, as the old body did; a typed caller passes `None` and keeps the
/// position in Rust.
pub fn get_first_unread_value(c: &mut Cpu, store: Option<u64>) -> Res<(u64, Option<u64>)> {
    let inbox = call(c, MC_GET_INBOX, &[])?;
    if c.lbu(at(inbox, INBOX_COUNT)) == 0 {
        return Ok((u64::MAX, None));
    }
    let mut index: u64 = 0;
    loop {
        let mask = c.lw(at(inbox, INBOX_MASK));
        let bit = sx(1u32 << ((index as u32) & 31));
        if (mask & bit) == 0 {
            if let Some(out) = store {
                c.sw(out as u32, index);
            }
            let id = call(c, MC_GET_MESSAGE_ID, &[index])?;
            return Ok((id, Some(index)));
        }
        index = inc(index);
        let count = c.lbu(at(inbox, INBOX_COUNT));
        if !((index as i64) < (count as i64)) {
            return Ok((u64::MAX, None));
        }
    }
}

/// `MessageCenter_GetFirstUnread(out)`: store the position of the first unread entry in `*out` and
/// answer its message id, or -1 when every entry is read.
pub fn get_first_unread(c: &mut Cpu, out: u64) -> Res<u64> {
    Ok(get_first_unread_value(c, Some(out))?.0)
}

/// `MessageCenter_GetNextInGroup(message)`: `message + 1` when it is in the same group as
/// `message`, else -1.
pub fn get_next_in_group(c: &mut Cpu, message_index: u64) -> u64 {
    let next = inc(message_index);
    let following = c.lw(message_record(next) + message::GROUP);
    let current = c.lw(message_record(message_index) + message::GROUP);
    if (following ^ current) == 0 {
        next
    } else {
        u64::MAX
    }
}

/// `MessageCenter_RemoveMessage(index)`: remove inbox entry `index`, moving the later entries and
/// their read bits down one place.
pub fn remove_message(c: &mut Cpu, index: u64) -> Flow {
    let inbox = call(c, MC_GET_INBOX, &[])?;
    let count = c.lbu(at(inbox, INBOX_COUNT));
    let mut at_index = index;
    if (at_index as i64) < (sx((count as u32).wrapping_sub(1)) as i64) {
        loop {
            let next = inc(at_index);
            let entry = (inbox as u32).wrapping_add((at_index as u32) << 3);
            let low = c.lw(entry.wrapping_add(8));
            let high = c.lw(entry.wrapping_add(12));
            c.sw(entry, low);
            c.sw(entry.wrapping_add(4), high);
            let mask = c.lw(at(inbox, INBOX_MASK)) as u32;
            let moved = (mask & (1u32 << ((next as u32) & 31))) != 0;
            let own = 1u32 << ((at_index as u32) & 31);
            let updated = if moved { mask | own } else { mask & !own };
            c.sw(at(inbox, INBOX_MASK), updated as u64);
            at_index = next;
            let count = c.lbu(at(inbox, INBOX_COUNT));
            if !((at_index as i64) < (sx((count as u32).wrapping_sub(1)) as i64)) {
                break;
            }
        }
    }
    let count = c.lbu(at(inbox, INBOX_COUNT));
    c.sb(at(inbox, INBOX_COUNT), count.wrapping_sub(1));
    Ok(())
}

/// `MessageCenter_RemoveMessageById(id)`: remove the first inbox entry holding message `id`.
pub fn remove_message_by_id(c: &mut Cpu, id: u64) -> Flow {
    let inbox = call(c, MC_GET_INBOX, &[])?;
    let mut position: u64 = 0;
    let mut entry = inbox;
    loop {
        let count = c.lbu(at(inbox, INBOX_COUNT));
        if !((position as i64) < (count as i64)) {
            return Ok(());
        }
        let found = c.lw(entry as u32);
        entry = sub(entry, 8);
        if id != found {
            position = inc(position);
            continue;
        }
        call(c, MC_REMOVE_MESSAGE, &[position])?;
        return Ok(());
    }
}

/// `MessageCenter_RemoveMessagesOfGroup(group)`: remove the queued messages of `group` (the
/// examined count runs against the shrinking list, so entries at the end can be skipped).
pub fn remove_messages_of_group(c: &mut Cpu, group_index: u64) -> Flow {
    let inbox = call(c, MC_GET_INBOX, &[])?;
    if c.lbu(at(inbox, INBOX_COUNT)) == 0 {
        return Ok(());
    }
    let mut examined: u64 = 0;
    let mut kept: u64 = 0;
    let mut entry = inbox;
    loop {
        let id = c.lw(entry as u32);
        let group_of = c.lw(message_record(id) + message::GROUP);
        if group_index == group_of {
            call(c, MC_REMOVE_MESSAGE, &[kept])?;
        } else {
            entry = sub(entry, 8);
            kept = inc(kept);
        }
        examined = inc(examined);
        let count = c.lbu(at(inbox, INBOX_COUNT));
        if !((examined as i64) < (count as i64)) {
            return Ok(());
        }
    }
}

/// `MessageCenter_PickVariant(message)`: a random subject variant by the message's category.
pub fn pick_variant(c: &mut Cpu, id: u64) -> Res<u64> {
    if call(c, MC_IS_MESSAGE_OF_TYPE, &[3, id])? != 0 {
        let random = call(c, RAND, &[])?;
        return Ok(remu(random, 10) & 0xff);
    }
    if call(c, MC_IS_MESSAGE_OF_TYPE, &[5, id])? != 0 {
        let random = call(c, RAND, &[])?;
        return Ok(remu(random, 11) & 0xff);
    }
    if call(c, MC_IS_MESSAGE_OF_TYPE, &[8, id])? != 0 {
        let random = call(c, RAND, &[])?;
        return Ok(random & 3);
    }
    if call(c, MC_IS_MESSAGE_OF_TYPE, &[4, id])? != 0 {
        let random = call(c, RAND, &[])?;
        return Ok(remu(random, 10) & 0xff);
    }
    Ok(0xff)
}

/// `MessageCenter_PostMessage(id, flag)`: append message `id` (unread) to the inbox, dropping the
/// oldest entry when it is full, and tell the HUD.
pub fn post_message(c: &mut Cpu, id: u64, flag: u64) -> Flow {
    let mut variant = flag & 0xff;
    let inbox = call(c, MC_GET_INBOX, &[])?;
    if c.lbu(at(inbox, INBOX_COUNT)) == INBOX_FULL {
        call(c, MC_REMOVE_MESSAGE, &[0])?;
    }
    let kind = c.lw(message_record(id) + message::KIND);
    if kind == 1 {
        variant = call(c, MC_PICK_VARIANT, &[id])?;
    }
    let count = c.lbu(at(inbox, INBOX_COUNT));
    c.sw((inbox as u32).wrapping_add((count as u32) << 3), id);
    let count = c.lbu(at(inbox, INBOX_COUNT));
    let entry = (inbox as u32).wrapping_add((count as u32) << 3);
    c.sb(entry.wrapping_add(INBOX_VARIANT), variant);
    let count = c.lbu(at(inbox, INBOX_COUNT));
    let mask = c.lw(at(inbox, INBOX_MASK));
    let bit = sx(1u32 << ((count as u32) & 31));
    let app = gp_word(c, GP_APP);
    c.sw(at(inbox, INBOX_MASK), mask & !bit);
    let game = rd(c, app, APP_GAME);
    let ui = sx(c.read_object::<GameModule, _>(game as u32, |g| g.ui_engine));
    if ui != 0 {
        let hash = call(c, STR_HASH, &[sx(HUD_STATE_NAME)])?;
        let hud = call(c, UI_FIND_STATE, &[sub(ui, 0x18), hash])?;
        if hud != 0 {
            let vtable = rd(c, hud, 8);
            let delta = c.lh(at(vtable, 0xc0));
            let target = c.lw(at(vtable, 0xc4)) as u32;
            let this = sx((hud as u32).wrapping_add(delta as u32));
            // The old body's `move a3,v0` leaves the state pointer in a3 (the callee is the
            // HUD state's slot-0xc0 handler, whose class family is not resolved).
            call(c, target, &[this, 8, 0, hud])?;
        }
    }
    let count = c.lbu(at(inbox, INBOX_COUNT));
    c.sb(at(inbox, INBOX_COUNT), count.wrapping_add(1));
    Ok(())
}

/// `MessageCenter_IsMessageOfType(category, message)`: whether the message's group has that
/// category.
pub fn is_message_of_type(c: &mut Cpu, category: u64, message_index: u64) -> u64 {
    let group_index = c.lw(message_record(message_index) + message::GROUP);
    let found = c.lw(group_record(group_index) + group::CATEGORY);
    (found == category) as u64
}

/// `MessageCenter_GetIndexInType(message)`: the 0-based position of `message` among the messages
/// of its category.
pub fn get_index_in_type(c: &mut Cpu, message_index: u64) -> u64 {
    let own_group = c.lw(message_record(message_index) + message::GROUP);
    let own = group_record(own_group);
    let mut position: u64 = 0;
    let mut cursor: u64 = 0;
    if (message_index as i64) >= 0 {
        loop {
            let group_index = c.lw(message_record(cursor) + message::GROUP);
            let record = group_record(group_index);
            let start = c.lw(record + group::START);
            let count = c.lw(record + group::COUNT);
            let last = sx((start as u32).wrapping_add(count as u32).wrapping_sub(1));
            if (last as i64) < (message_index as i64) {
                let category = c.lw(record + group::CATEGORY);
                cursor = sx((cursor as u32).wrapping_add(count as u32));
                let own_category = c.lw(own + group::CATEGORY);
                let advanced = sx((position as u32).wrapping_add(count as u32));
                let beyond = (message_index as i64) < (cursor as i64);
                if (category ^ own_category) == 0 {
                    position = advanced;
                }
                if beyond {
                    break;
                }
            } else {
                let category = c.lw(record + group::CATEGORY);
                let own_category = c.lw(own + group::CATEGORY);
                if category == own_category {
                    let offset = sx((message_index as u32).wrapping_sub(start as u32));
                    position = sx((inc(position) as u32).wrapping_add(offset as u32));
                }
                break;
            }
        }
    }
    sx((position as u32).wrapping_sub(1))
}

/// `MessageCenter_GetSenderNameHash(kind)`: the string hash of the sender's name (characters 0..9,
/// the game title, DJ Atomica, the FAQ folder), or 0.
pub fn get_sender_name_hash(c: &mut Cpu, kind: u64) -> Res<u64> {
    if kind < 13 {
        let name = sx(SENDER_NAMES.wrapping_add(0x10 * kind as u32));
        call(c, STR_HASH, &[name])
    } else {
        Ok(0)
    }
}

/// `MessageCenter_CountGroupMessages(type, all)`: the rows the groups of `kind` take: all their
/// messages when `all`, or for a folder whose flag is set, else one row.
pub fn count_group_messages(c: &mut Cpu, kind: u64, all: u64) -> Res<u64> {
    let mut total: u64 = 0;
    for index in 0..GROUPS {
        let record = group_record(index);
        if c.lw(record + group::KIND) != kind {
            continue;
        }
        let rows = if all != 0 {
            c.lw(record + group::COUNT)
        } else if c.lw(record + group::FOLDER) == 0 {
            1
        } else if call(c, MC_IS_FLAG_SET, &[index])? == 0 {
            1
        } else {
            c.lw(record + group::COUNT)
        };
        total = sx((total as u32).wrapping_add(rows as u32));
    }
    Ok(total)
}

/// `MessageCenter_GetGroupMessageId(type, row, mode)`: the message shown in row `row` of the groups
/// of `kind` (one row per collapsed folder), or -1 past the last row.
pub fn get_group_message_id(c: &mut Cpu, kind: u64, row: u64, mode: u64) -> Res<u64> {
    let mut base: u64 = 0;
    let mut answer: u64 = u64::MAX;
    for index in 0..GROUPS {
        let record = group_record(index);
        if c.lw(record + group::KIND) != kind {
            continue;
        }
        let rows = if mode == 0 {
            c.lw(record + group::COUNT)
        } else if c.lw(record + group::FOLDER) == 0 {
            c.lw(record + group::COUNT)
        } else if call(c, MC_IS_FLAG_SET, &[index])? == 0 {
            1
        } else {
            c.lw(record + group::COUNT)
        };
        let limit = sx((rows as u32).wrapping_add(base as u32));
        if (row as i64) < (limit as i64) {
            let start = c.lw(record + group::START);
            let offset = sx((row as u32).wrapping_sub(base as u32));
            answer = sx((start as u32).wrapping_add(offset as u32));
            break;
        }
        base = limit;
    }
    Ok(answer)
}

/// `MessageCenter_GetListIndex(message)`: the message-center row that shows message `id`: the
/// queued messages newest first, then the FAQ rows. With the folders expanded, the id itself.
pub fn get_list_index(c: &mut Cpu, id: u64) -> Res<u64> {
    if gp_word(c, GP_EXPAND_FOLDERS) != 0 {
        return Ok(id & 0xff);
    }
    let faq_rows = call(c, MC_COUNT_GROUP_MESSAGES, &[4, 0])?;
    let queued = call(c, MC_GET_MESSAGE_COUNT, &[])?;
    let total = sx((faq_rows as u32).wrapping_add(queued as u32));
    let mut row: u64 = 0;
    if (total as i64) <= 0 {
        return Ok(0xff);
    }
    loop {
        let next = inc(row);
        let position = sx((queued as u32).wrapping_sub(next as u32));
        if (position as i64) >= 0 {
            let queued_id = call(c, MC_GET_MESSAGE_ID, &[position])?;
            if queued_id == id {
                return Ok(row & 0xff);
            }
        } else if (sx((position as u32).wrapping_add(faq_rows as u32)) as i64) >= 0 {
            let folded = call(c, MC_GROUP_MESSAGE_ID, &[4, !position, 1])?;
            if folded == id {
                return Ok(row & 0xff);
            }
        }
        row = next;
        if !((row as i64) < (total as i64)) {
            return Ok(0xff);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// MessageCenter: the event-driven posters.

/// The character id of the human rider (rider 0 of the new-player interface `iface`).
pub fn rider_character(c: &mut Cpu, iface: u64) -> Res<u64> {
    let rider = call(c, BE_HUMAN_RIDER, &[iface, 0])?;
    call(c, BE_RIDER_CHARACTER, &[iface, rider])
}

/// `MessageCenter_PickForeshadowMessage(group, skip)`: a random message of the group that is not
/// about character `skip` and not queued yet, or 0x100 when none qualifies (the list is not freed
/// in that case, as before).
pub fn pick_foreshadow_message(c: &mut Cpu, group_ptr: u64, skip: u64) -> Res<u64> {
    let size = sx((rd(c, group_ptr, group::COUNT) as u32) << 2);
    let list = call(c, ALLOC_NAMED, &[size, sx(FORESHADOW_LIST_NAME), 0x100, 0])?;
    let mut index = rd(c, group_ptr, group::START);
    let end = sx((rd(c, group_ptr, group::COUNT) as u32).wrapping_add(index as u32));
    let mut found: u64 = 0;
    let mut slot = list;
    if (index as i64) < (end as i64) {
        let mut sender = sx(message_record(index).wrapping_add(message::SENDER));
        loop {
            let owner = c.lw(sender as u32);
            if call(c, MC_MATCH_CHARACTER, &[owner, skip])? == 0
                && call(c, MC_FIND_MESSAGE, &[index])? == u64::MAX
            {
                c.sw(slot as u32, index);
                found = inc(found);
                slot = sub(slot, 4);
            }
            index = inc(index);
            let count = rd(c, group_ptr, group::COUNT);
            let start = rd(c, group_ptr, group::START);
            let end = sx((count as u32).wrapping_add(start as u32));
            if !((index as i64) < (end as i64)) {
                break;
            }
            sender = sub(sender, MESSAGE_STRIDE);
        }
    }
    if found == 0 {
        return Ok(0x100);
    }
    let random = call(c, RAND, &[])?;
    let pick = sx((list as u32).wrapping_add((remu(random, found) as u32) << 2));
    let picked = c.lw(pick as u32);
    if list != 0 {
        call(c, FREE, &[list])?;
    }
    Ok(picked)
}

/// `MessageCenter_PostForeshadow(peak)`: unless a replay plays or either of the peak's two
/// foreshadow groups (28/29, 30/31, 32/33) is flagged, post a foreshadow message of the pair's
/// second group when the human rider is character 3, 7 or 8 (for peak 0, 1, 2), else the first.
pub fn post_foreshadow(c: &mut Cpu, peak: u64) -> Flow {
    if replay_active(c) {
        return Ok(());
    }
    let iface = be_interface(c, 1)?;
    let character = rider_character(c, iface)?;
    let (first, second, special, group_index) = match peak {
        0 => (0x1c, 0x1d, 3, 28),
        1 => (0x1e, 0x1f, 7, 30),
        2 => (0x20, 0x21, 8, 32),
        _ => return Ok(()),
    };
    if call(c, MC_IS_FLAG_SET, &[first])? != 0 {
        return Ok(());
    }
    if call(c, MC_IS_FLAG_SET, &[second])? != 0 {
        return Ok(());
    }
    let group_index = if character == special {
        group_index + 1
    } else {
        group_index
    };
    let record = sx(group_record(group_index));
    let id = call(c, MC_PICK_FORESHADOW, &[record, character])?;
    if id != 0x100 {
        call(c, MC_POST_MESSAGE, &[id, 0])?;
    }
    Ok(())
}

/// `MessageCenter_SetPeakEventFlag(self, kind, alt)`: for an event mode 6..=11 whose result group
/// is not flagged yet (groups 34, 36, 38, 35, 37, 39), set its pending flag (40, 44, 48, 42, 46, 50;
/// one higher when `alt`). The first argument is not used.
pub fn set_peak_event_flag(c: &mut Cpu, kind: u64, alt: u64) -> Flow {
    if replay_active(c) {
        return Ok(());
    }
    let mode = sx((kind as u32).wrapping_sub(6));
    let mut pending: u64 = 0;
    if mode < 6 {
        let (group_flag, pending_flag) = match mode {
            0 => (0x22, 0x28),
            1 => (0x24, 0x2c),
            2 => (0x26, 0x30),
            3 => (0x23, 0x2a),
            4 => (0x25, 0x2e),
            _ => (0x27, 0x32),
        };
        if call(c, MC_IS_FLAG_SET, &[group_flag])? == 0 {
            pending = pending_flag;
        }
    }
    if pending != 0 {
        let flag = if alt == 0 { pending } else { inc(pending) };
        call(c, MC_SET_FLAG, &[flag, 1])?;
    }
    Ok(())
}

/// `MessageCenter_ProcessPendingPeakFlags()`: turn the pending challenge flags (40..=51) into
/// messages and clear them: per peak the time result (poster A) from 40/41, 44/45, 48/49, then
/// the points result (poster B) from 42/43, 46/47, 50/51; the second flag of a pair is only
/// looked at when the first is clear.
pub fn process_pending_peak_flags(c: &mut Cpu) -> Flow {
    if replay_active(c) {
        return Ok(());
    }
    const ROWS: [(u64, u64, u32, u64); 6] = [
        (0x28, 0x29, MC_POST_PEAK_A, 0),
        (0x2c, 0x2d, MC_POST_PEAK_A, 1),
        (0x30, 0x31, MC_POST_PEAK_A, 2),
        (0x2a, 0x2b, MC_POST_PEAK_B, 0),
        (0x2e, 0x2f, MC_POST_PEAK_B, 1),
        (0x32, 0x33, MC_POST_PEAK_B, 2),
    ];
    for (first, second, poster, peak) in ROWS {
        if call(c, MC_IS_FLAG_SET, &[first])? != 0 {
            call(c, poster, &[peak, 0])?;
            call(c, MC_SET_FLAG, &[first, 0])?;
        } else if call(c, MC_IS_FLAG_SET, &[second])? != 0 {
            call(c, poster, &[peak, 1])?;
            call(c, MC_SET_FLAG, &[second, 0])?;
        }
    }
    Ok(())
}

/// Post the first message of a peak's challenge-result group (`groups[peak]`), or its second one
/// (with the group flagged) when `flag`; nothing when the group is already flagged.
fn challenge_message(c: &mut Cpu, peak: u64, flag: u64, groups: [u64; 3]) -> Flow {
    if replay_active(c) {
        return Ok(());
    }
    let group_index = match peak {
        0 => groups[0],
        1 => groups[1],
        2 => groups[2],
        _ => return Ok(()),
    };
    if call(c, MC_IS_FLAG_SET, &[group_index])? != 0 {
        return Ok(());
    }
    if flag != 0 {
        call(c, MC_SET_FLAG, &[group_index, 1])?;
        let start = c.lw(group_record(group_index) + group::START);
        call(c, MC_POST_MESSAGE, &[inc(start), 0])?;
    } else {
        let start = c.lw(group_record(group_index) + group::START);
        call(c, MC_POST_MESSAGE, &[start, 0])?;
    }
    Ok(())
}

/// `MessageCenter_PostPeakMessageB(peak, flag)`: the points-challenge messages (groups 35, 37, 39).
pub fn post_peak_message_b(c: &mut Cpu, peak: u64, flag: u64) -> Flow {
    challenge_message(c, peak, flag, [35, 37, 39])
}

/// `MessageCenter_PostPeakMessageA(peak, flag)`: the time-challenge messages (groups 34, 36, 38).
pub fn post_peak_message_a(c: &mut Cpu, peak: u64, flag: u64) -> Flow {
    challenge_message(c, peak, flag, [34, 36, 38])
}

/// `MessageCenter_SetPeakForeshadowDone(peak)`: flag both foreshadow groups of a peak (28/29,
/// 30/31, 32/33).
pub fn set_peak_foreshadow_done(c: &mut Cpu, peak: u64) -> Flow {
    if replay_active(c) {
        return Ok(());
    }
    let (first, second) = match peak {
        0 => (0x1c, 0x1d),
        1 => (0x1e, 0x1f),
        2 => (0x20, 0x21),
        _ => return Ok(()),
    };
    call(c, MC_SET_FLAG, &[first, 1])?;
    call(c, MC_SET_FLAG, &[second, 1])?;
    Ok(())
}

/// `MessageCenter_PostPeakUnlockMessage(peak)`: the peak-completed message (252, 253, 254) once,
/// guarded by flags 57, 58, 59. Peak 1 tests flag 58 but sets flag 57 (kept as is).
pub fn post_peak_unlock_message(c: &mut Cpu, peak: u64) -> Flow {
    if replay_active(c) {
        return Ok(());
    }
    let (tested, set, message_id) = match peak {
        0 => (0x39, 0x39, 0xfc),
        1 => (0x3a, 0x39, 0xfd),
        2 => (0x3b, 0x3b, 0xfe),
        _ => return Ok(()),
    };
    if call(c, MC_IS_FLAG_SET, &[tested])? != 0 {
        return Ok(());
    }
    call(c, MC_SET_FLAG, &[set, 1])?;
    call(c, MC_POST_MESSAGE, &[message_id, 0])?;
    Ok(())
}

/// Post `message_id` once, guarded by flag `flag_id`.
fn post_once(c: &mut Cpu, flag_id: u64, message_id: u64) -> Flow {
    if replay_active(c) {
        return Ok(());
    }
    if call(c, MC_IS_FLAG_SET, &[flag_id])? != 0 {
        return Ok(());
    }
    call(c, MC_SET_FLAG, &[flag_id, 1])?;
    call(c, MC_POST_MESSAGE, &[message_id, 0])?;
    Ok(())
}

/// `MessageCenter_PostOnce3C()`: message 255 once (flag 60).
pub fn post_once_3c(c: &mut Cpu) -> Flow {
    post_once(c, 0x3c, 0xff)
}

/// `MessageCenter_PostOnce38()`: message 251 once (flag 56).
pub fn post_once_38(c: &mut Cpu) -> Flow {
    post_once(c, 0x38, 0xfb)
}

/// `MessageCenter_OnBCFinish(mode, location, result)`: hand a back-country race result to poster
/// A (mode 4, time) or B (mode 5, points).
pub fn on_bc_finish(c: &mut Cpu, mode: u64, location: u64, result: u64) -> Flow {
    if replay_active(c) {
        return Ok(());
    }
    if mode == 4 {
        call(c, MC_BC_FINISH_A, &[location, result])?;
    } else if mode == 5 {
        call(c, MC_BC_FINISH_B, &[location, result])?;
    }
    Ok(())
}

/// One back-country location's result messages: its result group, the earlier rival group whose
/// messages are removed, the character with the alternate wording, and the win and loss message
/// ids (normal, alternate).
pub struct ResultSpec {
    pub group: u64,
    pub rival_group: u64,
    pub special: u64,
    pub win: [u64; 2],
    pub lose: [u64; 2],
}

/// The result messages of the time races (poster A) at locations 14, 15 and 16.
pub static TIME_RESULTS: [ResultSpec; 3] = [
    ResultSpec {
        group: 22,
        rival_group: 1,
        special: 3,
        win: [0x74, 0x76],
        lose: [0x73, 0x75],
    },
    ResultSpec {
        group: 23,
        rival_group: 2,
        special: 7,
        win: [0x78, 0x7a],
        lose: [0x77, 0x79],
    },
    ResultSpec {
        group: 24,
        rival_group: 3,
        special: 8,
        win: [0x7c, 0x7e],
        lose: [0x7b, 0x7d],
    },
];

/// The result messages of the points races (poster B) at locations 14, 15 and 16.
pub static POINTS_RESULTS: [ResultSpec; 3] = [
    ResultSpec {
        group: 25,
        rival_group: 4,
        special: 3,
        win: [0x80, 0x82],
        lose: [0x7f, 0x81],
    },
    ResultSpec {
        group: 26,
        rival_group: 5,
        special: 7,
        win: [0x84, 0x86],
        lose: [0x83, 0x85],
    },
    ResultSpec {
        group: 27,
        rival_group: 6,
        special: 8,
        win: [0x88, 0x8a],
        lose: [0x87, 0x89],
    },
];

/// The back-country result poster: for a location 14..=16 whose result group is not flagged,
/// remove the rival's queued messages, flag the group on a win (`flag == 0`) and post the win or
/// loss message of the human rider's character.
fn result_message(c: &mut Cpu, location: u64, flag: u64, specs: &[ResultSpec; 3]) -> Flow {
    if replay_active(c) {
        return Ok(());
    }
    let iface = be_interface(c, 1)?;
    let character = rider_character(c, iface)?;
    let spec = match location {
        14 => &specs[0],
        15 => &specs[1],
        16 => &specs[2],
        _ => return Ok(()),
    };
    if call(c, MC_IS_FLAG_SET, &[spec.group])? != 0 {
        return Ok(());
    }
    call(c, MC_REMOVE_MESSAGES_OF_GROUP, &[spec.rival_group])?;
    call(c, MC_REMOVE_MESSAGES_OF_GROUP, &[spec.group])?;
    let special = character == spec.special;
    let message_id = if flag != 0 {
        spec.lose[special as usize]
    } else {
        call(c, MC_SET_FLAG, &[spec.group, 1])?;
        spec.win[special as usize]
    };
    call(c, MC_POST_MESSAGE, &[message_id, 0])?;
    Ok(())
}

/// `MessageCenter_PostBCFinishMessageA(location, result)`: the time-race result message.
pub fn post_bc_finish_message_a(c: &mut Cpu, location: u64, flag: u64) -> Flow {
    result_message(c, location, flag, &TIME_RESULTS)
}

/// `MessageCenter_PostBCFinishMessageB(location, result)`: the points-race result message.
pub fn post_bc_finish_message_b(c: &mut Cpu, location: u64, flag: u64) -> Flow {
    result_message(c, location, flag, &POINTS_RESULTS)
}

/// `MessageCenter_CheckAggressionMessage(character, level)`: an aggression message about another
/// character when the grudge against it runs high: with the character's group flagged, clear the
/// flag once `level` is below 5; otherwise, when `level` exceeds 15 plus a random 0..=7, post a
/// random message of the group and flag it.
pub fn check_aggression_message(c: &mut Cpu, character: u64, level: u64) -> Flow {
    if replay_active(c) {
        return Ok(());
    }
    let iface = be_interface(c, 1)?;
    if rider_character(c, iface)? == character {
        return Ok(());
    }
    let group_index = call(c, MC_CHARACTER_FLAG_ID, &[character])?;
    let record = sx(group_record(group_index));
    if call(c, MC_IS_FLAG_SET, &[group_index])? != 0 {
        if (level as i64) < 5 {
            call(c, MC_SET_FLAG, &[group_index, 0])?;
        }
        return Ok(());
    }
    let random = call(c, RAND, &[])?;
    let threshold = sx(((random & 7) as u32).wrapping_add(0xf));
    if !((threshold as i64) < (level as i64)) {
        return Ok(());
    }
    let random = call(c, RAND, &[])?;
    let count = rd(c, record, group::COUNT);
    let pick = remu(random, count);
    let start = rd(c, record, group::START);
    call(
        c,
        MC_POST_MESSAGE,
        &[sx((start as u32).wrapping_add(pick as u32)), 0],
    )?;
    call(c, MC_SET_FLAG, &[group_index, 1])?;
    Ok(())
}

/// `MessageCenter_CheckCashMessages(rider, amount)`: for rider 0, post the earnings message of a
/// still-locked peak (peak 1: flag 52, message 247; peak 2: flag 53, message 248) once the money
/// earned plus `amount` reaches the peak's earnings target.
pub fn check_cash_messages(c: &mut Cpu, rider: u64, amount: u64) -> Flow {
    if rider != 0 {
        return Ok(());
    }
    let economy = be_interface(c, 0xb)?;
    let rewards = be_interface(c, 0xd)?;
    let player = be_interface(c, 1)?;
    if call(c, BE_PEAK_LOCKED, &[player, 0, 1])? != 0 {
        let earned = call(c, BE_MONEY_EARNED, &[economy, 0])?;
        let total = sx((earned as u32).wrapping_add(amount as u32));
        let target = call(c, BE_EARNINGS_TARGET, &[rewards, 0])?;
        if !(total < target) && call(c, MC_IS_FLAG_SET, &[0x34])? == 0 {
            call(c, MC_SET_FLAG, &[0x34, 1])?;
            call(c, MC_POST_MESSAGE, &[0xf7, 0])?;
        }
    }
    if call(c, BE_PEAK_LOCKED, &[player, rider, 2])? != 0 {
        let earned = call(c, BE_MONEY_EARNED, &[economy, rider])?;
        let total = sx((earned as u32).wrapping_add(amount as u32));
        let target = call(c, BE_EARNINGS_TARGET, &[rewards, 1])?;
        if !(total < target) && call(c, MC_IS_FLAG_SET, &[0x35])? == 0 {
            call(c, MC_SET_FLAG, &[0x35, 1])?;
            call(c, MC_POST_MESSAGE, &[0xf8, 0])?;
        }
    }
    Ok(())
}

/// `MessageCenter_CheckPeakMessages(player)`: for player 0, post the trophy message of a
/// still-locked peak (peak 1: flag 54, message 249; peak 2: flag 55, message 250) once the human
/// rider owns the needed trophy.
pub fn check_peak_messages(c: &mut Cpu, player: u64) -> Flow {
    if player != 0 {
        return Ok(());
    }
    let rewards = be_interface(c, 0xd)?;
    let new_player = be_interface(c, 1)?;
    let character = rider_character(c, new_player)?;
    if call(c, BE_PEAK_LOCKED, &[new_player, 0, 1])? != 0
        && call(c, BE_TROPHY_OWNED, &[rewards, 0, character, 0, 2])? != 0
        && call(c, MC_IS_FLAG_SET, &[0x36])? == 0
    {
        call(c, MC_SET_FLAG, &[0x36, 1])?;
        call(c, MC_POST_MESSAGE, &[0xf9, 0])?;
    }
    if call(c, BE_PEAK_LOCKED, &[new_player, player, 2])? != 0
        && call(c, BE_TROPHY_OWNED, &[rewards, player, character, 1, 2])? != 0
        && call(c, MC_IS_FLAG_SET, &[0x37])? == 0
    {
        call(c, MC_SET_FLAG, &[0x37, 1])?;
        call(c, MC_POST_MESSAGE, &[0xfa, 0])?;
    }
    Ok(())
}

/// One of the rival challenges `MessageCenter_CheckEventMessages` offers after a race: the
/// message group it flags, the rival index, the locked-check mode (t0), the event and kind asked
/// of `hasPlayedEvent`, the character with the alternate wording and the two message bases.
pub struct Rival {
    pub group: u64,
    pub rival: u64,
    pub mode: u64,
    pub event: u64,
    pub kind: u64,
    pub special: u64,
    pub normal_base: u64,
    pub special_base: u64,
}

/// The "challenge accepted" rivals: groups 1..=3 (mode 1, kind 4), then groups 4..=6 (mode 0, kind 5).
pub static RIVALS: [Rival; 6] = [
    Rival {
        group: 1,
        rival: 0,
        mode: 1,
        event: 0xe,
        kind: 4,
        special: 3,
        normal_base: 0,
        special_base: 3,
    },
    Rival {
        group: 2,
        rival: 1,
        mode: 1,
        event: 0xf,
        kind: 4,
        special: 7,
        normal_base: 6,
        special_base: 9,
    },
    Rival {
        group: 3,
        rival: 2,
        mode: 1,
        event: 0x10,
        kind: 4,
        special: 8,
        normal_base: 0xc,
        special_base: 0xf,
    },
    Rival {
        group: 4,
        rival: 0,
        mode: 0,
        event: 0xe,
        kind: 5,
        special: 3,
        normal_base: 0x12,
        special_base: 0x15,
    },
    Rival {
        group: 5,
        rival: 1,
        mode: 0,
        event: 0xf,
        kind: 5,
        special: 7,
        normal_base: 0x18,
        special_base: 0x1b,
    },
    Rival {
        group: 6,
        rival: 2,
        mode: 0,
        event: 0x10,
        kind: 5,
        special: 8,
        normal_base: 0x1e,
        special_base: 0x21,
    },
];

/// Flag the rival's group and post one of its three messages, when its event is neither locked
/// nor played yet.
fn rival_challenge(c: &mut Cpu, iface: u64, character: u64, rival: &Rival) -> Flow {
    let locked = call(
        c,
        BE_RIVAL_LOCKED,
        &[iface, 0, character, rival.rival, rival.mode],
    )?;
    if locked != 0 {
        return Ok(());
    }
    if call(c, BE_HAS_PLAYED, &[iface, 0, rival.event, rival.kind])? != 0 {
        return Ok(());
    }
    call(c, MC_SET_FLAG, &[rival.group, 1])?;
    let base = if character == rival.special {
        rival.special_base
    } else {
        rival.normal_base
    };
    let random = call(c, RAND, &[])?;
    let message_id = sx((remu(random, 3) as u32).wrapping_add(base as u32));
    call(c, MC_POST_MESSAGE, &[message_id, 0])?;
    Ok(())
}

/// `MessageCenter_CheckEventMessages()`: after a race, for the first unflagged of the groups 1, 2,
/// 3 and (independently) of 4, 5, 6, offer the rival challenge when it is neither locked nor
/// played; silent while a replay plays.
pub fn check_event_messages(c: &mut Cpu) -> Flow {
    if replay_active(c) {
        return Ok(());
    }
    let iface = be_interface(c, 1)?;
    let character = rider_character(c, iface)?;
    for chain in [&RIVALS[0..3], &RIVALS[3..6]] {
        for rival in chain {
            if call(c, MC_IS_FLAG_SET, &[rival.group])? == 0 {
                rival_challenge(c, iface, character, rival)?;
                break;
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Register adapters (authored; not installed: `TYPED` stays empty until the batch qualifies).

// States.
pub fn chat_room_ctor_2_a(c: &mut Cpu) {
    adapt(c, chat_room_ctor_2_a_entry)
}

fn chat_room_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(chat_room_ctor_2(c, this)?))
}

pub fn lobby_menu_ctor_2_a(c: &mut Cpu) {
    adapt(c, lobby_menu_ctor_2_a_entry)
}

fn lobby_menu_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(lobby_menu_ctor_2(c, this)?))
}

pub fn lobby_menu_dtor_a(c: &mut Cpu) {
    adapt(c, lobby_menu_dtor_a_entry)
}

fn lobby_menu_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    lobby_menu_dtor(c, this, flags)?;
    Ok(Out::VOID)
}

pub fn reward_gallery_videos_ctor_2_a(c: &mut Cpu) {
    adapt(c, reward_gallery_videos_ctor_2_a_entry)
}

fn reward_gallery_videos_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(reward_gallery_videos_ctor_2(c, this)?))
}

pub fn reward_gallery_videos_dtor_a(c: &mut Cpu) {
    adapt(c, reward_gallery_videos_dtor_a_entry)
}

fn reward_gallery_videos_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    reward_gallery_videos_dtor(c, this, flags)?;
    Ok(Out::VOID)
}

pub fn reward_gallery_videos_get_item_record_a(c: &mut Cpu) {
    adapt(c, reward_gallery_videos_get_item_record_a_entry)
}

fn reward_gallery_videos_get_item_record_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let index = a.d(1);
    Ok(Out::raw(reward_gallery_videos_get_item_record(
        c, this, index,
    )))
}

pub fn reward_gallery_videos_get_item_price_a(c: &mut Cpu) {
    adapt(c, reward_gallery_videos_get_item_price_a_entry)
}

fn reward_gallery_videos_get_item_price_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let record = a.d(1);
    Ok(Out::raw(reward_gallery_videos_get_item_price(c, record)))
}

pub fn reward_gallery_videos_get_item_field0e_a(c: &mut Cpu) {
    adapt(c, reward_gallery_videos_get_item_field0e_a_entry)
}

fn reward_gallery_videos_get_item_field0e_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let record = a.d(1);
    Ok(Out::raw(reward_gallery_videos_get_item_field0e(c, record)))
}

pub fn reward_gallery_videos_get_item_name_a(c: &mut Cpu) {
    adapt(c, reward_gallery_videos_get_item_name_a_entry)
}

fn reward_gallery_videos_get_item_name_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let record = a.d(1);
    Ok(Out::raw(reward_gallery_videos_get_item_name(c, record)))
}

pub fn request_line_ctor_2_a(c: &mut Cpu) {
    adapt(c, request_line_ctor_2_a_entry)
}

fn request_line_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(request_line_ctor_2(c, this)?))
}

pub fn request_line_dtor_a(c: &mut Cpu) {
    adapt(c, request_line_dtor_a_entry)
}

fn request_line_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    request_line_dtor(c, this, flags, a2, a3)?;
    Ok(Out::VOID)
}

pub fn screen_sel_multi_ctor_2_a(c: &mut Cpu) {
    adapt(c, screen_sel_multi_ctor_2_a_entry)
}

fn screen_sel_multi_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(screen_sel_multi_ctor_2(c, this)?))
}

pub fn screen_sel_multi_dtor_a(c: &mut Cpu) {
    adapt(c, screen_sel_multi_dtor_a_entry)
}

fn screen_sel_multi_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    screen_sel_multi_dtor(c, this, flags, a2, a3)?;
    Ok(Out::VOID)
}

pub fn online_character_select_ctor_2_a(c: &mut Cpu) {
    adapt(c, online_character_select_ctor_2_a_entry)
}

fn online_character_select_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(online_character_select_ctor_2(c, this)?))
}

pub fn online_character_select_dtor_a(c: &mut Cpu) {
    adapt(c, online_character_select_dtor_a_entry)
}

fn online_character_select_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    online_character_select_dtor(c, this, flags, a2, a3)?;
    Ok(Out::VOID)
}

pub fn create_duplicate_ctor_2_a(c: &mut Cpu) {
    adapt(c, create_duplicate_ctor_2_a_entry)
}

fn create_duplicate_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(create_duplicate_ctor_2(c, this)?))
}

pub fn create_duplicate_dtor_a(c: &mut Cpu) {
    adapt(c, create_duplicate_dtor_a_entry)
}

fn create_duplicate_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    create_duplicate_dtor(c, this, flags, a2, a3)?;
    Ok(Out::VOID)
}

pub fn stats_dtor_a(c: &mut Cpu) {
    adapt(c, stats_dtor_a_entry)
}

fn stats_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    stats_dtor(c, this, flags, a2, a3)?;
    Ok(Out::VOID)
}

pub fn read_message_popup_ctor_2_a(c: &mut Cpu) {
    adapt(c, read_message_popup_ctor_2_a_entry)
}

fn read_message_popup_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(read_message_popup_ctor_2(c, this)?))
}

pub fn chat_room_v13_a(c: &mut Cpu) {
    chat_room_v13();
    abi::ret(c);
}

pub fn create_duplicate_v29_a(c: &mut Cpu) {
    c.g[V0][0] = create_duplicate_v29();
    abi::ret(c);
}

pub fn stats_v13_a(c: &mut Cpu) {
    stats_v13();
    abi::ret(c);
}

pub fn read_message_popup_transition_out_a(c: &mut Cpu) {
    c.g[V0][0] = read_message_popup_transition_out();
    abi::ret(c);
}

// MessageCenter.
pub fn update_a(c: &mut Cpu) {
    adapt(c, update_a_entry)
}

fn update_a_entry(c: &mut Cpu, _: &Args) -> Done {
    update(c)?;
    Ok(Out::VOID)
}

pub fn trigger_groups_a(c: &mut Cpu) {
    adapt(c, trigger_groups_a_entry)
}

fn trigger_groups_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let kind = a.d(0);
    trigger_groups(c, kind)?;
    Ok(Out::VOID)
}

pub fn check_event_messages_a(c: &mut Cpu) {
    adapt(c, check_event_messages_a_entry)
}

fn check_event_messages_a_entry(c: &mut Cpu, _: &Args) -> Done {
    check_event_messages(c)?;
    Ok(Out::VOID)
}

pub fn post_foreshadow_a(c: &mut Cpu) {
    adapt(c, post_foreshadow_a_entry)
}

fn post_foreshadow_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let peak = a.d(0);
    post_foreshadow(c, peak)?;
    Ok(Out::VOID)
}

pub fn set_peak_event_flag_a(c: &mut Cpu) {
    adapt(c, set_peak_event_flag_a_entry)
}

fn set_peak_event_flag_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let kind = a.d(1);
    let alt = a.d(2);
    set_peak_event_flag(c, kind, alt)?;
    Ok(Out::VOID)
}

pub fn process_pending_peak_flags_a(c: &mut Cpu) {
    adapt(c, process_pending_peak_flags_a_entry)
}

fn process_pending_peak_flags_a_entry(c: &mut Cpu, _: &Args) -> Done {
    process_pending_peak_flags(c)?;
    Ok(Out::VOID)
}

pub fn post_peak_message_b_a(c: &mut Cpu) {
    adapt(c, post_peak_message_b_a_entry)
}

fn post_peak_message_b_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let peak = a.d(0);
    let flag = a.d(1);
    post_peak_message_b(c, peak, flag)?;
    Ok(Out::VOID)
}

pub fn post_peak_message_a_a(c: &mut Cpu) {
    adapt(c, post_peak_message_a_a_entry)
}

fn post_peak_message_a_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let peak = a.d(0);
    let flag = a.d(1);
    post_peak_message_a(c, peak, flag)?;
    Ok(Out::VOID)
}

pub fn set_peak_foreshadow_done_a(c: &mut Cpu) {
    adapt(c, set_peak_foreshadow_done_a_entry)
}

fn set_peak_foreshadow_done_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let peak = a.d(0);
    set_peak_foreshadow_done(c, peak)?;
    Ok(Out::VOID)
}

pub fn post_peak_unlock_message_a(c: &mut Cpu) {
    adapt(c, post_peak_unlock_message_a_entry)
}

fn post_peak_unlock_message_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let peak = a.d(0);
    post_peak_unlock_message(c, peak)?;
    Ok(Out::VOID)
}

pub fn post_once_3c_a(c: &mut Cpu) {
    adapt(c, post_once_3c_a_entry)
}

fn post_once_3c_a_entry(c: &mut Cpu, _: &Args) -> Done {
    post_once_3c(c)?;
    Ok(Out::VOID)
}

pub fn post_once_38_a(c: &mut Cpu) {
    adapt(c, post_once_38_a_entry)
}

fn post_once_38_a_entry(c: &mut Cpu, _: &Args) -> Done {
    post_once_38(c)?;
    Ok(Out::VOID)
}

pub fn on_bc_finish_a(c: &mut Cpu) {
    adapt(c, on_bc_finish_a_entry)
}

fn on_bc_finish_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let mode = a.d(0);
    let location = a.d(1);
    let result = a.d(2);
    on_bc_finish(c, mode, location, result)?;
    Ok(Out::VOID)
}

pub fn post_bc_finish_message_a_a(c: &mut Cpu) {
    adapt(c, post_bc_finish_message_a_a_entry)
}

fn post_bc_finish_message_a_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let location = a.d(0);
    let flag = a.d(1);
    post_bc_finish_message_a(c, location, flag)?;
    Ok(Out::VOID)
}

pub fn post_bc_finish_message_b_a(c: &mut Cpu) {
    adapt(c, post_bc_finish_message_b_a_entry)
}

fn post_bc_finish_message_b_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let location = a.d(0);
    let flag = a.d(1);
    post_bc_finish_message_b(c, location, flag)?;
    Ok(Out::VOID)
}

pub fn check_aggression_message_a(c: &mut Cpu) {
    adapt(c, check_aggression_message_a_entry)
}

fn check_aggression_message_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let character = a.d(0);
    let level = a.d(1);
    check_aggression_message(c, character, level)?;
    Ok(Out::VOID)
}

pub fn pick_foreshadow_message_a(c: &mut Cpu) {
    adapt(c, pick_foreshadow_message_a_entry)
}

fn pick_foreshadow_message_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let group_ptr = a.d(0);
    let skip = a.d(1);
    Ok(Out::raw(pick_foreshadow_message(c, group_ptr, skip)?))
}

pub fn count_group_messages_a(c: &mut Cpu) {
    adapt(c, count_group_messages_a_entry)
}

fn count_group_messages_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let kind = a.d(0);
    let all = a.d(1);
    Ok(Out::raw(count_group_messages(c, kind, all)?))
}

pub fn get_group_message_id_a(c: &mut Cpu) {
    adapt(c, get_group_message_id_a_entry)
}

fn get_group_message_id_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let kind = a.d(0);
    let row = a.d(1);
    let mode = a.d(2);
    Ok(Out::raw(get_group_message_id(c, kind, row, mode)?))
}

pub fn get_sender_name_hash_a(c: &mut Cpu) {
    adapt(c, get_sender_name_hash_a_entry)
}

fn get_sender_name_hash_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let kind = a.d(0);
    Ok(Out::raw(get_sender_name_hash(c, kind)?))
}

pub fn post_message_a(c: &mut Cpu) {
    adapt(c, post_message_a_entry)
}

fn post_message_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let id = a.d(0);
    let flag = a.d(1);
    post_message(c, id, flag)?;
    Ok(Out::VOID)
}

pub fn pick_variant_a(c: &mut Cpu) {
    adapt(c, pick_variant_a_entry)
}

fn pick_variant_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let id = a.d(0);
    Ok(Out::raw(pick_variant(c, id)?))
}

pub fn remove_message_a(c: &mut Cpu) {
    adapt(c, remove_message_a_entry)
}

fn remove_message_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let index = a.d(0);
    remove_message(c, index)?;
    Ok(Out::VOID)
}

pub fn remove_message_by_id_a(c: &mut Cpu) {
    adapt(c, remove_message_by_id_a_entry)
}

fn remove_message_by_id_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let id = a.d(0);
    remove_message_by_id(c, id)?;
    Ok(Out::VOID)
}

pub fn remove_messages_of_group_a(c: &mut Cpu) {
    adapt(c, remove_messages_of_group_a_entry)
}

fn remove_messages_of_group_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let group_index = a.d(0);
    remove_messages_of_group(c, group_index)?;
    Ok(Out::VOID)
}

pub fn find_message_a(c: &mut Cpu) {
    adapt(c, find_message_a_entry)
}

fn find_message_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let id = a.d(0);
    Ok(Out::raw(find_message(c, id)?))
}

pub fn get_message_count_a(c: &mut Cpu) {
    adapt(c, get_message_count_a_entry)
}

fn get_message_count_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(get_message_count(c)?))
}

pub fn get_unread_count_a(c: &mut Cpu) {
    adapt(c, get_unread_count_a_entry)
}

fn get_unread_count_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(get_unread_count(c)?))
}

pub fn get_first_unread_a(c: &mut Cpu) {
    adapt(c, get_first_unread_a_entry)
}

fn get_first_unread_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let out = a.d(0);
    Ok(Out::raw(get_first_unread(c, out)?))
}

pub fn get_entry_a(c: &mut Cpu) {
    adapt(c, get_entry_a_entry)
}

fn get_entry_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let index = a.d(0);
    Ok(Out::raw(get_entry(c, index)?))
}

pub fn get_message_id_a(c: &mut Cpu) {
    adapt(c, get_message_id_a_entry)
}

fn get_message_id_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let index = a.d(0);
    Ok(Out::raw(get_message_id(c, index)?))
}

pub fn get_message_variant_a(c: &mut Cpu) {
    adapt(c, get_message_variant_a_entry)
}

fn get_message_variant_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let index = a.d(0);
    Ok(Out::raw(get_message_variant(c, index)?))
}

pub fn get_list_index_a(c: &mut Cpu) {
    adapt(c, get_list_index_a_entry)
}

fn get_list_index_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let id = a.d(0);
    Ok(Out::raw(get_list_index(c, id)?))
}

pub fn check_cash_messages_a(c: &mut Cpu) {
    adapt(c, check_cash_messages_a_entry)
}

fn check_cash_messages_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let rider = a.d(0);
    let amount = a.d(1);
    check_cash_messages(c, rider, amount)?;
    Ok(Out::VOID)
}

pub fn check_peak_messages_a(c: &mut Cpu) {
    adapt(c, check_peak_messages_a_entry)
}

fn check_peak_messages_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let player = a.d(0);
    check_peak_messages(c, player)?;
    Ok(Out::VOID)
}

pub fn get_inbox_a(c: &mut Cpu) {
    adapt(c, get_inbox_a_entry)
}

fn get_inbox_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(get_inbox(c)?))
}

pub fn is_flag_set_a(c: &mut Cpu) {
    adapt(c, is_flag_set_a_entry)
}

fn is_flag_set_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let group = a.d(0);
    Ok(Out::raw(is_flag_set(c, group)?))
}

pub fn set_flag_a(c: &mut Cpu) {
    adapt(c, set_flag_a_entry)
}

fn set_flag_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let group = a.d(0);
    let enabled = a.d(1);
    set_flag(c, group, enabled)?;
    Ok(Out::VOID)
}

pub fn reset_new_player_flag_a(c: &mut Cpu) {
    adapt(c, reset_new_player_flag_a_entry)
}

fn reset_new_player_flag_a_entry(c: &mut Cpu, _: &Args) -> Done {
    reset_new_player_flag(c)?;
    Ok(Out::VOID)
}

pub fn is_new_player_flag_clear_a(c: &mut Cpu) {
    adapt(c, is_new_player_flag_clear_a_entry)
}

fn is_new_player_flag_clear_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(is_new_player_flag_clear(c)?))
}

pub fn init_group_table_a(c: &mut Cpu) {
    adapt(c, init_group_table_a_entry)
}

fn init_group_table_a_entry(c: &mut Cpu, _: &Args) -> Done {
    init_group_table(c);
    Ok(Out::VOID)
}

pub fn empty_trigger_a(c: &mut Cpu) {
    empty_trigger();
    abi::ret(c);
}

pub fn match_character_a(c: &mut Cpu) {
    let x = abi::arg64(c, 0);
    let y = abi::arg64(c, 1);
    c.g[V0][0] = match_character(x, y);
    abi::ret(c);
}

pub fn character_flag_id_a(c: &mut Cpu) {
    let character = abi::arg64(c, 0);
    c.g[V0][0] = character_flag_id(character);
    abi::ret(c);
}

pub fn is_message_of_type_a(c: &mut Cpu) {
    adapt(c, is_message_of_type_a_entry)
}

fn is_message_of_type_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let category = a.d(0);
    let message_index = a.d(1);
    Ok(Out::raw(is_message_of_type(c, category, message_index)))
}

pub fn get_index_in_type_a(c: &mut Cpu) {
    adapt(c, get_index_in_type_a_entry)
}

fn get_index_in_type_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let message_index = a.d(0);
    Ok(Out::raw(get_index_in_type(c, message_index)))
}

pub fn get_next_in_group_a(c: &mut Cpu) {
    adapt(c, get_next_in_group_a_entry)
}

fn get_next_in_group_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let message_index = a.d(0);
    Ok(Out::raw(get_next_in_group(c, message_index)))
}

/// This unit's replacements: none yet. The orchestrator installs a candidate only after its
/// boundary test, its argument audit and the runtime gate pass.
/// MessageCenter_Update called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_update_a(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001e1458;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(update_a)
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

        if update(c).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MessageCenter_CheckCashMessages called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_check_cash_messages_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001e3760;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(check_cash_messages_a)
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
        let rider = ssx3_ee_rt::cpu::sx(x0);
        let amount = ssx3_ee_rt::cpu::sx(x1);
        if check_cash_messages(c, rider, amount).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x001d_f580, chat_room_ctor_2_a, "cFEStateChatRoom_ctor_2"),
    (0x001d_f5c0, chat_room_v13_a, "cFEStateChatRoom_v13"),
    (0x001d_f780, lobby_menu_ctor_2_a, "cFEStateLobbyMenu_ctor_2"),
    (0x001d_f7c8, lobby_menu_dtor_a, "cFEStateLobbyMenu_dtor"),
    (
        0x001d_fd60,
        reward_gallery_videos_ctor_2_a,
        "cFEStateRewardGalleryVideos_ctor_2",
    ),
    (
        0x001d_fd98,
        reward_gallery_videos_dtor_a,
        "cFEStateRewardGalleryVideos_dtor",
    ),
    (
        0x001d_fdf8,
        reward_gallery_videos_get_item_record_a,
        "cFEStateRewardGalleryVideos_GetItemRecord",
    ),
    (
        0x001d_fe08,
        reward_gallery_videos_get_item_price_a,
        "cFEStateRewardGalleryVideos_GetItemPrice",
    ),
    (
        0x001d_fe20,
        reward_gallery_videos_get_item_field0e_a,
        "cFEStateRewardGalleryVideos_GetItemField0E",
    ),
    (
        0x001d_fe28,
        reward_gallery_videos_get_item_name_a,
        "cFEStateRewardGalleryVideos_GetItemName",
    ),
    (
        0x001e_0578,
        request_line_ctor_2_a,
        "cFEStateRequestLine_ctor_2",
    ),
    (0x001e_05b0, request_line_dtor_a, "cFEStateRequestLine_dtor"),
    (
        0x001e_07c0,
        screen_sel_multi_ctor_2_a,
        "FEScreenSelMulti_ctor_2",
    ),
    (
        0x001e_07f8,
        screen_sel_multi_dtor_a,
        "FEScreenSelMulti_dtor",
    ),
    (
        0x001e_0ac0,
        online_character_select_ctor_2_a,
        "cFEStateOnlineCharacterSelect_ctor_2",
    ),
    (
        0x001e_0b00,
        online_character_select_dtor_a,
        "cFEStateOnlineCharacterSelect_dtor",
    ),
    (
        0x001e_0dd8,
        create_duplicate_ctor_2_a,
        "cFEStateCreateDuplicate_ctor_2",
    ),
    (
        0x001e_0e18,
        create_duplicate_dtor_a,
        "cFEStateCreateDuplicate_dtor",
    ),
    (
        0x001e_0e40,
        create_duplicate_v29_a,
        "cFEStateCreateDuplicate_v29",
    ),
    (0x001e_0e98, stats_dtor_a, "cFEStateStats_dtor"),
    (0x001e_0ec0, stats_v13_a, "cFEStateStats_v13"),
    (
        0x001e_0ff0,
        read_message_popup_ctor_2_a,
        "cFEStateReadMessagePopup_ctor_2",
    ),
    (
        0x001e_1040,
        read_message_popup_transition_out_a,
        "cFEStateReadMessagePopup_TransitionOut",
    ),
    (
        0x001e_12f0,
        init_group_table_a,
        "MessageCenter_InitGroupTable",
    ),
    (0x001e_1458, update_a, "MessageCenter_Update"),
    (0x001e_14c0, trigger_groups_a, "MessageCenter_TriggerGroups"),
    (0x001e_1548, empty_trigger_a, "MessageCenter_EmptyTrigger"),
    (
        0x001e_1550,
        check_event_messages_a,
        "MessageCenter_CheckEventMessages",
    ),
    (
        0x001e_1a30,
        match_character_a,
        "MessageCenter_MatchCharacter",
    ),
    (
        0x001e_1ad0,
        pick_foreshadow_message_a,
        "MessageCenter_PickForeshadowMessage",
    ),
    (
        0x001e_1c10,
        post_foreshadow_a,
        "MessageCenter_PostForeshadow",
    ),
    (
        0x001e_1dd0,
        set_peak_event_flag_a,
        "MessageCenter_SetPeakEventFlag",
    ),
    (
        0x001e_1eb8,
        process_pending_peak_flags_a,
        "MessageCenter_ProcessPendingPeakFlags",
    ),
    (
        0x001e_20d0,
        post_peak_message_b_a,
        "MessageCenter_PostPeakMessageB",
    ),
    (
        0x001e_2220,
        post_peak_message_a_a,
        "MessageCenter_PostPeakMessageA",
    ),
    (
        0x001e_2370,
        set_peak_foreshadow_done_a,
        "MessageCenter_SetPeakForeshadowDone",
    ),
    (
        0x001e_2428,
        post_peak_unlock_message_a,
        "MessageCenter_PostPeakUnlockMessage",
    ),
    (0x001e_2518, post_once_3c_a, "MessageCenter_PostOnce3C"),
    (0x001e_2578, post_once_38_a, "MessageCenter_PostOnce38"),
    (0x001e_25d8, on_bc_finish_a, "MessageCenter_OnBCFinish"),
    (
        0x001e_2648,
        post_bc_finish_message_a_a,
        "MessageCenter_PostBCFinishMessageA",
    ),
    (
        0x001e_2828,
        post_bc_finish_message_b_a,
        "MessageCenter_PostBCFinishMessageB",
    ),
    (
        0x001e_2a08,
        check_aggression_message_a,
        "MessageCenter_CheckAggressionMessage",
    ),
    (
        0x001e_2b38,
        character_flag_id_a,
        "MessageCenter_GetCharacterFlagId",
    ),
    (
        0x001e_2bb8,
        count_group_messages_a,
        "MessageCenter_CountGroupMessages",
    ),
    (
        0x001e_2c80,
        get_group_message_id_a,
        "MessageCenter_GetGroupMessageId",
    ),
    (
        0x001e_2d58,
        is_message_of_type_a,
        "MessageCenter_IsMessageOfType",
    ),
    (
        0x001e_2dc0,
        get_index_in_type_a,
        "MessageCenter_GetIndexInType",
    ),
    (
        0x001e_2ea0,
        get_sender_name_hash_a,
        "MessageCenter_GetSenderNameHash",
    ),
    (0x001e_2fe0, post_message_a, "MessageCenter_PostMessage"),
    (0x001e_3100, pick_variant_a, "MessageCenter_PickVariant"),
    (0x001e_31b8, remove_message_a, "MessageCenter_RemoveMessage"),
    (
        0x001e_3268,
        remove_message_by_id_a,
        "MessageCenter_RemoveMessageById",
    ),
    (
        0x001e_32c8,
        remove_messages_of_group_a,
        "MessageCenter_RemoveMessagesOfGroup",
    ),
    (0x001e_3388, find_message_a, "MessageCenter_FindMessage"),
    (
        0x001e_33e8,
        get_message_count_a,
        "MessageCenter_GetMessageCount",
    ),
    (
        0x001e_3408,
        get_unread_count_a,
        "MessageCenter_GetUnreadCount",
    ),
    (
        0x001e_3460,
        get_first_unread_a,
        "MessageCenter_GetFirstUnread",
    ),
    (
        0x001e_34d8,
        get_next_in_group_a,
        "MessageCenter_GetNextInGroup",
    ),
    (
        0x001e_3510,
        reset_new_player_flag_a,
        "MessageCenter_ResetNewPlayerFlag",
    ),
    (
        0x001e_3570,
        is_new_player_flag_clear_a,
        "MessageCenter_IsNewPlayerFlagClear",
    ),
    (0x001e_35f0, get_entry_a, "MessageCenter_GetEntry"),
    (0x001e_3620, get_message_id_a, "MessageCenter_GetMessageId"),
    (
        0x001e_3650,
        get_message_variant_a,
        "MessageCenter_GetMessageVariant",
    ),
    (0x001e_3680, get_list_index_a, "MessageCenter_GetListIndex"),
    (
        0x001e_3760,
        check_cash_messages_a,
        "MessageCenter_CheckCashMessages",
    ),
    (
        0x001e_38b8,
        check_peak_messages_a,
        "MessageCenter_CheckPeakMessages",
    ),
    (0x001e_39f8, get_inbox_a, "MessageCenter_GetInbox"),
    (0x001e_3a30, is_flag_set_a, "MessageCenter_IsFlagSet"),
    (0x001e_3a78, set_flag_a, "MessageCenter_SetFlag"),
];

/// Authored adapters, installed by tests only (address, adapter, name).
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &str)] = &[
    (0x001d_f580, chat_room_ctor_2_a, "cFEStateChatRoom_ctor_2"),
    (0x001d_f5c0, chat_room_v13_a, "cFEStateChatRoom_v13"),
    (0x001d_f780, lobby_menu_ctor_2_a, "cFEStateLobbyMenu_ctor_2"),
    (0x001d_f7c8, lobby_menu_dtor_a, "cFEStateLobbyMenu_dtor"),
    (
        0x001d_fd60,
        reward_gallery_videos_ctor_2_a,
        "cFEStateRewardGalleryVideos_ctor_2",
    ),
    (
        0x001d_fd98,
        reward_gallery_videos_dtor_a,
        "cFEStateRewardGalleryVideos_dtor",
    ),
    (
        0x001d_fdf8,
        reward_gallery_videos_get_item_record_a,
        "cFEStateRewardGalleryVideos_GetItemRecord",
    ),
    (
        0x001d_fe08,
        reward_gallery_videos_get_item_price_a,
        "cFEStateRewardGalleryVideos_GetItemPrice",
    ),
    (
        0x001d_fe20,
        reward_gallery_videos_get_item_field0e_a,
        "cFEStateRewardGalleryVideos_GetItemField0E",
    ),
    (
        0x001d_fe28,
        reward_gallery_videos_get_item_name_a,
        "cFEStateRewardGalleryVideos_GetItemName",
    ),
    (
        0x001e_0578,
        request_line_ctor_2_a,
        "cFEStateRequestLine_ctor_2",
    ),
    (0x001e_05b0, request_line_dtor_a, "cFEStateRequestLine_dtor"),
    (
        0x001e_07c0,
        screen_sel_multi_ctor_2_a,
        "FEScreenSelMulti_ctor_2",
    ),
    (
        0x001e_07f8,
        screen_sel_multi_dtor_a,
        "FEScreenSelMulti_dtor",
    ),
    (
        0x001e_0ac0,
        online_character_select_ctor_2_a,
        "cFEStateOnlineCharacterSelect_ctor_2",
    ),
    (
        0x001e_0b00,
        online_character_select_dtor_a,
        "cFEStateOnlineCharacterSelect_dtor",
    ),
    (
        0x001e_0dd8,
        create_duplicate_ctor_2_a,
        "cFEStateCreateDuplicate_ctor_2",
    ),
    (
        0x001e_0e18,
        create_duplicate_dtor_a,
        "cFEStateCreateDuplicate_dtor",
    ),
    (
        0x001e_0e40,
        create_duplicate_v29_a,
        "cFEStateCreateDuplicate_v29",
    ),
    (0x001e_0e98, stats_dtor_a, "cFEStateStats_dtor"),
    (0x001e_0ec0, stats_v13_a, "cFEStateStats_v13"),
    (
        0x001e_0ff0,
        read_message_popup_ctor_2_a,
        "cFEStateReadMessagePopup_ctor_2",
    ),
    (
        0x001e_1040,
        read_message_popup_transition_out_a,
        "cFEStateReadMessagePopup_TransitionOut",
    ),
    (
        0x001e_12f0,
        init_group_table_a,
        "MessageCenter_InitGroupTable",
    ),
    (0x001e_1458, update_a, "MessageCenter_Update"),
    (0x001e_14c0, trigger_groups_a, "MessageCenter_TriggerGroups"),
    (0x001e_1548, empty_trigger_a, "MessageCenter_EmptyTrigger"),
    (
        0x001e_1550,
        check_event_messages_a,
        "MessageCenter_CheckEventMessages",
    ),
    (
        0x001e_1a30,
        match_character_a,
        "MessageCenter_MatchCharacter",
    ),
    (
        0x001e_1ad0,
        pick_foreshadow_message_a,
        "MessageCenter_PickForeshadowMessage",
    ),
    (
        0x001e_1c10,
        post_foreshadow_a,
        "MessageCenter_PostForeshadow",
    ),
    (
        0x001e_1dd0,
        set_peak_event_flag_a,
        "MessageCenter_SetPeakEventFlag",
    ),
    (
        0x001e_1eb8,
        process_pending_peak_flags_a,
        "MessageCenter_ProcessPendingPeakFlags",
    ),
    (
        0x001e_20d0,
        post_peak_message_b_a,
        "MessageCenter_PostPeakMessageB",
    ),
    (
        0x001e_2220,
        post_peak_message_a_a,
        "MessageCenter_PostPeakMessageA",
    ),
    (
        0x001e_2370,
        set_peak_foreshadow_done_a,
        "MessageCenter_SetPeakForeshadowDone",
    ),
    (
        0x001e_2428,
        post_peak_unlock_message_a,
        "MessageCenter_PostPeakUnlockMessage",
    ),
    (0x001e_2518, post_once_3c_a, "MessageCenter_PostOnce3C"),
    (0x001e_2578, post_once_38_a, "MessageCenter_PostOnce38"),
    (0x001e_25d8, on_bc_finish_a, "MessageCenter_OnBCFinish"),
    (
        0x001e_2648,
        post_bc_finish_message_a_a,
        "MessageCenter_PostBCFinishMessageA",
    ),
    (
        0x001e_2828,
        post_bc_finish_message_b_a,
        "MessageCenter_PostBCFinishMessageB",
    ),
    (
        0x001e_2a08,
        check_aggression_message_a,
        "MessageCenter_CheckAggressionMessage",
    ),
    (
        0x001e_2b38,
        character_flag_id_a,
        "MessageCenter_GetCharacterFlagId",
    ),
    (
        0x001e_2bb8,
        count_group_messages_a,
        "MessageCenter_CountGroupMessages",
    ),
    (
        0x001e_2c80,
        get_group_message_id_a,
        "MessageCenter_GetGroupMessageId",
    ),
    (
        0x001e_2d58,
        is_message_of_type_a,
        "MessageCenter_IsMessageOfType",
    ),
    (
        0x001e_2dc0,
        get_index_in_type_a,
        "MessageCenter_GetIndexInType",
    ),
    (
        0x001e_2ea0,
        get_sender_name_hash_a,
        "MessageCenter_GetSenderNameHash",
    ),
    (0x001e_2fe0, post_message_a, "MessageCenter_PostMessage"),
    (0x001e_3100, pick_variant_a, "MessageCenter_PickVariant"),
    (0x001e_31b8, remove_message_a, "MessageCenter_RemoveMessage"),
    (
        0x001e_3268,
        remove_message_by_id_a,
        "MessageCenter_RemoveMessageById",
    ),
    (
        0x001e_32c8,
        remove_messages_of_group_a,
        "MessageCenter_RemoveMessagesOfGroup",
    ),
    (0x001e_3388, find_message_a, "MessageCenter_FindMessage"),
    (
        0x001e_33e8,
        get_message_count_a,
        "MessageCenter_GetMessageCount",
    ),
    (
        0x001e_3408,
        get_unread_count_a,
        "MessageCenter_GetUnreadCount",
    ),
    (
        0x001e_3460,
        get_first_unread_a,
        "MessageCenter_GetFirstUnread",
    ),
    (
        0x001e_34d8,
        get_next_in_group_a,
        "MessageCenter_GetNextInGroup",
    ),
    (
        0x001e_3510,
        reset_new_player_flag_a,
        "MessageCenter_ResetNewPlayerFlag",
    ),
    (
        0x001e_3570,
        is_new_player_flag_clear_a,
        "MessageCenter_IsNewPlayerFlagClear",
    ),
    (0x001e_35f0, get_entry_a, "MessageCenter_GetEntry"),
    (0x001e_3620, get_message_id_a, "MessageCenter_GetMessageId"),
    (
        0x001e_3650,
        get_message_variant_a,
        "MessageCenter_GetMessageVariant",
    ),
    (0x001e_3680, get_list_index_a, "MessageCenter_GetListIndex"),
    (
        0x001e_3760,
        check_cash_messages_a,
        "MessageCenter_CheckCashMessages",
    ),
    (
        0x001e_38b8,
        check_peak_messages_a,
        "MessageCenter_CheckPeakMessages",
    ),
    (0x001e_39f8, get_inbox_a, "MessageCenter_GetInbox"),
    (0x001e_3a30, is_flag_set_a, "MessageCenter_IsFlagSet"),
    (0x001e_3a78, set_flag_a, "MessageCenter_SetFlag"),
];

// ---------------------------------------------------------------------------------------------
// Boundary tests: every candidate against its generated twin (the old body), with the callees
// faked at their override slots (a gated fake per callee) and vtable targets answered by the
// `miss` hook. Fixture ranges: 0x012c0000..0x012cf000 (control words, a state object, sixteen
// objects, the inbox, list buffers, the application/game/replay/UI/HUD chain, flag words);
// gate word 0x012cf000, magic 0x4e313604. The static group table (0x441630) and message table
// (0x4c6c08) are filled by the fixture: the group counts and starts as the game builds them
// (sometimes perturbed), every message in the group that covers it.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, GAME_GP, Rng, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T1, T2, T3};
    use ssx3_game_base::replay::adopt_replay;

    const GATE: u32 = 0x012c_f000;
    const MAGIC: u32 = 0x4e31_3604;
    const AREA: u32 = 0x012c_0000;
    const SEED: u32 = AREA + 0x10;
    const CALL_COUNT: u32 = AREA + 0x14;
    const UNWIND_AT: u32 = AREA + 0x18;
    const RESULT: u32 = AREA + 0x20;
    const FLAGS: u32 = AREA + 0x30; // two words: the message flags of the human rider (bit set = flag set)
    const THIS: u32 = AREA + 0x1000; // a state object (0x1000 bytes)
    const OBJECTS: u32 = AREA + 0x2000; // sixteen objects of 0x400 bytes
    const INBOX: u32 = AREA + 0x6000; // 0x400 bytes
    const LISTS: u32 = AREA + 0x6400; // eight list buffers of 0x100 bytes
    const APP: u32 = AREA + 0x7000;
    const GAME: u32 = AREA + 0x7100;
    const REPLAY: u32 = AREA + 0xa000;
    const UI: u32 = AREA + 0x7300;
    const HUD: u32 = AREA + 0x7400;
    const HUD_VTABLE: u32 = AREA + 0x7500;
    const CLOCK: u32 = AREA + 0x7600;
    const OUT: u32 = AREA + 0x7700;
    const IFACES: u32 = AREA + 0x7800;
    const CUSTOM_GROUP: u32 = AREA + 0x7900; // a group record the test chooses
    const JOURNAL: u32 = AREA + 0x8000; // fifth arguments of the calls that take one
    const MAX_CALLS: u32 = 1500;
    const FAKE_BASE: u32 = fakes::FAKE;

    const CHARS: [u64; 16] = [
        0,
        1,
        2,
        3,
        3,
        4,
        5,
        6,
        7,
        7,
        8,
        8,
        9,
        10,
        0x1_0000_0003,
        u64::MAX,
    ];
    const IDS: [u64; 10] = [0, 1, 2, 5, 17, 100, 255, 256, 0x1_0000_0005, u64::MAX];

    fn obj(k: u32) -> u32 {
        OBJECTS + 0x400 * (k % 16)
    }

    fn global(offset: i32) -> u32 {
        (GAME_GP as i32 + offset) as u32
    }

    /// An independent pseudo-random digit `< n` for choice `k` of fixture `seed`.
    fn digit(seed: u32, k: u32, n: usize) -> usize {
        (fakes::mix((seed as u64) << 8 | k as u64) % n as u64) as usize
    }

    fn sel<T: Copy>(seed: u32, k: u32, list: &[T]) -> T {
        list[digit(seed, k, list.len())]
    }

    /// A pointer register: mostly canonical, sometimes with noncanonical upper words.
    fn wide(address: u32, seed: u32, k: u32) -> u64 {
        match digit(seed, k, 4) {
            0 | 1 => sx(address),
            2 => 0x1234_5678_0000_0000 | address as u64,
            _ => 0xffff_ffff_0000_0000 | address as u64,
        }
    }

    fn pick(h: u64, pool: &[u64]) -> u64 {
        pool[(h >> 20) as usize % pool.len()]
    }

    /// The fake string hash (of the address of a constant string).
    fn hash_of(address: u32) -> u64 {
        sx((fakes::mix(address as u64 ^ 0x5bd1_e995) as u32) | 0x100)
    }

    fn flag_set(c: &mut Cpu, group: u64) -> bool {
        let word = c.bus.read32(FLAGS + 4 * ((group as u32 >> 5) & 1));
        word & (1 << (group as u32 & 31)) != 0
    }

    fn answer(c: &mut Cpu, target: u32, h: u64, regs: [u64; 6]) -> u64 {
        let [a0, a1, a2, a3, t0, _] = regs;
        let seed = c.bus.read32(SEED);
        // State-keyed answers (a flag or a rival answers the same whenever it is asked), keyed
        // only on the registers the callee takes (never on a stale one: `isPeakLocked1(iface,
        // rider, peak)` has no fourth argument, so `a3` there is whatever the caller left).
        let key = |taken: u64| fakes::mix((seed as u64) << 40 ^ (target as u64) << 8 ^ taken);
        let keyed = match target {
            BE_PEAK_LOCKED => key(a1 ^ a2 << 3),
            BE_RIVAL_LOCKED => key(a2 ^ a3 << 11 ^ t0 << 17),
            BE_HAS_PLAYED => key(a2 ^ a3 << 11),
            BE_TROPHY_OWNED => key(a1 ^ a2 << 3 ^ a3 << 11 ^ t0 << 17),
            _ => 0,
        };
        match target {
            BE_GET => sx(obj((h >> 40) as u32)),
            BE_INTERFACE => sx(IFACES + 0x10 * (a1 as u32 & 0xf)),
            BE_RIDER_MESSAGES | MC_GET_INBOX => wide(INBOX, seed, (h >> 50) as u32),
            BE_GET_FLAG => {
                if flag_set(c, a2) {
                    pick(h, &[1, 5, 0x1_0000_0000, u64::MAX])
                } else {
                    0
                }
            }
            MC_IS_FLAG_SET => {
                if flag_set(c, a0) {
                    pick(h, &[1, 1, 0x1_0000_0000])
                } else {
                    0
                }
            }
            BE_HUMAN_RIDER => pick(h, &[0, 1, 2, 0x1_0000_0000]),
            BE_RIDER_CHARACTER => CHARS[(fakes::mix((seed as u64) << 4 | 1) % 16) as usize],
            BE_RIVAL_LOCKED | BE_HAS_PLAYED | BE_PEAK_LOCKED | BE_TROPHY_OWNED => {
                if (keyed >> 20) % 10 < 3 {
                    pick(h, &[1, 0x1_0000_0000])
                } else {
                    0
                }
            }
            BE_GET_HELP_DONE => pick(h, &[0, 0, 1, 0x1_0000_0000]),
            BE_MONEY_EARNED => pick(h, &[0, 10, 500, 0x7fff_ffff, 0xffff_ffff_8000_0000, 600]),
            BE_EARNINGS_TARGET => pick(
                h,
                &[0, 1, 100, 600, 0x7fff_ffff, u64::MAX, 0xffff_ffff_8000_0000],
            ),
            MC_MATCH_CHARACTER => pick(h, &[0, 0, 1, 0x1_0000_0000]),
            MC_FIND_MESSAGE => pick(h, &[u64::MAX, u64::MAX, 3, 0xffff_ffff, 0]),
            MC_PICK_FORESHADOW => pick(h, &[0x100, 0x100, 7, 0x1_0000_0100, 200, 0]),
            MC_IS_MESSAGE_OF_TYPE => pick(h, &[0, 0, 1, 0x1_0000_0000]),
            MC_GET_MESSAGE_ID | MC_GROUP_MESSAGE_ID => pick(h, &IDS),
            MC_COUNT_GROUP_MESSAGES => pick(h, &[0, 1, 3, 5, 10, 0xffff_ffff_ffff_fff0]),
            MC_GET_MESSAGE_COUNT => pick(h, &[0, 1, 3, 5, 24, 0xff]),
            MC_CHARACTER_FLAG_ID => pick(h, &[12, 13, 15, 18, 21, 61, 0, 0x1_0000_000c]),
            MC_PICK_VARIANT => pick(h, &[0, 1, 9, 10, 0xff, 0x1_0000_0003, 300]),
            RAND => pick(
                h,
                &[
                    0,
                    1,
                    2,
                    3,
                    7,
                    8,
                    9,
                    10,
                    11,
                    100,
                    0xffff_ffff,
                    0x1234_5678_0000_0007,
                    u64::MAX,
                    0x8000_0001,
                ],
            ),
            ALLOC_NAMED => {
                if seed % 8 == 7 && (h >> 33) & 1 == 1 {
                    0
                } else {
                    sx(LISTS + 0x100 * ((h >> 44) as u32 % 8))
                }
            }
            STR_HASH => hash_of(a0 as u32),
            UI_FIND_STATE => {
                if (h >> 30) % 4 == 0 {
                    0
                } else {
                    sx(HUD)
                }
            }
            _ => sx(obj((h >> 40) as u32)),
        }
    }

    /// What a callee may change behind the caller's back (live reloads must see it).
    fn mutate(c: &mut Cpu, h: u64) {
        match (h >> 56) % 9 {
            0 => c.bus.write8(
                INBOX + INBOX_COUNT,
                [0, 1, 2, 3, 24, 25][(h >> 8) as usize % 6],
            ),
            1 => c.bus.write32(INBOX + INBOX_MASK, (h >> 16) as u32),
            2 => c
                .bus
                .write32(global(GP_EXPAND_FOLDERS), ((h >> 12) & 1) as u32),
            3 => {
                let group = 1 + (h >> 16) as u32 % 39;
                c.bus.write32(
                    group_record(group as u64) + group::COUNT,
                    1 + (h >> 24) as u32 % 6,
                );
            }
            4 => c.bus.write32(
                message_record((h >> 16) % 300) + message::GROUP,
                1 + (h >> 28) as u32 % 39,
            ),
            5 => c.bus.write32(CLOCK + APP_CLOCK, (h >> 12) as u32),
            6 => c.bus.write32(global(GP_OPEN_FLAG), ((h >> 12) & 1) as u32),
            _ => {}
        }
    }

    fn fake(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(CALL_COUNT);
        assert!(n < MAX_CALLS, "unbounded front-end fixture");
        c.bus.write32(CALL_COUNT, n + 1);
        let regs = [
            c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0], c.g[T1][0],
        ];
        fakes::fake_call(c, target);
        // The callees that take a fifth argument (`t0`) record it: the oracle does not compare it.
        if target == BE_RIVAL_LOCKED || target == BE_TROPHY_OWNED {
            c.bus.write32(JOURNAL + 4 * n, regs[4] as u32);
        }
        let seed = c.bus.read32(SEED) as u64;
        let h = fakes::mix(seed << 40 ^ (n as u64) << 20 ^ target as u64);
        let value = answer(c, target, h, regs);
        if n % 3 == 1 {
            mutate(c, h);
        }
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix((target as u64) << 32 ^ (n as u64) << 8 ^ i as u64);
        }
        c.f[12] = fakes::mix(target as u64 ^ n as u64) as u32;
        c.f[13] = fakes::mix(target as u64 ^ n as u64 ^ 0x1234) as u32;
        c.g[V0][0] = value;
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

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
            fake_00145ef0,
            ssx3_ee::s01::OVERRIDE_00145EF0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_5ef0
        ),
        (
            fake_00146008,
            ssx3_ee::s01::OVERRIDE_00146008,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_6008
        ),
        (
            fake_001464d0,
            ssx3_ee::s01::OVERRIDE_001464D0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_64d0
        ),
        (
            fake_00146e98,
            ssx3_ee::s01::OVERRIDE_00146E98,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_6e98
        ),
        (
            fake_00147398,
            ssx3_ee::s01::OVERRIDE_00147398,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_7398
        ),
        (
            fake_00147580,
            ssx3_ee::s01::OVERRIDE_00147580,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_7580
        ),
        (
            fake_001475c0,
            ssx3_ee::s01::OVERRIDE_001475C0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_75c0
        ),
        (
            fake_00147908,
            ssx3_ee::s01::OVERRIDE_00147908,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_7908
        ),
        (
            fake_00147980,
            ssx3_ee::s01::OVERRIDE_00147980,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_7980
        ),
        (
            fake_00147a30,
            ssx3_ee::s01::OVERRIDE_00147A30,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_7a30
        ),
        (
            fake_0014dc80,
            ssx3_ee::s01::OVERRIDE_0014DC80,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_dc80
        ),
        (
            fake_0014dd58,
            ssx3_ee::s01::OVERRIDE_0014DD58,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_dd58
        ),
        (
            fake_001509f8,
            ssx3_ee::s01::OVERRIDE_001509F8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0015_09f8
        ),
        (
            fake_00157bf0,
            ssx3_ee::s01::OVERRIDE_00157BF0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0015_7bf0
        ),
        (
            fake_001588b0,
            ssx3_ee::s01::OVERRIDE_001588B0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0015_88b0
        ),
        (
            fake_001a8500,
            ssx3_ee::s03::OVERRIDE_001A8500,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_8500
        ),
        (
            fake_001a85d0,
            ssx3_ee::s03::OVERRIDE_001A85D0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001a_85d0
        ),
        (
            fake_001d00c0,
            ssx3_ee::s04::OVERRIDE_001D00C0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_00c0
        ),
        (
            fake_001dfac8,
            ssx3_ee::s04::OVERRIDE_001DFAC8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_fac8
        ),
        (
            fake_001e12f0,
            ssx3_ee::s04::OVERRIDE_001E12F0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001e_12f0
        ),
        (
            fake_001e14c0,
            ssx3_ee::s04::OVERRIDE_001E14C0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001e_14c0
        ),
        (
            fake_001e1548,
            ssx3_ee::s04::OVERRIDE_001E1548,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001e_1548
        ),
        (
            fake_001e1a30,
            ssx3_ee::s04::OVERRIDE_001E1A30,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001e_1a30
        ),
        (
            fake_001e1ad0,
            ssx3_ee::s04::OVERRIDE_001E1AD0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001e_1ad0
        ),
        (
            fake_001e20d0,
            ssx3_ee::s04::OVERRIDE_001E20D0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001e_20d0
        ),
        (
            fake_001e2220,
            ssx3_ee::s04::OVERRIDE_001E2220,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001e_2220
        ),
        (
            fake_001e2648,
            ssx3_ee::s04::OVERRIDE_001E2648,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001e_2648
        ),
        (
            fake_001e2828,
            ssx3_ee::s04::OVERRIDE_001E2828,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001e_2828
        ),
        (
            fake_001e2b38,
            ssx3_ee::s04::OVERRIDE_001E2B38,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001e_2b38
        ),
        (
            fake_001e2bb8,
            ssx3_ee::s04::OVERRIDE_001E2BB8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001e_2bb8
        ),
        (
            fake_001e2c80,
            ssx3_ee::s04::OVERRIDE_001E2C80,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001e_2c80
        ),
        (
            fake_001e2d58,
            ssx3_ee::s04::OVERRIDE_001E2D58,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001e_2d58
        ),
        (
            fake_001e2fe0,
            ssx3_ee::s04::OVERRIDE_001E2FE0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001e_2fe0
        ),
        (
            fake_001e3100,
            ssx3_ee::s04::OVERRIDE_001E3100,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001e_3100
        ),
        (
            fake_001e31b8,
            ssx3_ee::s04::OVERRIDE_001E31B8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001e_31b8
        ),
        (
            fake_001e32c8,
            ssx3_ee::s04::OVERRIDE_001E32C8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001e_32c8
        ),
        (
            fake_001e3388,
            ssx3_ee::s04::OVERRIDE_001E3388,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001e_3388
        ),
        (
            fake_001e33e8,
            ssx3_ee::s04::OVERRIDE_001E33E8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001e_33e8
        ),
        (
            fake_001e3620,
            ssx3_ee::s04::OVERRIDE_001E3620,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001e_3620
        ),
        (
            fake_001e39f8,
            ssx3_ee::s04::OVERRIDE_001E39F8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001e_39f8
        ),
        (
            fake_001e3a30,
            ssx3_ee::s04::OVERRIDE_001E3A30,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001e_3a30
        ),
        (
            fake_001e3a78,
            ssx3_ee::s04::OVERRIDE_001E3A78,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001e_3a78
        ),
        (
            fake_00317670,
            ssx3_ee::s10::OVERRIDE_00317670,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_7670
        ),
        (
            fake_003177f0,
            ssx3_ee::s10::OVERRIDE_003177F0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_77f0
        ),
        (
            fake_00317e30,
            ssx3_ee::s10::OVERRIDE_00317E30,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_7e30
        ),
        (
            fake_00317e98,
            ssx3_ee::s10::OVERRIDE_00317E98,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_7e98
        ),
        (
            fake_00318260,
            ssx3_ee::s10::OVERRIDE_00318260,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_8260
        ),
        (
            fake_0039e2a0,
            ssx3_ee::s13::OVERRIDE_0039E2A0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_e2a0
        ),
        (
            fake_0039e390,
            ssx3_ee::s13::OVERRIDE_0039E390,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_e390
        ),
        (
            fake_0039f9d8,
            ssx3_ee::s13::OVERRIDE_0039F9D8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_f9d8
        ),
    );

    fn fill_groups(c: &mut Cpu, seed: u32) -> [u32; 61] {
        let mut counts = GROUP_COUNTS;
        if seed % 5 == 4 {
            for k in 0..4 {
                let group = 1 + digit(seed, 200 + k, 39);
                counts[group] = 1 + digit(seed, 210 + k, 6) as u32;
            }
        }
        let mut start = 0u32;
        for (group, &count) in counts.iter().enumerate() {
            let record = group_record(group as u64);
            c.bus.write32(record + group::START, start);
            c.bus.write32(record + group::COUNT, count);
            start += count;
        }
        counts
    }

    /// The groups' kinds and folder flags (real `.data`, this fixture's own values): kinds 1..5
    /// (every kind argument but 0 has groups), about a third of the groups folders.
    fn group_kinds(c: &mut Cpu, seed: u32) {
        for index in 0..GROUPS {
            let record = group_record(index);
            c.bus.write32(record + group::KIND, 1 + index as u32 % 5);
            let folder = digit(seed, 400 + index as u32, 3) == 0;
            c.bus.write32(record + group::FOLDER, folder as u32);
        }
    }

    fn fill_messages(c: &mut Cpu, seed: u32, rng: &mut Rng, counts: &[u32; 61]) {
        let mut group_of = [0u32; 340];
        let mut next = 0usize;
        for (group, &count) in counts.iter().enumerate() {
            for _ in 0..count {
                if next < 340 {
                    group_of[next] = group as u32;
                    next += 1;
                }
            }
        }
        while next < 340 {
            group_of[next] = 1 + rng.next_u32() % 39;
            next += 1;
        }
        for (index, &group_index) in group_of.iter().enumerate() {
            let record = message_record(index as u64);
            for off in (0..0x18).step_by(4) {
                c.bus.write32(record + off, rng.next_u32());
            }
            c.bus.write32(record + message::GROUP, group_index);
            c.bus.write32(
                record + message::KIND,
                [0, 1, 1, 2][(rng.next_u32() % 4) as usize],
            );
            c.bus.write32(record + message::SENDER, rng.next_u32() % 14);
        }
        if seed % 3 == 2 {
            // A few messages claim another group.
            for k in 0..6 {
                let index = digit(seed, 300 + k, 330) as u64;
                c.bus.write32(
                    message_record(index) + message::GROUP,
                    1 + digit(seed, 320 + k, 39) as u32,
                );
            }
        }
    }

    /// The world the message center reads: tables, the human rider's inbox and flags, the
    /// application/game/replay/UI chain and the clock.
    fn world(c: &mut Cpu, seed: u32, rng: &mut Rng) {
        let counts = fill_groups(c, seed);
        fill_messages(c, seed, rng, &counts);
        c.bus.write32(
            FLAGS,
            rng.next_u32() & rng.next_u32() | rng.next_u32() & 0x1010_1010,
        );
        c.bus.write32(FLAGS + 4, rng.next_u32() & rng.next_u32());
        for off in (0..0x400).step_by(4) {
            c.bus.write32(INBOX + off, rng.next_u32());
        }
        for k in 0..25 {
            c.bus.write32(INBOX + 8 * k, rng.next_u32() % 256);
        }
        c.bus.write32(
            INBOX + INBOX_MASK,
            if seed % 4 == 0 {
                u32::MAX
            } else {
                rng.next_u32()
            },
        );
        c.bus.write8(
            INBOX + INBOX_COUNT,
            sel(seed, 40, &[0, 1, 2, 3, 5, 12, 24, 25, 25, 26, 30, 40]),
        );
        c.bus.write32(global(GP_APP), APP);
        c.bus.write32(APP + APP_GAME, GAME);
        c.bus.write32(GAME + GAME_REPLAY, REPLAY);
        c.bus
            .write32(REPLAY, sel(seed, 41, &[0, 0, 1, 5, 9, 10, 12, 0, u32::MAX]));
        // Half of the seeds hold the replay as a live typed object (its state is read).
        if seed % 2 == 0 {
            adopt_replay(c, REPLAY);
        }
        c.bus
            .write32(GAME + GAME_UI, if digit(seed, 42, 4) == 0 { 0 } else { UI });
        c.bus.write32(HUD + 8, HUD_VTABLE);
        c.bus
            .write16(HUD_VTABLE + 0xc0, sel(seed, 43, &[0u16, 4, 8, 0xfffc]));
        c.bus.write32(HUD_VTABLE + 0xc4, FAKE_BASE + 0x40);
        let last = sel(seed, 44, &[0u32, 1000, 123_456, 0xffff_fc00]);
        c.bus.write32(global(GP_LAST_TRIGGER), last);
        c.bus.write32(global(GP_CLOCK_OWNER), CLOCK);
        c.bus.write32(
            CLOCK + APP_CLOCK,
            last.wrapping_add(sel(
                seed,
                45,
                &[0u32, 599, 600, 601, 1000, 0xffff_fffb, 0x7fff_ffff],
            )),
        );
        c.bus
            .write32(global(GP_OPEN_FLAG), sel(seed, 46, &[0u32, 0, 0, 1]));
        c.bus
            .write32(global(GP_GROUPS_READY), sel(seed, 47, &[0u32, 1]));
        c.bus.write32(global(GP_OPEN_REQUEST), 7);
        c.bus
            .write32(global(GP_EXPAND_FOLDERS), sel(seed, 48, &[0u32, 0, 1]));
        c.bus.write32(global(GP_STATE_TEXT), rng.next_u32());
        c.bus
            .write8(NEW_RACE_PATH, sel(seed, 49, &[0u8, 0, 1, 0xff]));
        c.bus
            .write8(NEW_RACE_BLOCK + 0x49, sel(seed, 50, &[0u8, 0, 1, 0xff]));
        c.bus
            .write8(NEW_RACE_BLOCK + 0x4a, sel(seed, 51, &[0u8, 6, 9, 3, 0xfa]));
        // The custom group record `pickForeshadowMessage` is sometimes given.
        c.bus.write32(
            CUSTOM_GROUP + group::START,
            sel(seed, 52, &[0u32, 5, 100, 250]),
        );
        c.bus.write32(
            CUSTOM_GROUP + group::COUNT,
            sel(seed, 53, &[0u32, 1, 3, 8, 20, 0xffff_fff0]),
        );
    }

    fn set_arg(c: &mut Cpu, index: usize, value: u64) {
        c.g[[A0, A1, A2, A3, T0, T1, T2, T3][index]][0] = value;
    }

    /// The id of inbox entry `k` (the messages the posters can find or remove).
    fn inbox_id(c: &mut Cpu, k: u32) -> u64 {
        c.bus.read32(INBOX + 8 * k) as u64
    }

    fn inbox_group(c: &mut Cpu, seed: u32) -> u64 {
        let id = inbox_id(c, digit(seed, 60, 25) as u32);
        c.bus.read32(message_record(id) + message::GROUP) as u64
    }

    /// The arguments of the entry under test (every other register stays scrambled).
    fn args(c: &mut Cpu, seed: u32, entry: u32) {
        let peaks = [0, 1, 2, 0, 1, 2, 3, u64::MAX, 0x1_0000_0001, 0x1_0000_0002];
        let flags = [0, 1, 0x1_0000_0000, 2];
        match entry {
            // State constructors and destructors: the state object, the deletion flags.
            0x001d_f580 | 0x001d_f780 | 0x001d_fd60 | 0x001e_0578 | 0x001e_07c0 | 0x001e_0ac0
            | 0x001e_0dd8 | 0x001e_0ff0 => set_arg(c, 0, wide(THIS, seed, 1)),
            0x001d_f7c8 | 0x001d_fd98 | 0x001e_05b0 | 0x001e_07f8 | 0x001e_0b00 | 0x001e_0e18
            | 0x001e_0e98 => {
                set_arg(c, 0, wide(THIS, seed, 1));
                set_arg(c, 1, sel(seed, 2, &[0, 1, 2, 3, 0x1_0000_0001, u64::MAX]));
            }
            0x001d_fdf8 => {
                set_arg(c, 0, wide(THIS, seed, 1));
                set_arg(
                    c,
                    1,
                    sel(
                        seed,
                        2,
                        &[0, 1, 5, 12, 0x1_0000_0002, u64::MAX, 0x4000_0001],
                    ),
                );
            }
            0x001d_fe08 | 0x001d_fe20 | 0x001d_fe28 => {
                set_arg(c, 0, wide(THIS, seed, 1));
                set_arg(c, 1, wide(obj(seed / 3), seed, 2));
            }
            // MessageCenter.
            0x001e_12f0 => {
                for group in 0..GROUPS {
                    let record = group_record(group);
                    c.bus
                        .write32(record + group::START, 0x5a5a_5a5a ^ group as u32);
                    c.bus.write32(record + group::COUNT, 0x1234 + group as u32);
                }
            }
            0x001e_14c0 => {
                // The groups' kinds: 5 goes with every argument.
                for index in 0..GROUPS {
                    c.bus
                        .write32(group_record(index) + group::KIND, index as u32 % 7);
                }
                set_arg(
                    c,
                    0,
                    sel(seed, 3, &[0, 1, 2, 3, 4, 5, 1, 1, 0x1_0000_0001, u64::MAX]),
                );
            }
            0x001e_1548 => set_arg(c, 0, sel(seed, 3, &[0, 1, 60])),
            0x001e_1a30 => {
                let x = sel(
                    seed,
                    3,
                    &[
                        0,
                        1,
                        2,
                        3,
                        4,
                        5,
                        6,
                        7,
                        8,
                        9,
                        10,
                        11,
                        0x1_0000_0003,
                        u64::MAX,
                    ],
                );
                let y = match digit(seed, 4, 4) {
                    0 | 1 => x,
                    2 => sel(seed, 5, &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9]),
                    _ => sel(seed, 5, &[0x1_0000_0000, u64::MAX, 3, 12]),
                };
                set_arg(c, 0, x);
                set_arg(c, 1, y);
            }
            0x001e_1ad0 => {
                let group_ptr = match digit(seed, 3, 8) {
                    0..=4 => sx(group_record(28 + digit(seed, 6, 6) as u64)),
                    5 | 6 => sx(CUSTOM_GROUP),
                    _ => 0x1_0000_0000 | group_record(30) as u64,
                };
                set_arg(c, 0, group_ptr);
                set_arg(c, 1, sel(seed, 4, &CHARS));
            }
            0x001e_1c10 | 0x001e_2370 | 0x001e_2428 => set_arg(c, 0, sel(seed, 3, &peaks)),
            0x001e_1dd0 => {
                set_arg(
                    c,
                    1,
                    sel(
                        seed,
                        3,
                        &[
                            4,
                            5,
                            6,
                            7,
                            8,
                            9,
                            10,
                            11,
                            12,
                            0x1_0000_0006,
                            u64::MAX,
                            0,
                            6,
                            7,
                            8,
                            9,
                            10,
                            11,
                        ],
                    ),
                );
                set_arg(c, 2, sel(seed, 4, &flags));
            }
            0x001e_20d0 | 0x001e_2220 => {
                set_arg(c, 0, sel(seed, 3, &peaks));
                set_arg(c, 1, sel(seed, 4, &flags));
            }
            0x001e_25d8 => {
                set_arg(
                    c,
                    0,
                    sel(seed, 3, &[3, 4, 4, 5, 5, 6, 0x1_0000_0004, u64::MAX]),
                );
                set_arg(c, 1, sel(seed, 4, &[12, 13, 14, 15, 16, 17, 0x1_0000_000e]));
                set_arg(c, 2, sel(seed, 5, &flags));
            }
            0x001e_2648 | 0x001e_2828 => {
                set_arg(
                    c,
                    0,
                    sel(
                        seed,
                        3,
                        &[13, 14, 15, 16, 14, 15, 16, 17, 0x1_0000_000e, u64::MAX],
                    ),
                );
                set_arg(c, 1, sel(seed, 4, &flags));
            }
            0x001e_2a08 => {
                set_arg(
                    c,
                    0,
                    sel(
                        seed,
                        3,
                        &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 0x1_0000_0003],
                    ),
                );
                set_arg(
                    c,
                    1,
                    sel(
                        seed,
                        4,
                        &[0, 4, 5, 6, 15, 16, 22, 23, 24, 100, u64::MAX, 0x1_0000_0005],
                    ),
                );
            }
            0x001e_2b38 | 0x001e_2ea0 => set_arg(
                c,
                0,
                sel(
                    seed,
                    3,
                    &[
                        0,
                        1,
                        2,
                        3,
                        4,
                        5,
                        6,
                        7,
                        8,
                        9,
                        10,
                        11,
                        12,
                        13,
                        14,
                        0x1_0000_0003,
                        u64::MAX,
                    ],
                ),
            ),
            0x001e_2bb8 => {
                group_kinds(c, seed);
                set_arg(c, 0, sel(seed, 3, &[1, 2, 3, 4, 4, 4, 5, 0, 0x1_0000_0004]));
                set_arg(c, 1, sel(seed, 4, &[0, 0, 1, 0x1_0000_0000]));
            }
            0x001e_2c80 => {
                group_kinds(c, seed);
                set_arg(c, 0, sel(seed, 3, &[1, 2, 3, 4, 4, 4, 5, 0, 0x1_0000_0004]));
                set_arg(
                    c,
                    1,
                    sel(
                        seed,
                        4,
                        &[0, 1, 2, 5, 10, 20, 39, 40, 0x1_0000_0002, u64::MAX],
                    ),
                );
                set_arg(c, 2, sel(seed, 5, &[0, 1, 1, 0x1_0000_0000]));
            }
            0x001e_2d58 => {
                set_arg(
                    c,
                    0,
                    sel(seed, 3, &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 0x1_0000_0003]),
                );
                set_arg(
                    c,
                    1,
                    sel(seed, 4, &[0, 1, 7, 40, 100, 255, 299, 0x1_0000_0007]),
                );
            }
            0x001e_2dc0 => set_arg(
                c,
                0,
                sel(
                    seed,
                    3,
                    &[
                        0,
                        1,
                        5,
                        6,
                        7,
                        12,
                        40,
                        100,
                        200,
                        255,
                        299,
                        0xffff_ffff_ffff_ffff,
                        0xffff_ffff_0000_0005,
                    ],
                ),
            ),
            0x001e_2fe0 => {
                set_arg(
                    c,
                    0,
                    sel(seed, 3, &[0, 1, 5, 17, 100, 200, 255, 259, 0x1_0000_0005]),
                );
                set_arg(c, 1, sel(seed, 4, &[0, 1, 7, 0xff, 0x1ff, 0x1_0000_0003]));
            }
            0x001e_3100 => set_arg(c, 0, sel(seed, 3, &[0, 1, 5, 17, 40, 100, 200, 255, 259])),
            0x001e_31b8 => set_arg(
                c,
                0,
                sel(
                    seed,
                    3,
                    &[
                        0,
                        1,
                        2,
                        5,
                        10,
                        23,
                        24,
                        25,
                        0xffff_ffff_ffff_ffff,
                        0x1_0000_0002,
                    ],
                ),
            ),
            0x001e_3268 | 0x001e_3388 => {
                let id = if digit(seed, 3, 5) < 3 {
                    inbox_id(c, digit(seed, 5, 25) as u32)
                } else {
                    sel(seed, 4, &IDS)
                };
                set_arg(c, 0, id);
            }
            0x001e_32c8 => {
                let group_arg = if digit(seed, 3, 10) < 7 {
                    inbox_group(c, seed)
                } else {
                    sel(seed, 4, &[0, 1, 22, 40, 0x1_0000_0001])
                };
                set_arg(c, 0, group_arg);
            }
            0x001e_3460 => set_arg(
                c,
                0,
                if seed % 2 == 0 {
                    wide(OUT, seed, 3)
                } else {
                    sx(OUT)
                },
            ),
            0x001e_34d8 => set_arg(
                c,
                0,
                sel(
                    seed,
                    3,
                    &[0, 1, 5, 6, 7, 40, 100, 200, 255, 299, 0xffff_ffff_ffff_ffff],
                ),
            ),
            0x001e_35f0 | 0x001e_3620 | 0x001e_3650 => set_arg(
                c,
                0,
                sel(
                    seed,
                    3,
                    &[0, 1, 2, 5, 24, 0x1_0000_0002, 0xffff_ffff_ffff_ffff],
                ),
            ),
            0x001e_3680 => set_arg(c, 0, sel(seed, 3, &IDS)),
            0x001e_3760 => {
                set_arg(c, 0, sel(seed, 3, &[0, 0, 0, 1, 0x1_0000_0000]));
                set_arg(
                    c,
                    1,
                    sel(
                        seed,
                        4,
                        &[0, 5, 600, 0x7fff_ffff, 0xffff_ffff, 0x1_0000_0005],
                    ),
                );
            }
            0x001e_38b8 => set_arg(c, 0, sel(seed, 3, &[0, 0, 0, 1, 0x1_0000_0000])),
            0x001e_3a30 => set_arg(
                c,
                0,
                sel(seed, 3, &[0, 1, 7, 28, 56, 60, 0x1_0000_0001, u64::MAX]),
            ),
            0x001e_3a78 => {
                set_arg(
                    c,
                    0,
                    sel(seed, 3, &[0, 1, 7, 28, 56, 60, 0x1_0000_0001, u64::MAX]),
                );
                set_arg(c, 1, sel(seed, 4, &[0, 1, 0x1_0000_0000, 2]));
            }
            // No arguments: the update, the event checker, the pending-flag poster, the
            // once-only posters, the inbox accessors, the new-player flags and the empty stubs.
            _ => {}
        }
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut rng = fakes::machine(c, seed, 0x4e31_3604_0000_0000 ^ entry as u64, 0);
        difftest::elf_image(c);
        install_fakes();
        c.hooks.miss = miss;
        c.bus.write32(GATE, MAGIC);
        c.pc = entry;
        c.bus.write32(SEED, seed ^ entry);
        c.bus.write32(CALL_COUNT, 0);
        c.bus.write32(
            UNWIND_AT,
            if seed % 4 != 3 {
                u32::MAX
            } else {
                (seed / 4) % 12
            },
        );
        // Words the old body reads from its own frame but never writes: both sides read zero.
        for off in (0..0x1000).step_by(4) {
            c.bus.write32(difftest::SP - 0x1000 + off, 0);
        }
        for off in (0..0x1000).step_by(4) {
            c.bus.write32(THIS + off, rng.next_u32());
        }
        for k in 0..16 {
            for off in (0..0x400).step_by(4) {
                c.bus.write32(obj(k) + off, rng.next_u32());
            }
        }
        world(c, seed, &mut rng);
        args(c, seed, entry);
    }

    fn run(entry: u32, typed: GuestFn, seeds: u32) {
        fakes::boundary(typed, seeds, &|c, seed| setup(c, seed, entry));
    }

    // Functions that call nothing (the oracle demands fake calls from the others).
    fn run_leaf(entry: u32, typed: GuestFn, seeds: u32) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| setup(c, seed, entry),
            fakes::kernel_map,
            &[],
        );
    }

    macro_rules! boundary_test {
        ($name:ident, $entry:expr, $old:path, $adapter:path, $seeds:expr) => {
            #[test]
            fn $name() {
                run($entry, $adapter, $seeds);
            }
        };
        ($name:ident, $entry:expr, $old:path, $adapter:path, $seeds:expr, result) => {
            #[test]
            fn $name() {
                fn typed(c: &mut Cpu) {
                    $adapter(c);
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
                run($entry, typed, $seeds);
            }
        };
    }

    macro_rules! leaf_test {
        ($name:ident, $entry:expr, $old:path, $adapter:path, $seeds:expr) => {
            #[test]
            fn $name() {
                run_leaf($entry, $adapter, $seeds);
            }
        };
        ($name:ident, $entry:expr, $old:path, $adapter:path, $seeds:expr, result) => {
            #[test]
            fn $name() {
                fn typed(c: &mut Cpu) {
                    $adapter(c);
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
                run_leaf($entry, typed, $seeds);
            }
        };
    }

    boundary_test!(
        chat_room_ctor_2_boundary,
        0x001d_f580,
        ssx3_game_base::difftest::fakes::deleted_body,
        chat_room_ctor_2_a,
        32,
        result
    );
    leaf_test!(
        chat_room_v13_boundary,
        0x001d_f5c0,
        ssx3_game_base::difftest::fakes::deleted_body,
        chat_room_v13_a,
        48
    );
    boundary_test!(
        lobby_menu_ctor_2_boundary,
        0x001d_f780,
        ssx3_game_base::difftest::fakes::deleted_body,
        lobby_menu_ctor_2_a,
        32,
        result
    );
    boundary_test!(
        lobby_menu_dtor_boundary,
        0x001d_f7c8,
        ssx3_game_base::difftest::fakes::deleted_body,
        lobby_menu_dtor_a,
        32
    );
    boundary_test!(
        reward_gallery_videos_ctor_2_boundary,
        0x001d_fd60,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_gallery_videos_ctor_2_a,
        32,
        result
    );
    boundary_test!(
        reward_gallery_videos_dtor_boundary,
        0x001d_fd98,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_gallery_videos_dtor_a,
        32
    );
    leaf_test!(
        reward_gallery_videos_get_item_record_boundary,
        0x001d_fdf8,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_gallery_videos_get_item_record_a,
        48,
        result
    );
    leaf_test!(
        reward_gallery_videos_get_item_price_boundary,
        0x001d_fe08,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_gallery_videos_get_item_price_a,
        48,
        result
    );
    leaf_test!(
        reward_gallery_videos_get_item_field0e_boundary,
        0x001d_fe20,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_gallery_videos_get_item_field0e_a,
        48,
        result
    );
    leaf_test!(
        reward_gallery_videos_get_item_name_boundary,
        0x001d_fe28,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_gallery_videos_get_item_name_a,
        48,
        result
    );
    boundary_test!(
        request_line_ctor_2_boundary,
        0x001e_0578,
        ssx3_game_base::difftest::fakes::deleted_body,
        request_line_ctor_2_a,
        32,
        result
    );
    boundary_test!(
        request_line_dtor_boundary,
        0x001e_05b0,
        ssx3_game_base::difftest::fakes::deleted_body,
        request_line_dtor_a,
        32
    );
    boundary_test!(
        screen_sel_multi_ctor_2_boundary,
        0x001e_07c0,
        ssx3_game_base::difftest::fakes::deleted_body,
        screen_sel_multi_ctor_2_a,
        32,
        result
    );
    boundary_test!(
        screen_sel_multi_dtor_boundary,
        0x001e_07f8,
        ssx3_game_base::difftest::fakes::deleted_body,
        screen_sel_multi_dtor_a,
        32
    );
    boundary_test!(
        online_character_select_ctor_2_boundary,
        0x001e_0ac0,
        ssx3_game_base::difftest::fakes::deleted_body,
        online_character_select_ctor_2_a,
        32,
        result
    );
    boundary_test!(
        online_character_select_dtor_boundary,
        0x001e_0b00,
        ssx3_game_base::difftest::fakes::deleted_body,
        online_character_select_dtor_a,
        32
    );
    boundary_test!(
        create_duplicate_ctor_2_boundary,
        0x001e_0dd8,
        ssx3_game_base::difftest::fakes::deleted_body,
        create_duplicate_ctor_2_a,
        32,
        result
    );
    boundary_test!(
        create_duplicate_dtor_boundary,
        0x001e_0e18,
        ssx3_game_base::difftest::fakes::deleted_body,
        create_duplicate_dtor_a,
        32
    );
    leaf_test!(
        create_duplicate_v29_boundary,
        0x001e_0e40,
        ssx3_game_base::difftest::fakes::deleted_body,
        create_duplicate_v29_a,
        48,
        result
    );
    boundary_test!(
        stats_dtor_boundary,
        0x001e_0e98,
        ssx3_game_base::difftest::fakes::deleted_body,
        stats_dtor_a,
        32
    );
    leaf_test!(
        stats_v13_boundary,
        0x001e_0ec0,
        ssx3_game_base::difftest::fakes::deleted_body,
        stats_v13_a,
        48
    );
    boundary_test!(
        read_message_popup_ctor_2_boundary,
        0x001e_0ff0,
        ssx3_game_base::difftest::fakes::deleted_body,
        read_message_popup_ctor_2_a,
        32,
        result
    );
    leaf_test!(
        read_message_popup_transition_out_boundary,
        0x001e_1040,
        ssx3_game_base::difftest::fakes::deleted_body,
        read_message_popup_transition_out_a,
        48,
        result
    );
    leaf_test!(
        init_group_table_boundary,
        0x001e_12f0,
        ssx3_game_base::difftest::fakes::deleted_body,
        init_group_table_a,
        48
    );
    boundary_test!(
        update_boundary,
        0x001e_1458,
        ssx3_game_base::difftest::fakes::deleted_body,
        update_a,
        48
    );
    boundary_test!(
        trigger_groups_boundary,
        0x001e_14c0,
        ssx3_game_base::difftest::fakes::deleted_body,
        trigger_groups_a,
        48
    );
    leaf_test!(
        empty_trigger_boundary,
        0x001e_1548,
        ssx3_game_base::difftest::fakes::deleted_body,
        empty_trigger_a,
        48
    );
    boundary_test!(
        check_event_messages_boundary,
        0x001e_1550,
        ssx3_game_base::difftest::fakes::deleted_body,
        check_event_messages_a,
        96
    );
    leaf_test!(
        match_character_boundary,
        0x001e_1a30,
        ssx3_game_base::difftest::fakes::deleted_body,
        match_character_a,
        960,
        result
    );
    boundary_test!(
        pick_foreshadow_message_boundary,
        0x001e_1ad0,
        ssx3_game_base::difftest::fakes::deleted_body,
        pick_foreshadow_message_a,
        64,
        result
    );
    boundary_test!(
        post_foreshadow_boundary,
        0x001e_1c10,
        ssx3_game_base::difftest::fakes::deleted_body,
        post_foreshadow_a,
        64
    );
    boundary_test!(
        set_peak_event_flag_boundary,
        0x001e_1dd0,
        ssx3_game_base::difftest::fakes::deleted_body,
        set_peak_event_flag_a,
        960
    );
    boundary_test!(
        process_pending_peak_flags_boundary,
        0x001e_1eb8,
        ssx3_game_base::difftest::fakes::deleted_body,
        process_pending_peak_flags_a,
        64
    );
    boundary_test!(
        post_peak_message_b_boundary,
        0x001e_20d0,
        ssx3_game_base::difftest::fakes::deleted_body,
        post_peak_message_b_a,
        48
    );
    boundary_test!(
        post_peak_message_a_boundary,
        0x001e_2220,
        ssx3_game_base::difftest::fakes::deleted_body,
        post_peak_message_a_a,
        48
    );
    boundary_test!(
        set_peak_foreshadow_done_boundary,
        0x001e_2370,
        ssx3_game_base::difftest::fakes::deleted_body,
        set_peak_foreshadow_done_a,
        32
    );
    boundary_test!(
        post_peak_unlock_message_boundary,
        0x001e_2428,
        ssx3_game_base::difftest::fakes::deleted_body,
        post_peak_unlock_message_a,
        32
    );
    boundary_test!(
        post_once_3c_boundary,
        0x001e_2518,
        ssx3_game_base::difftest::fakes::deleted_body,
        post_once_3c_a,
        32
    );
    boundary_test!(
        post_once_38_boundary,
        0x001e_2578,
        ssx3_game_base::difftest::fakes::deleted_body,
        post_once_38_a,
        32
    );
    boundary_test!(
        on_bc_finish_boundary,
        0x001e_25d8,
        ssx3_game_base::difftest::fakes::deleted_body,
        on_bc_finish_a,
        32
    );
    boundary_test!(
        post_bc_finish_message_a_boundary,
        0x001e_2648,
        ssx3_game_base::difftest::fakes::deleted_body,
        post_bc_finish_message_a_a,
        64
    );
    boundary_test!(
        post_bc_finish_message_b_boundary,
        0x001e_2828,
        ssx3_game_base::difftest::fakes::deleted_body,
        post_bc_finish_message_b_a,
        64
    );
    boundary_test!(
        check_aggression_message_boundary,
        0x001e_2a08,
        ssx3_game_base::difftest::fakes::deleted_body,
        check_aggression_message_a,
        96
    );
    leaf_test!(
        character_flag_id_boundary,
        0x001e_2b38,
        ssx3_game_base::difftest::fakes::deleted_body,
        character_flag_id_a,
        48,
        result
    );
    boundary_test!(
        count_group_messages_boundary,
        0x001e_2bb8,
        ssx3_game_base::difftest::fakes::deleted_body,
        count_group_messages_a,
        48,
        result
    );
    boundary_test!(
        get_group_message_id_boundary,
        0x001e_2c80,
        ssx3_game_base::difftest::fakes::deleted_body,
        get_group_message_id_a,
        48,
        result
    );
    leaf_test!(
        is_message_of_type_boundary,
        0x001e_2d58,
        ssx3_game_base::difftest::fakes::deleted_body,
        is_message_of_type_a,
        48,
        result
    );
    leaf_test!(
        get_index_in_type_boundary,
        0x001e_2dc0,
        ssx3_game_base::difftest::fakes::deleted_body,
        get_index_in_type_a,
        96,
        result
    );
    boundary_test!(
        get_sender_name_hash_boundary,
        0x001e_2ea0,
        ssx3_game_base::difftest::fakes::deleted_body,
        get_sender_name_hash_a,
        960,
        result
    );
    boundary_test!(
        post_message_boundary,
        0x001e_2fe0,
        ssx3_game_base::difftest::fakes::deleted_body,
        post_message_a,
        96
    );
    boundary_test!(
        pick_variant_boundary,
        0x001e_3100,
        ssx3_game_base::difftest::fakes::deleted_body,
        pick_variant_a,
        64,
        result
    );
    boundary_test!(
        remove_message_boundary,
        0x001e_31b8,
        ssx3_game_base::difftest::fakes::deleted_body,
        remove_message_a,
        64
    );
    boundary_test!(
        remove_message_by_id_boundary,
        0x001e_3268,
        ssx3_game_base::difftest::fakes::deleted_body,
        remove_message_by_id_a,
        64
    );
    boundary_test!(
        remove_messages_of_group_boundary,
        0x001e_32c8,
        ssx3_game_base::difftest::fakes::deleted_body,
        remove_messages_of_group_a,
        64
    );
    boundary_test!(
        find_message_boundary,
        0x001e_3388,
        ssx3_game_base::difftest::fakes::deleted_body,
        find_message_a,
        32,
        result
    );
    boundary_test!(
        get_message_count_boundary,
        0x001e_33e8,
        ssx3_game_base::difftest::fakes::deleted_body,
        get_message_count_a,
        32,
        result
    );
    boundary_test!(
        get_unread_count_boundary,
        0x001e_3408,
        ssx3_game_base::difftest::fakes::deleted_body,
        get_unread_count_a,
        32,
        result
    );
    boundary_test!(
        get_first_unread_boundary,
        0x001e_3460,
        ssx3_game_base::difftest::fakes::deleted_body,
        get_first_unread_a,
        64,
        result
    );
    leaf_test!(
        get_next_in_group_boundary,
        0x001e_34d8,
        ssx3_game_base::difftest::fakes::deleted_body,
        get_next_in_group_a,
        48,
        result
    );
    boundary_test!(
        reset_new_player_flag_boundary,
        0x001e_3510,
        ssx3_game_base::difftest::fakes::deleted_body,
        reset_new_player_flag_a,
        32
    );
    boundary_test!(
        is_new_player_flag_clear_boundary,
        0x001e_3570,
        ssx3_game_base::difftest::fakes::deleted_body,
        is_new_player_flag_clear_a,
        32,
        result
    );
    boundary_test!(
        get_entry_boundary,
        0x001e_35f0,
        ssx3_game_base::difftest::fakes::deleted_body,
        get_entry_a,
        32,
        result
    );
    boundary_test!(
        get_message_id_boundary,
        0x001e_3620,
        ssx3_game_base::difftest::fakes::deleted_body,
        get_message_id_a,
        32,
        result
    );
    boundary_test!(
        get_message_variant_boundary,
        0x001e_3650,
        ssx3_game_base::difftest::fakes::deleted_body,
        get_message_variant_a,
        32,
        result
    );
    boundary_test!(
        get_list_index_boundary,
        0x001e_3680,
        ssx3_game_base::difftest::fakes::deleted_body,
        get_list_index_a,
        96,
        result
    );
    boundary_test!(
        check_cash_messages_boundary,
        0x001e_3760,
        ssx3_game_base::difftest::fakes::deleted_body,
        check_cash_messages_a,
        96
    );
    boundary_test!(
        check_peak_messages_boundary,
        0x001e_38b8,
        ssx3_game_base::difftest::fakes::deleted_body,
        check_peak_messages_a,
        96
    );
    boundary_test!(
        get_inbox_boundary,
        0x001e_39f8,
        ssx3_game_base::difftest::fakes::deleted_body,
        get_inbox_a,
        32,
        result
    );
    boundary_test!(
        is_flag_set_boundary,
        0x001e_3a30,
        ssx3_game_base::difftest::fakes::deleted_body,
        is_flag_set_a,
        32,
        result
    );
    boundary_test!(
        set_flag_boundary,
        0x001e_3a78,
        ssx3_game_base::difftest::fakes::deleted_body,
        set_flag_a,
        32
    );
}
