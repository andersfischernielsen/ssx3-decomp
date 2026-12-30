//! n16 writer 5: `cUIStateBuyPopup`, the small `cFEState*` constructors/destructors and virtual
//! stubs (`cFEStateRuleSelect`, `cFEStateNetSSXWorld`, `cFEStateRewardGallery[Toys]`,
//! `cFEStatePreviewReward`, `cFEStateMountainRoom`, `cFEStateMPCircuit`, `cFEStateSelectPersona`,
//! `cFEStateChallengeReceivedPopup`), `FEUISound`, `UIInputBase`, `OVScreenMessageCenter` and
//! `OVScreenPeakChallengeResults`.
//!
//! Persistent guest layouts (state objects, the buy-popup parameter block, the message-center row
//! tables) keep their addresses and field offsets and are reached through named offsets; every
//! temporary is a Rust local. Calls into code that is not typed here stay address bridges that
//! prepare exactly the registers the old body prepared (whole 64-bit values where the old body
//! forwarded a register unchanged). Scratch text buffers handed to legacy callees live below the
//! caller's stack pointer for the length of the call (`scratch::lend`). Nothing here charges
//! cycles, opens guest stack frames or services kernel objects.
//!
//! `TYPED` is empty on purpose: the orchestrator installs after qualification. Authored adapters
//! are listed in the test-only `CANDIDATES`.

use crate::abi;
use crate::call::Unwound;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::GP;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::V0;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::{A0, T0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::gamemode::read_game_mode_man;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;
use ssx3_game_sys::printf::{Arg, sprintf_guest_format};

// ---------------------------------------------------------------------------------------------
// Shared helpers.

/// The typed result of a function that leaves a value in `v0` (or unwinds with its callee).
pub type Ret = Result<u64, Unwound>;

pub fn at(base: u64, field: u32) -> u32 {
    (base as u32).wrapping_add(field)
}

/// `lw`: the sign-extended word at `base + field`.
pub fn rd(c: &mut Cpu, base: u64, field: u32) -> u64 {
    c.lw(at(base, field))
}

pub fn wr(c: &mut Cpu, base: u64, field: u32, value: u64) {
    c.sw(at(base, field), value);
}

/// A pointer register as `addiu` leaves it: the sign-extended 32-bit sum.
pub fn offset_of(base: u64, field: u32) -> u64 {
    sx(at(base, field))
}

/// The address `gp + offset` (the game's global base is only read, never kept).
pub fn global(c: &Cpu, offset: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(offset as u32)
}

/// `lw` of the word at `gp + offset`.
pub fn gword(c: &mut Cpu, offset: i32) -> u64 {
    let address = global(c, offset);
    c.lw(address)
}

/// Call guest code at `target`: a0..a3 are set from `args` (unlisted ones zero), arguments five
/// to eight go to t0..t3. Whole 64-bit register values are passed on unchanged.
pub fn call(c: &mut Cpu, target: u32, args: &[u64]) -> Ret {
    Ok(icall(c, target, &Args::whole_zeroed(args, 4))?.v0)
}

/// The `{ i16 delta; i16; u32 fn }` slot at byte offset `slot` of the table at
/// `object + vtable_field`: the adjusted `this` and the target.
pub fn vslot(c: &mut Cpu, object: u64, vtable_field: u32, slot: u32) -> (u64, u32) {
    let table = rd(c, object, vtable_field) as u32;
    let delta = c.lh(table.wrapping_add(slot));
    let target = c.lw(table.wrapping_add(slot + 4)) as u32;
    (sx((object as u32).wrapping_add(delta as u32)), target)
}

/// Call the virtual method in the table slot at byte offset `slot` of `object` (`this = object +
/// delta`).
pub fn vcall(c: &mut Cpu, object: u64, vtable_field: u32, slot: u32, args: &[u64]) -> Ret {
    let (receiver, target) = vslot(c, object, vtable_field, slot);
    let mut full = [0u64; 8];
    full[0] = receiver;
    full[1..=args.len()].copy_from_slice(args);
    call(c, target, &full[..=args.len()])
}

// Adapters: read the registers, run the typed function, write `v0` and return.

pub const STR_HASH: u32 = 0x0031_7670;
pub const MEMSET: u32 = 0x003e_6448;
pub const OPERATOR_DELETE: u32 = 0x0031_7e50;
pub const BX_STRING_DTOR: u32 = 0x0031_8260;
pub const UI_STATE_CTOR: u32 = 0x0039_e318;
pub const UI_STATE_CTOR_2: u32 = 0x0039_e2a0;
pub const UI_STATE_DTOR: u32 = 0x0039_e390;
pub const NETFE_CTOR: u32 = 0x001a_8500;
pub const NETFE_DTOR: u32 = 0x001a_85d0;
pub const CREATE_SCREEN: u32 = 0x0039_7cc0;
pub const START_SCREEN: u32 = 0x0039_c870;
pub const TEXT_SET_STRING: u32 = 0x003a_0c50;
pub const TEXT_SET_WIDE: u32 = 0x003a_0e90;
pub const TEXT_SET_ID: u32 = 0x003a_1000;
pub const SPRINTF: u32 = 0x0041_7828;

/// `cUIState` fields shared by every front-end state.
pub mod state {
    pub const VTABLE: u32 = 0x08;
    pub const ENGINE: u32 = 0x10;
    pub const SCREEN: u32 = 0x40;
}

/// `ui->setVisible(visible)` slot (`{delta, fn}` pair at byte 0x48 of the widget's table at +8).
pub const WIDGET_VTABLE: u32 = 0x08;
pub const WIDGET_SET_VISIBLE: u32 = 0x48;

// ---------------------------------------------------------------------------------------------
// cUIStateBuyPopup and its parameter block.

/// `cBuyPopupInfo`: the 0x24-byte block at `cUIStateBuyPopup + 0x48`. Three strings, each a
/// `(type, value)` pair: type 2 is an ASCII pointer, 1 a wide string, 3 a text id (a hash).
pub mod info {
    /// Price in cash.
    pub const COST: u32 = 0x00;
    /// Cash the player has.
    pub const MONEY: u32 = 0x04;
    /// Price in credits (-1: none).
    pub const CREDIT: u32 = 0x08;
    pub const NAME_TYPE: u32 = 0x0c;
    pub const NAME_VALUE: u32 = 0x10;
    pub const TITLE_TYPE: u32 = 0x14;
    pub const TITLE_VALUE: u32 = 0x18;
    pub const TEXT_TYPE: u32 = 0x1c;
    pub const TEXT_VALUE: u32 = 0x20;
}

/// `cUIStateBuyPopup` fields.
pub mod buy {
    /// `cUIState::mHasSlot`-style byte the constructor fills from `0x1a1cd0(engine->first, index)`.
    pub const SLOT_FLAG: u32 = 0x15;
    pub const INDEX: u32 = 0x44;
    pub const INFO: u32 = 0x48;
    pub const ANSWER: u32 = 0x6c;
    pub const KIND: u32 = 0x0c;
}

pub const BUY_POPUP_VTABLE: u64 = 0x0046_cb08;
pub const BASE_STATE_VTABLE: u64 = 0x0046_d0d0;
pub const BUY_POPUP_SLOT_LOOKUP: u32 = 0x001a_1cd0;
pub const BUY_RESET_PARAMS: u32 = 0x001c_a8a0;
pub const BUY_SONG_CREDIT: u32 = 0x001c_a900;
pub const BUY_MUSIC_TRACK: u32 = 0x001c_a980;
pub const BUY_REWARD_ITEM: u32 = 0x001c_aa18;
pub const STR_SONG: u64 = 0x0046_61b8;
pub const STR_BUY_SONG_CREDIT: u64 = 0x0046_61c8;
pub const STR_BUY_MUSIC_TRACK: u64 = 0x0046_61e0;
pub const STR_BUY_ITEM: u64 = 0x0046_61f8;
pub const STR_ITEM_COLON: u64 = 0x0046_62b8;
pub const STR_BUY_POPUP_SCREEN: u32 = 0x0046_62c8;
pub const STR_ITEM_TYPE: u64 = 0x0046_62d8;
pub const STR_ITEM_NAME: u64 = 0x0046_62e8;
pub const STR_QUESTION: u64 = 0x0046_62f8;
pub const STR_COST_ANSWER: u64 = 0x0046_05f0;
pub const STR_HAVE_ANSWER: u64 = 0x0046_0610;
pub const STR_CREDITS_REMAIN: u64 = 0x0046_6308;
pub const STR_GROUP_CREDIT: u64 = 0x0046_6318;
pub const STR_GROUP_CASH: u64 = 0x0046_6328;
pub const STR_UBER_TRICK: u64 = 0x0046_6338;
pub const STR_BUY_UBER: u64 = 0x0046_6350;
pub const STR_BUY_ATTRIBUTES: u64 = 0x0046_6368;
pub const STR_EMPTY: u64 = 0x004a_1408;
pub const STR_YES: u64 = 0x004a_14e8;
pub const FMT_INT: u64 = 0x004a_12c0;
/// `kT_OVRCMN*Colon` labels, indexed by `reward kind - 3`.
pub const REWARD_KIND_LABELS: [u64; 6] = [
    0x0046_6210,
    0x0046_6228,
    0x0046_6240,
    0x0046_6258,
    0x0046_6270,
    0x0046_6288,
];
/// `cUIText` setters and the localised-text lookup the popup uses.
pub const TEXT_FROM_ID_LOOKUP: u32 = 0x0019_8af0;

pub const STRING_ASCII: u64 = 2;
pub const STRING_WIDE: u64 = 1;
pub const STRING_ID: u64 = 3;

/// `cBuyPopupInfo_clear(info)` (0x1ca8a0): zero the three string pairs' value blocks and the
/// price words. Leaves the last `memset`'s result in `v0`.
pub fn buy_popup_reset_params(c: &mut Cpu, block: u64) -> Ret {
    call(c, MEMSET, &[offset_of(block, 0x14), 0, 8])?;
    call(c, MEMSET, &[offset_of(block, 0x0c), 0, 8])?;
    let result = call(c, MEMSET, &[offset_of(block, 0x1c), 0, 8])?;
    wr(c, block, info::CREDIT, 0);
    wr(c, block, info::COST, 0);
    wr(c, block, info::MONEY, 0);
    Ok(result)
}

/// `cBuyPopupInfo_initBuySongByCredit(info, song, credit)` (0x1ca900).
pub fn buy_popup_set_song_credit_params(c: &mut Cpu, block: u64, song: u64, credit: u64) -> Ret {
    let label = call(c, STR_HASH, &[STR_SONG])?;
    wr(c, block, info::NAME_VALUE, song);
    wr(c, block, info::TITLE_TYPE, STRING_ID);
    wr(c, block, info::NAME_TYPE, STRING_ASCII);
    wr(c, block, info::TITLE_VALUE, label);
    let text = call(c, STR_HASH, &[STR_BUY_SONG_CREDIT])?;
    wr(c, block, info::CREDIT, credit);
    wr(c, block, info::TEXT_TYPE, STRING_ID);
    wr(c, block, info::TEXT_VALUE, text);
    Ok(text)
}

/// The shared body of `initBuySong` (0x1ca980) and `SetItemParams` (0x1cab10): a song or item
/// name, its title label and a buy-question label; the credit price is "none".
fn buy_popup_set_priced_params(
    c: &mut Cpu,
    block: u64,
    title_label: u64,
    text_label: u64,
    name: u64,
    cost: u64,
    money: u64,
) -> Ret {
    let title = call(c, STR_HASH, &[title_label])?;
    wr(c, block, info::NAME_VALUE, name);
    wr(c, block, info::TITLE_TYPE, STRING_ID);
    wr(c, block, info::NAME_TYPE, STRING_ASCII);
    wr(c, block, info::TITLE_VALUE, title);
    let text = call(c, STR_HASH, &[text_label])?;
    wr(c, block, info::MONEY, money);
    wr(c, block, info::TEXT_TYPE, STRING_ID);
    wr(c, block, info::COST, cost);
    wr(c, block, info::TEXT_VALUE, text);
    wr(c, block, info::CREDIT, u64::MAX);
    Ok(text)
}

/// `cBuyPopupInfo_initBuySong(info, name, cost, money)` (0x1ca980).
pub fn buy_popup_set_music_track_params(
    c: &mut Cpu,
    block: u64,
    name: u64,
    cost: u64,
    money: u64,
) -> Ret {
    buy_popup_set_priced_params(c, block, STR_SONG, STR_BUY_MUSIC_TRACK, name, cost, money)
}

/// `cUIStateBuyPopup::SetItemParams(info, name, cost, money)` (0x1cab10).
pub fn buy_popup_set_item_params(c: &mut Cpu, block: u64, name: u64, cost: u64, money: u64) -> Ret {
    buy_popup_set_priced_params(c, block, STR_ITEM_COLON, STR_BUY_ITEM, name, cost, money)
}

/// `cUIStateBuyPopup::SetRewardItemParams(info, kind, name, cost, money)` (0x1caa18): a reward
/// of kind 3..8 (poster, card, art, video, toy, cheat character) gets its "<kind>:" title.
/// Returns the last hash (an unknown kind leaves `0`).
pub fn buy_popup_set_reward_item_params(
    c: &mut Cpu,
    block: u64,
    kind: u64,
    name: u64,
    cost: u64,
    money: u64,
) -> Ret {
    wr(c, block, info::NAME_VALUE, name);
    wr(c, block, info::NAME_TYPE, STRING_ASCII);
    let text = call(c, STR_HASH, &[STR_BUY_ITEM])?;
    let index = sx((kind as u32).wrapping_sub(3));
    wr(c, block, info::TEXT_VALUE, text);
    wr(c, block, info::TEXT_TYPE, STRING_ID);
    wr(c, block, info::CREDIT, u64::MAX);
    wr(c, block, info::COST, cost);
    wr(c, block, info::MONEY, money);
    if index < 6 {
        let title = call(c, STR_HASH, &[REWARD_KIND_LABELS[index as usize]])?;
        wr(c, block, info::TITLE_VALUE, title);
        wr(c, block, info::TITLE_TYPE, STRING_ID);
        return Ok(title);
    }
    Ok(0)
}

/// `cUIStateBuyPopup::SetUberTrickParams(popup, trick, a2, a3)` (0x1caf58).
pub fn buy_popup_set_uber_trick_params(
    c: &mut Cpu,
    this: u64,
    trick: u64,
    a2: u64,
    a3: u64,
) -> Ret {
    wr(c, this, buy::INFO + info::COST, a2);
    wr(c, this, buy::INFO + info::MONEY, a3);
    wr(c, this, buy::INFO + info::NAME_VALUE, trick);
    wr(c, this, buy::INFO + info::NAME_TYPE, STRING_ASCII);
    let title = call(c, STR_HASH, &[STR_UBER_TRICK])?;
    wr(c, this, buy::INFO + info::TITLE_TYPE, STRING_ID);
    wr(c, this, buy::INFO + info::TITLE_VALUE, title);
    let text = call(c, STR_HASH, &[STR_BUY_UBER])?;
    wr(c, this, buy::INFO + info::TEXT_TYPE, STRING_ID);
    wr(c, this, buy::INFO + info::TEXT_VALUE, text);
    Ok(text)
}

/// `cUIStateBuyPopup::SetAttribParams(popup, _, a2, a3)` (0x1cafc0).
pub fn buy_popup_set_attrib_params(c: &mut Cpu, this: u64, a2: u64, a3: u64) -> Ret {
    wr(c, this, buy::INFO + info::NAME_VALUE, STR_EMPTY);
    wr(c, this, buy::INFO + info::NAME_TYPE, STRING_ASCII);
    wr(c, this, buy::INFO + info::COST, a2);
    wr(c, this, buy::INFO + info::MONEY, a3);
    let title = call(c, STR_HASH, &[STR_BUY_ATTRIBUTES])?;
    wr(c, this, buy::INFO + info::TEXT_TYPE, STRING_ASCII);
    wr(c, this, buy::INFO + info::TEXT_VALUE, STR_EMPTY);
    wr(c, this, buy::INFO + info::TITLE_VALUE, title);
    wr(c, this, buy::INFO + info::TITLE_TYPE, STRING_ID);
    Ok(title)
}

/// `cUIStateBuyPopup::cUIStateBuyPopup(engine, owner, index)` (0x1caba8).
pub fn buy_popup_ctor(c: &mut Cpu, this: u64, engine: u64, owner: u64, index: u64) -> Ret {
    let slot = sx(((((index as u32) << 24) as i32) >> 24) as u32);
    call(c, UI_STATE_CTOR, &[this, engine, owner])?;
    let block = offset_of(this, buy::INFO);
    wr(c, this, state::VTABLE, BUY_POPUP_VTABLE);
    call(c, BUY_RESET_PARAMS, &[block])?;
    c.sb(at(this, buy::INDEX), slot);
    wr(c, this, buy::KIND, 7);
    let engine = rd(c, this, state::ENGINE);
    let first = rd(c, engine, 0);
    if first != 0 {
        let flag = call(c, BUY_POPUP_SLOT_LOOKUP, &[first, slot])?;
        c.sb(at(this, buy::SLOT_FLAG), flag);
    }
    call(c, BUY_RESET_PARAMS, &[block])?;
    Ok(this)
}

/// `cUIStateBuyPopup::cUIStateBuyPopup()` (0x1ddc48), the second constructor.
pub fn buy_popup_ctor_2(c: &mut Cpu, this: u64) -> Ret {
    call(c, UI_STATE_CTOR, &[this, 0, 0])?;
    let block = offset_of(this, buy::INFO);
    wr(c, this, state::VTABLE, BUY_POPUP_VTABLE);
    call(c, BUY_RESET_PARAMS, &[block])?;
    Ok(this)
}

/// `cUIStateBuyPopup::~cUIStateBuyPopup(flags)` (0x1ddc90).
pub fn buy_popup_dtor(c: &mut Cpu, this: u64, flags: u64) -> Ret {
    wr(c, this, state::VTABLE, BASE_STATE_VTABLE);
    call(c, UI_STATE_DTOR, &[this, flags])
}

/// `cUIStateBuyPopup::SetSongCreditParams` thunk (0x1ddcc8): the block is at `this + 0x48`.
pub fn buy_popup_set_song_credit_params_thunk(
    c: &mut Cpu,
    this: u64,
    song: u64,
    credit: u64,
) -> Ret {
    call(
        c,
        BUY_SONG_CREDIT,
        &[offset_of(this, buy::INFO), song, credit],
    )
}

/// `cUIStateBuyPopup::SetMusicTrackParams` thunk (0x1ddce8).
pub fn buy_popup_set_music_track_params_thunk(
    c: &mut Cpu,
    this: u64,
    a1: u64,
    a2: u64,
    a3: u64,
) -> Ret {
    call(
        c,
        BUY_MUSIC_TRACK,
        &[offset_of(this, buy::INFO), a1, a2, a3],
    )
}

/// `cUIStateBuyPopup::SetRewardItemParams` thunk (0x1ddd08); the fifth argument is `t0`.
pub fn buy_popup_set_reward_item_params_thunk(
    c: &mut Cpu,
    this: u64,
    a1: u64,
    a2: u64,
    a3: u64,
    a4: u64,
) -> Ret {
    call(
        c,
        BUY_REWARD_ITEM,
        &[offset_of(this, buy::INFO), a1, a2, a3, a4],
    )
}

/// `engine->addScreen(hash(name))` into `this + slot`, then `screen->playFrame(0, 0)`. Returns
/// what the old bodies leave in `v0` (the screen when absent, else the `playFrame` result).
pub fn add_screen(c: &mut Cpu, this: u64, name: u32, slot: u32) -> Ret {
    let engine = rd(c, this, state::ENGINE);
    let hash = call(c, STR_HASH, &[sx(name)])?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    wr(c, this, slot, screen);
    if screen == 0 {
        return Ok(screen);
    }
    call(c, START_SCREEN, &[screen, 0, 0])
}

/// `cUIStateBuyPopup::Init` (0x1cac30).
pub fn buy_popup_init(c: &mut Cpu, this: u64) -> Ret {
    add_screen(c, this, STR_BUY_POPUP_SCREEN, state::SCREEN)
}

/// Show a `(type, value)` string pair on a text widget; `3` when the type is none of the three
/// (what `v0` holds after the last comparison).
fn buy_popup_show_pair(
    c: &mut Cpu,
    this: u64,
    widget: u64,
    type_field: u32,
    value_field: u32,
) -> Ret {
    let kind = rd(c, this, type_field);
    if kind == STRING_ASCII {
        let value = rd(c, this, value_field);
        return call(c, TEXT_SET_STRING, &[widget, value]);
    }
    if kind == STRING_WIDE {
        let value = rd(c, this, value_field);
        return call(c, TEXT_SET_WIDE, &[widget, value]);
    }
    if kind == STRING_ID {
        let value = rd(c, this, value_field);
        return call(c, TEXT_SET_ID, &[widget, value]);
    }
    Ok(3)
}

/// Set a text widget to the localised text of the price word at `field`, when no credit price
/// is set; the result is what the old body leaves in `v0`.
fn buy_popup_show_price(c: &mut Cpu, this: u64, widget: u64, field: u32) -> Ret {
    let credit = rd(c, this, buy::INFO + info::CREDIT);
    if (credit as i64) > 0 {
        return Ok(credit);
    }
    let price = rd(c, this, field);
    let text = call(c, TEXT_FROM_ID_LOOKUP, &[price])?;
    call(c, TEXT_SET_STRING, &[widget, text])
}

/// `cUIStateBuyPopup::OnWidgetCreated(widget)` (0x1cac98): fill each named text widget from the
/// parameter block and hide the one of the two group boxes (credit/cash) that does not apply.
pub fn buy_popup_on_widget_created(c: &mut Cpu, this: u64, widget: u64) -> Ret {
    let id = rd(c, widget, 0x38);
    let mut hash = call(c, STR_HASH, &[STR_ITEM_TYPE])?;
    if id == hash {
        return buy_popup_show_pair(
            c,
            this,
            widget,
            buy::INFO + info::TITLE_TYPE,
            buy::INFO + info::TITLE_VALUE,
        );
    }
    hash = call(c, STR_HASH, &[STR_ITEM_NAME])?;
    if id == hash {
        return buy_popup_show_pair(
            c,
            this,
            widget,
            buy::INFO + info::NAME_TYPE,
            buy::INFO + info::NAME_VALUE,
        );
    }
    hash = call(c, STR_HASH, &[STR_QUESTION])?;
    if id == hash {
        return buy_popup_show_pair(
            c,
            this,
            widget,
            buy::INFO + info::TEXT_TYPE,
            buy::INFO + info::TEXT_VALUE,
        );
    }
    hash = call(c, STR_HASH, &[STR_COST_ANSWER])?;
    if id == hash {
        return buy_popup_show_price(c, this, widget, buy::INFO + info::COST);
    }
    hash = call(c, STR_HASH, &[STR_HAVE_ANSWER])?;
    if id == hash {
        return buy_popup_show_price(c, this, widget, buy::INFO + info::MONEY);
    }
    hash = call(c, STR_HASH, &[STR_CREDITS_REMAIN])?;
    if id == hash {
        let credit = rd(c, this, buy::INFO + info::CREDIT);
        if (credit as i64) <= 0 {
            return Ok(hash);
        }
        // `sprintf(buf, "%d", credit)` into a 16-byte scratch buffer of the old frame.
        return lend(c, 0x50, |c, buffer| -> Ret {
            call(c, SPRINTF, &[sx(buffer), FMT_INT, credit])?;
            call(c, TEXT_SET_STRING, &[widget, sx(buffer)])
        });
    }
    hash = call(c, STR_HASH, &[STR_GROUP_CREDIT])?;
    if id == hash {
        let credit = rd(c, this, buy::INFO + info::CREDIT);
        if (credit as i64) > 0 {
            return Ok(credit);
        }
        return vcall(c, widget, WIDGET_VTABLE, WIDGET_SET_VISIBLE, &[0]);
    }
    hash = call(c, STR_HASH, &[STR_GROUP_CASH])?;
    if id == hash {
        let credit = rd(c, this, buy::INFO + info::CREDIT);
        if (credit as i64) <= 0 {
            return Ok(credit);
        }
        return vcall(c, widget, WIDGET_VTABLE, WIDGET_SET_VISIBLE, &[0]);
    }
    Ok(hash)
}

/// `cUIStateBuyPopup::OnWidgetNotify(_, key)` (0x1caed8): the occlusion key class.
pub fn buy_popup_on_widget_notify(_c: &mut Cpu, key: u64) -> u64 {
    if key < 10 {
        if key < 7 { 0x101 } else { 0x100 }
    } else {
        0x101
    }
}

/// `cUIStateBuyPopup::OnWidgetAction(item, event)` (0x1caf00): event 5 on the "yes" button sets
/// the answer flag. `None`: `v0` is left alone (no item); any other event leaves 5 in `v0`.
pub fn buy_popup_on_widget_action(
    c: &mut Cpu,
    this: u64,
    item: u64,
    event: u64,
) -> Result<Option<u64>, Unwound> {
    if item == 0 {
        return Ok(None);
    }
    if event != 5 {
        return Ok(Some(5));
    }
    let id = rd(c, item, 0x38);
    let hash = call(c, STR_HASH, &[STR_YES])?;
    if id != hash {
        wr(c, this, buy::ANSWER, 0);
        return Ok(Some(hash));
    }
    wr(c, this, buy::ANSWER, 1);
    Ok(Some(1))
}

pub fn buy_popup_reset_params_a(c: &mut Cpu) {
    adapt(c, buy_popup_reset_params_a_entry)
}

fn buy_popup_reset_params_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let block = a.d(0);
    Ok(Out::raw(buy_popup_reset_params(c, block)?))
}

pub fn buy_popup_set_song_credit_params_a(c: &mut Cpu) {
    adapt(c, buy_popup_set_song_credit_params_a_entry)
}

fn buy_popup_set_song_credit_params_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let block = a.d(0);
    let song = a.d(1);
    let credit = a.d(2);
    Ok(Out::raw(buy_popup_set_song_credit_params(
        c, block, song, credit,
    )?))
}

pub fn buy_popup_set_music_track_params_a(c: &mut Cpu) {
    adapt(c, buy_popup_set_music_track_params_a_entry)
}

fn buy_popup_set_music_track_params_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let block = a.d(0);
    let name = a.d(1);
    let cost = a.d(2);
    let money = a.d(3);
    Ok(Out::raw(buy_popup_set_music_track_params(
        c, block, name, cost, money,
    )?))
}

pub fn buy_popup_set_item_params_a(c: &mut Cpu) {
    adapt(c, buy_popup_set_item_params_a_entry)
}

fn buy_popup_set_item_params_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let block = a.d(0);
    let name = a.d(1);
    let cost = a.d(2);
    let money = a.d(3);
    Ok(Out::raw(buy_popup_set_item_params(
        c, block, name, cost, money,
    )?))
}

pub fn buy_popup_set_reward_item_params_a(c: &mut Cpu) {
    adapt(c, buy_popup_set_reward_item_params_a_entry)
}

fn buy_popup_set_reward_item_params_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let block = a.d(0);
    let kind = a.d(1);
    let name = a.d(2);
    let cost = a.d(3);
    let money = a.d(4);
    Ok(Out::raw(buy_popup_set_reward_item_params(
        c, block, kind, name, cost, money,
    )?))
}

pub fn buy_popup_set_uber_trick_params_a(c: &mut Cpu) {
    adapt(c, buy_popup_set_uber_trick_params_a_entry)
}

fn buy_popup_set_uber_trick_params_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let trick = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(buy_popup_set_uber_trick_params(
        c, this, trick, a2, a3,
    )?))
}

pub fn buy_popup_set_attrib_params_a(c: &mut Cpu) {
    adapt(c, buy_popup_set_attrib_params_a_entry)
}

fn buy_popup_set_attrib_params_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(buy_popup_set_attrib_params(c, this, a2, a3)?))
}

pub fn buy_popup_ctor_a(c: &mut Cpu) {
    adapt(c, buy_popup_ctor_a_entry)
}

fn buy_popup_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let engine = a.d(1);
    let owner = a.d(2);
    let index = a.d(3);
    Ok(Out::raw(buy_popup_ctor(c, this, engine, owner, index)?))
}

pub fn buy_popup_ctor_2_a(c: &mut Cpu) {
    adapt(c, buy_popup_ctor_2_a_entry)
}

fn buy_popup_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(buy_popup_ctor_2(c, this)?))
}

pub fn buy_popup_dtor_a(c: &mut Cpu) {
    adapt(c, buy_popup_dtor_a_entry)
}

fn buy_popup_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    Ok(Out::raw(buy_popup_dtor(c, this, flags)?))
}

pub fn buy_popup_set_song_credit_params_thunk_a(c: &mut Cpu) {
    adapt(c, buy_popup_set_song_credit_params_thunk_a_entry)
}

fn buy_popup_set_song_credit_params_thunk_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let song = a.d(1);
    let credit = a.d(2);
    Ok(Out::raw(buy_popup_set_song_credit_params_thunk(
        c, this, song, credit,
    )?))
}

pub fn buy_popup_set_music_track_params_thunk_a(c: &mut Cpu) {
    adapt(c, buy_popup_set_music_track_params_thunk_a_entry)
}

fn buy_popup_set_music_track_params_thunk_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(buy_popup_set_music_track_params_thunk(
        c, this, a1, a2, a3,
    )?))
}

pub fn buy_popup_set_reward_item_params_thunk_a(c: &mut Cpu) {
    adapt(c, buy_popup_set_reward_item_params_thunk_a_entry)
}

fn buy_popup_set_reward_item_params_thunk_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    let a4 = a.d(4);
    Ok(Out::raw(buy_popup_set_reward_item_params_thunk(
        c, this, a1, a2, a3, a4,
    )?))
}

pub fn buy_popup_init_a(c: &mut Cpu) {
    adapt(c, buy_popup_init_a_entry)
}

fn buy_popup_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(buy_popup_init(c, this)?))
}

pub fn buy_popup_on_widget_created_a(c: &mut Cpu) {
    adapt(c, buy_popup_on_widget_created_a_entry)
}

fn buy_popup_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    Ok(Out::raw(buy_popup_on_widget_created(c, this, widget)?))
}

pub fn buy_popup_on_widget_notify_a(c: &mut Cpu) {
    adapt(c, buy_popup_on_widget_notify_a_entry)
}

fn buy_popup_on_widget_notify_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let key = a.d(2);
    Ok(Out::raw(buy_popup_on_widget_notify(c, key)))
}

pub fn buy_popup_on_widget_action_a(c: &mut Cpu) {
    adapt(c, buy_popup_on_widget_action_a_entry)
}

fn buy_popup_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let item = a.d(1);
    let event = a.d(2);
    Ok(buy_popup_on_widget_action(c, this, item, event)?.map_or(Out::VOID, Out::raw))
}

// ---------------------------------------------------------------------------------------------
// Small front-end states: constructors, destructors and thunks.

pub const RULE_SELECT_VTABLE: u64 = 0x0046_b090;
pub const NET_SSX_WORLD_VTABLE: u64 = 0x0046_aa18;
pub const REWARD_GALLERY_VTABLE: u64 = 0x0046_a3c8;
pub const REWARD_GALLERY_TOYS_VTABLE: u64 = 0x0046_9c48;
pub const PREVIEW_REWARD_VTABLE: u64 = 0x0046_99f8;
pub const MOUNTAIN_ROOM_VTABLE: u64 = 0x0046_9858;
pub const MP_CIRCUIT_VTABLE: u64 = 0x0046_9178;
pub const SELECT_PERSONA_VTABLE: u64 = 0x0046_8f50;
pub const CHALLENGE_RECEIVED_VTABLE: u64 = 0x0046_8d20;
pub const FEUISOUND_VTABLE: u64 = 0x0046_dd60;
pub const UI_INPUT_BASE_VTABLE: u64 = 0x0046_dba8;
pub const MESSAGE_CENTER_BASE_VTABLE: u64 = 0x0047_4e08;
pub const MESSAGE_CENTER_VTABLE: u64 = 0x0047_4318;
pub const PEAK_RESULTS_VTABLE: u64 = 0x0047_3ed8;
pub const REWARD_GALLERY_NOP: u32 = 0x001d_fac8;
pub const REWARD_GALLERY_RELEASE_TEXTURES: u32 = 0x001d_00c0;
/// `cFEStateChallengeReceivedPopup`: the `cBXString` at `+0x6d0`, the owner at `+0x20`.
pub const CHALLENGE_NAME: u32 = 0x6d0;
pub const CHALLENGE_OWNER: u32 = 0x20;
pub const CHALLENGE_OWNER_CLOSE_SLOT: u32 = 0x100;
pub const GP_CHALLENGE_WORD: i32 = 0xda0;
/// `cFEStateMountainRoom::+0x48`: the widget `HideWidget48` hides.
pub const MOUNTAIN_ROOM_WIDGET: u32 = 0x48;

/// The constructor of a state over `cUIState::cUIState(this, 0)`: the class vtable at `+8`.
fn ui_state_ctor_2_with(c: &mut Cpu, this: u64, vtable: u64) -> Ret {
    call(c, UI_STATE_CTOR_2, &[this, 0])?;
    wr(c, this, state::VTABLE, vtable);
    Ok(this)
}

/// The constructor of a net state over `NetFEState::NetFEState(this, 0, 0)`.
fn net_state_ctor_2_with(c: &mut Cpu, this: u64, vtable: u64) -> Ret {
    call(c, NETFE_CTOR, &[this, 0, 0])?;
    wr(c, this, state::VTABLE, vtable);
    Ok(this)
}

/// A destructor that restores `vtable`, then runs the base destructor `base(this, flags)`.
fn state_dtor_with(c: &mut Cpu, this: u64, flags: u64, vtable: u64, base: u32) -> Ret {
    wr(c, this, state::VTABLE, vtable);
    call(c, base, &[this, flags])
}

/// `cFEStateRuleSelect::cFEStateRuleSelect()` (0x1df3e0).
pub fn rule_select_ctor_2(c: &mut Cpu, this: u64) -> Ret {
    ui_state_ctor_2_with(c, this, RULE_SELECT_VTABLE)
}

/// `cFEStateRuleSelect::~cFEStateRuleSelect(flags)` (0x1df418).
pub fn rule_select_dtor(c: &mut Cpu, this: u64, flags: u64) -> Ret {
    state_dtor_with(c, this, flags, BASE_STATE_VTABLE, UI_STATE_DTOR)
}

/// `cFEStateNetSSXWorld::cFEStateNetSSXWorld()` (0x1df6a8).
pub fn net_ssx_world_ctor_2(c: &mut Cpu, this: u64) -> Ret {
    net_state_ctor_2_with(c, this, NET_SSX_WORLD_VTABLE)
}

/// `cFEStateNetSSXWorld::~cFEStateNetSSXWorld(flags)` (0x1df6e8).
pub fn net_ssx_world_dtor(c: &mut Cpu, this: u64, flags: u64) -> Ret {
    state_dtor_with(c, this, flags, NET_SSX_WORLD_VTABLE, NETFE_DTOR)
}

/// `cFEStateRewardGallery::cFEStateRewardGallery()` (0x1df9d8).
pub fn reward_gallery_ctor_2(c: &mut Cpu, this: u64) -> Ret {
    ui_state_ctor_2_with(c, this, REWARD_GALLERY_VTABLE)
}

/// The shared destructor of the reward-gallery states: the base vtable, the (empty) `v29`
/// virtual, the textures, then the `cUIState` destructor.
fn reward_gallery_dtor_with(c: &mut Cpu, this: u64, flags: u64) -> Ret {
    wr(c, this, state::VTABLE, REWARD_GALLERY_VTABLE);
    call(c, REWARD_GALLERY_NOP, &[this, flags])?;
    call(c, REWARD_GALLERY_RELEASE_TEXTURES, &[this])?;
    wr(c, this, state::VTABLE, BASE_STATE_VTABLE);
    call(c, UI_STATE_DTOR, &[this, flags])
}

/// `cFEStateRewardGallery::~cFEStateRewardGallery(flags)` (0x1dfa10).
pub fn reward_gallery_dtor(c: &mut Cpu, this: u64, flags: u64) -> Ret {
    reward_gallery_dtor_with(c, this, flags)
}

/// `cFEStateRewardGalleryToys::cFEStateRewardGalleryToys()` (0x1dfe30).
pub fn reward_gallery_toys_ctor_2(c: &mut Cpu, this: u64) -> Ret {
    ui_state_ctor_2_with(c, this, REWARD_GALLERY_TOYS_VTABLE)
}

/// `cFEStateRewardGalleryToys::~cFEStateRewardGalleryToys(flags)` (0x1dfe68): it stores the
/// base gallery's vtable (not its own) before the shared teardown.
pub fn reward_gallery_toys_dtor(c: &mut Cpu, this: u64, flags: u64) -> Ret {
    reward_gallery_dtor_with(c, this, flags)
}

/// `cFEStatePreviewReward::cFEStatePreviewReward()` (0x1dffd0).
pub fn preview_reward_ctor_2(c: &mut Cpu, this: u64) -> Ret {
    ui_state_ctor_2_with(c, this, PREVIEW_REWARD_VTABLE)
}

/// `cFEStateMountainRoom::cFEStateMountainRoom()` (0x1e0098).
pub fn mountain_room_ctor_2(c: &mut Cpu, this: u64) -> Ret {
    ui_state_ctor_2_with(c, this, MOUNTAIN_ROOM_VTABLE)
}

/// `cFEStateMountainRoom::HideWidget48()` (0x1e00e0): `widget->setVisible(0)`.
pub fn mountain_room_hide_widget48(c: &mut Cpu, this: u64) -> Ret {
    let widget = rd(c, this, MOUNTAIN_ROOM_WIDGET);
    vcall(c, widget, WIDGET_VTABLE, WIDGET_SET_VISIBLE, &[0])
}

/// `cFEStateMPCircuit::cFEStateMPCircuit()` (0x1e0820).
pub fn mp_circuit_ctor_2(c: &mut Cpu, this: u64) -> Ret {
    ui_state_ctor_2_with(c, this, MP_CIRCUIT_VTABLE)
}

/// `cFEStateMPCircuit::~cFEStateMPCircuit(flags)` (0x1e0858).
pub fn mp_circuit_dtor(c: &mut Cpu, this: u64, flags: u64) -> Ret {
    state_dtor_with(c, this, flags, BASE_STATE_VTABLE, UI_STATE_DTOR)
}

/// `cFEStateSelectPersona::cFEStateSelectPersona()` (0x1e08d8).
pub fn select_persona_ctor_2(c: &mut Cpu, this: u64) -> Ret {
    net_state_ctor_2_with(c, this, SELECT_PERSONA_VTABLE)
}

/// `cFEStateSelectPersona::~cFEStateSelectPersona(flags)` (0x1e0918).
pub fn select_persona_dtor(c: &mut Cpu, this: u64, flags: u64) -> Ret {
    state_dtor_with(c, this, flags, SELECT_PERSONA_VTABLE, NETFE_DTOR)
}

/// `cFEStateChallengeReceivedPopup::cFEStateChallengeReceivedPopup()` (0x1e0a08).
pub fn challenge_received_popup_ctor_2(c: &mut Cpu, this: u64) -> Ret {
    call(c, NETFE_CTOR, &[this, 0, 0])?;
    let word = gword(c, GP_CHALLENGE_WORD);
    wr(c, this, state::VTABLE, CHALLENGE_RECEIVED_VTABLE);
    wr(c, this, CHALLENGE_NAME, word);
    Ok(this)
}

/// `cFEStateChallengeReceivedPopup::~cFEStateChallengeReceivedPopup(flags)` (0x1e0a50): ask the
/// owner to close (virtual slot 0x100), destroy the `cBXString`, run the net state's destructor.
pub fn challenge_received_popup_dtor(c: &mut Cpu, this: u64, flags: u64) -> Ret {
    wr(c, this, state::VTABLE, CHALLENGE_RECEIVED_VTABLE);
    let owner = rd(c, this, CHALLENGE_OWNER);
    vcall(c, owner, WIDGET_VTABLE, CHALLENGE_OWNER_CLOSE_SLOT, &[])?;
    call(c, BX_STRING_DTOR, &[offset_of(this, CHALLENGE_NAME), 2])?;
    call(c, NETFE_DTOR, &[this, flags])
}

/// `FEUISound::~FEUISound(flags)` (0x1e0740): the vtable at `+0`, `delete this` when bit 0 of
/// `flags` is set. `v0` is the vtable when nothing is deleted.
pub fn feui_sound_v01(c: &mut Cpu, this: u64, flags: u64) -> Ret {
    wr(c, this, 0, FEUISOUND_VTABLE);
    if flags & 1 != 0 {
        return call(c, OPERATOR_DELETE, &[this, flags & 1]);
    }
    Ok(FEUISOUND_VTABLE)
}

/// `UIInputBase::~UIInputBase(flags)` (0x1e1108).
pub fn ui_input_base_dtor(c: &mut Cpu, this: u64, flags: u64) -> Ret {
    wr(c, this, state::VTABLE, UI_INPUT_BASE_VTABLE);
    if flags & 1 != 0 {
        return call(c, OPERATOR_DELETE, &[this, flags & 1]);
    }
    Ok(UI_INPUT_BASE_VTABLE)
}

/// `UIInputBase::v39(out, value)` (0x1dccf8): `*out = value`.
pub fn ui_input_base_v39(c: &mut Cpu, out: u64, value: u64) {
    c.sw(out as u32, value);
}

/// `UIInputBase::SetPort(port)` (0x1e1298): the port byte at `+4`.
pub fn ui_input_base_set_port(c: &mut Cpu, this: u64, port: u64) {
    c.sb(at(this, 4), port);
}

/// `cFEStateRewardGalleryToys::GetItemRecord(index)` (0x1dfec8): the table word at
/// `this + 4 * index + 0xa28`.
pub fn reward_gallery_toys_get_item_record(c: &mut Cpu, this: u64, index: u64) -> u64 {
    let scaled = sx((index as u32) << 2);
    let entry = sx((this as u32).wrapping_add(scaled as u32));
    c.lw(at(entry, 0xa28))
}

/// `cFEStateRewardGalleryToys::GetItemPrice(item)` (0x1dfed8): ten times the (positive) price.
pub fn reward_gallery_toys_get_item_price(c: &mut Cpu, _this: u64, item: u64) -> u64 {
    let price = c.lh(at(item, 0xc));
    if (price as i64) > 0 {
        return sx((price as u32).wrapping_mul(10));
    }
    price
}

/// `cFEStateRewardGalleryToys::GetItemField0E(item)` (0x1dfef0): the signed byte at `+0xe`.
pub fn reward_gallery_toys_get_item_field0_e(c: &mut Cpu, _this: u64, item: u64) -> u64 {
    c.lb(at(item, 0xe))
}

/// `cFEStateRewardGalleryToys::GetItemName(item)` (0x1dfef8): the word at `+0`.
pub fn reward_gallery_toys_get_item_name(c: &mut Cpu, _this: u64, item: u64) -> u64 {
    c.lw(at(item, 0))
}

/// `OVScreenPeakChallengeResults::OnWidgetNotify(_, key)` (0x1e8e98).
pub fn peak_results_on_widget_notify(_c: &mut Cpu, key: u64) -> u64 {
    if key == 6 { 0x101 } else { 0 }
}

/// `OVScreenPeakChallengeResults::Update()` (0x1e8e70): `0x20e900(this)`.
pub fn peak_results_update(c: &mut Cpu, this: u64) -> Ret {
    call(c, 0x0020_e900, &[this])
}

/// `OVScreenPeakChallengeResults::OnWidgetAction(item, event)` (0x1e8ea8): a press (event 5) on
/// an item remembers its id (`+0x18`) in the pending-selection globals. `v0` is 5 without an
/// item, else 1.
pub fn peak_results_on_widget_action(c: &mut Cpu, item: u64, event: u64) -> u64 {
    if item == 0 {
        return 5;
    }
    if event != 5 {
        return 1;
    }
    let id = rd(c, item, 0x18);
    let flag = global(c, -0x9f4);
    c.sw(flag, 1);
    let selected = global(c, -0x9f0);
    c.sw(selected, id);
    1
}

/// `OVScreenPeakChallengeResults::OnActivate()` (0x1e8ed0): the base activation, then the sound
/// manager's `0xe`.
pub fn peak_results_on_activate(c: &mut Cpu, this: u64) -> Ret {
    call(c, 0x0039_e4c0, &[this])?;
    let manager = call(c, 0x0028_b180, &[])?;
    call(c, 0x0029_4f78, &[manager, 0xe])
}

/// `OVScreenMessageCenter::~OVScreenMessageCenter(flags)` (0x21cae0).
pub fn message_center_dtor(c: &mut Cpu, this: u64, flags: u64) -> Ret {
    state_dtor_with(c, this, flags, MESSAGE_CENTER_BASE_VTABLE, UI_STATE_DTOR)
}

/// `OVScreenPeakChallengeResults::~OVScreenPeakChallengeResults(flags)` (0x21ce00).
pub fn peak_results_dtor(c: &mut Cpu, this: u64, flags: u64) -> Ret {
    state_dtor_with(c, this, flags, MESSAGE_CENTER_BASE_VTABLE, UI_STATE_DTOR)
}

/// `OVScreenPeakChallengeResults::OVScreenPeakChallengeResults(engine, a2)` (0x21ce28).
pub fn peak_results_ctor(c: &mut Cpu, this: u64, engine: u64, a2: u64) -> Ret {
    call(c, UI_STATE_CTOR_2, &[this, engine])?;
    wr(c, this, 0x98, a2);
    wr(c, this, 0x48, 0);
    wr(c, this, state::VTABLE, MESSAGE_CENTER_BASE_VTABLE);
    wr(c, this, 0x4c, 0);
    wr(c, this, 0x54, 0);
    let sprite = c.lhu(0x004a_2088);
    wr(c, this, state::VTABLE, PEAK_RESULTS_VTABLE);
    c.sh(at(this, 0x58), sprite);
    Ok(this)
}

pub fn rule_select_ctor_2_a(c: &mut Cpu) {
    adapt(c, rule_select_ctor_2_a_entry)
}

fn rule_select_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(rule_select_ctor_2(c, this)?))
}

pub fn rule_select_dtor_a(c: &mut Cpu) {
    adapt(c, rule_select_dtor_a_entry)
}

fn rule_select_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    Ok(Out::raw(rule_select_dtor(c, this, flags)?))
}

pub fn net_ssx_world_ctor_2_a(c: &mut Cpu) {
    adapt(c, net_ssx_world_ctor_2_a_entry)
}

fn net_ssx_world_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(net_ssx_world_ctor_2(c, this)?))
}

pub fn net_ssx_world_dtor_a(c: &mut Cpu) {
    adapt(c, net_ssx_world_dtor_a_entry)
}

fn net_ssx_world_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    Ok(Out::raw(net_ssx_world_dtor(c, this, flags)?))
}

pub fn reward_gallery_ctor_2_a(c: &mut Cpu) {
    adapt(c, reward_gallery_ctor_2_a_entry)
}

fn reward_gallery_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(reward_gallery_ctor_2(c, this)?))
}

pub fn reward_gallery_dtor_a(c: &mut Cpu) {
    adapt(c, reward_gallery_dtor_a_entry)
}

fn reward_gallery_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    Ok(Out::raw(reward_gallery_dtor(c, this, flags)?))
}

pub fn reward_gallery_toys_ctor_2_a(c: &mut Cpu) {
    adapt(c, reward_gallery_toys_ctor_2_a_entry)
}

fn reward_gallery_toys_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(reward_gallery_toys_ctor_2(c, this)?))
}

pub fn reward_gallery_toys_dtor_a(c: &mut Cpu) {
    adapt(c, reward_gallery_toys_dtor_a_entry)
}

fn reward_gallery_toys_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    Ok(Out::raw(reward_gallery_toys_dtor(c, this, flags)?))
}

pub fn preview_reward_ctor_2_a(c: &mut Cpu) {
    adapt(c, preview_reward_ctor_2_a_entry)
}

fn preview_reward_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(preview_reward_ctor_2(c, this)?))
}

pub fn mountain_room_ctor_2_a(c: &mut Cpu) {
    adapt(c, mountain_room_ctor_2_a_entry)
}

fn mountain_room_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(mountain_room_ctor_2(c, this)?))
}

pub fn mountain_room_hide_widget48_a(c: &mut Cpu) {
    adapt(c, mountain_room_hide_widget48_a_entry)
}

fn mountain_room_hide_widget48_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(mountain_room_hide_widget48(c, this)?))
}

pub fn mp_circuit_ctor_2_a(c: &mut Cpu) {
    adapt(c, mp_circuit_ctor_2_a_entry)
}

fn mp_circuit_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(mp_circuit_ctor_2(c, this)?))
}

pub fn mp_circuit_dtor_a(c: &mut Cpu) {
    adapt(c, mp_circuit_dtor_a_entry)
}

fn mp_circuit_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    Ok(Out::raw(mp_circuit_dtor(c, this, flags)?))
}

pub fn select_persona_ctor_2_a(c: &mut Cpu) {
    adapt(c, select_persona_ctor_2_a_entry)
}

fn select_persona_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(select_persona_ctor_2(c, this)?))
}

pub fn select_persona_dtor_a(c: &mut Cpu) {
    adapt(c, select_persona_dtor_a_entry)
}

fn select_persona_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    Ok(Out::raw(select_persona_dtor(c, this, flags)?))
}

pub fn challenge_received_popup_ctor_2_a(c: &mut Cpu) {
    adapt(c, challenge_received_popup_ctor_2_a_entry)
}

fn challenge_received_popup_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(challenge_received_popup_ctor_2(c, this)?))
}

pub fn challenge_received_popup_dtor_a(c: &mut Cpu) {
    adapt(c, challenge_received_popup_dtor_a_entry)
}

fn challenge_received_popup_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    Ok(Out::raw(challenge_received_popup_dtor(c, this, flags)?))
}

pub fn feui_sound_v01_a(c: &mut Cpu) {
    adapt(c, feui_sound_v01_a_entry)
}

fn feui_sound_v01_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    Ok(Out::raw(feui_sound_v01(c, this, flags)?))
}

pub fn ui_input_base_dtor_a(c: &mut Cpu) {
    adapt(c, ui_input_base_dtor_a_entry)
}

fn ui_input_base_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    Ok(Out::raw(ui_input_base_dtor(c, this, flags)?))
}

pub fn ui_input_base_v39_a(c: &mut Cpu) {
    adapt(c, ui_input_base_v39_a_entry)
}

fn ui_input_base_v39_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let out = a.d(0);
    let value = a.d(1);
    ui_input_base_v39(c, out, value);
    Ok(Out::VOID)
}

pub fn ui_input_base_set_port_a(c: &mut Cpu) {
    adapt(c, ui_input_base_set_port_a_entry)
}

fn ui_input_base_set_port_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let port = a.d(1);
    ui_input_base_set_port(c, this, port);
    Ok(Out::VOID)
}

pub fn reward_gallery_toys_get_item_record_a(c: &mut Cpu) {
    adapt(c, reward_gallery_toys_get_item_record_a_entry)
}

fn reward_gallery_toys_get_item_record_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let index = a.d(1);
    Ok(Out::raw(reward_gallery_toys_get_item_record(
        c, this, index,
    )))
}

pub fn reward_gallery_toys_get_item_price_a(c: &mut Cpu) {
    adapt(c, reward_gallery_toys_get_item_price_a_entry)
}

fn reward_gallery_toys_get_item_price_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let item = a.d(1);
    Ok(Out::raw(reward_gallery_toys_get_item_price(c, this, item)))
}

pub fn reward_gallery_toys_get_item_field0_e_a(c: &mut Cpu) {
    adapt(c, reward_gallery_toys_get_item_field0_e_a_entry)
}

fn reward_gallery_toys_get_item_field0_e_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let item = a.d(1);
    Ok(Out::raw(reward_gallery_toys_get_item_field0_e(
        c, this, item,
    )))
}

pub fn reward_gallery_toys_get_item_name_a(c: &mut Cpu) {
    adapt(c, reward_gallery_toys_get_item_name_a_entry)
}

fn reward_gallery_toys_get_item_name_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let item = a.d(1);
    Ok(Out::raw(reward_gallery_toys_get_item_name(c, this, item)))
}

pub fn peak_results_on_widget_notify_a(c: &mut Cpu) {
    adapt(c, peak_results_on_widget_notify_a_entry)
}

fn peak_results_on_widget_notify_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let key = a.d(2);
    Ok(Out::raw(peak_results_on_widget_notify(c, key)))
}

pub fn peak_results_update_a(c: &mut Cpu) {
    adapt(c, peak_results_update_a_entry)
}

fn peak_results_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(peak_results_update(c, this)?))
}

pub fn peak_results_on_widget_action_a(c: &mut Cpu) {
    adapt(c, peak_results_on_widget_action_a_entry)
}

fn peak_results_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let item = a.d(1);
    let event = a.d(2);
    Ok(Out::raw(peak_results_on_widget_action(c, item, event)))
}

pub fn peak_results_on_activate_a(c: &mut Cpu) {
    adapt(c, peak_results_on_activate_a_entry)
}

fn peak_results_on_activate_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(peak_results_on_activate(c, this)?))
}

pub fn message_center_dtor_a(c: &mut Cpu) {
    adapt(c, message_center_dtor_a_entry)
}

fn message_center_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    Ok(Out::raw(message_center_dtor(c, this, flags)?))
}

pub fn peak_results_dtor_a(c: &mut Cpu) {
    adapt(c, peak_results_dtor_a_entry)
}

fn peak_results_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    Ok(Out::raw(peak_results_dtor(c, this, flags)?))
}

pub fn peak_results_ctor_a(c: &mut Cpu) {
    adapt(c, peak_results_ctor_a_entry)
}

fn peak_results_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let engine = a.d(1);
    let a2 = a.d(2);
    Ok(Out::raw(peak_results_ctor(c, this, engine, a2)?))
}

// ---------------------------------------------------------------------------------------------
// Constant leaves: virtual stubs whose body is `jr ra` with a constant (or nothing) in `v0`/`f0`.

/// `cFEStateRewardGallery_GetIconPath` (0x001dfa88): returns 0.
pub fn c_fe_state_reward_gallery_get_icon_path(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn c_fe_state_reward_gallery_get_icon_path_a(c: &mut Cpu) {
    adapt(c, c_fe_state_reward_gallery_get_icon_path_a_entry)
}

fn c_fe_state_reward_gallery_get_icon_path_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(c_fe_state_reward_gallery_get_icon_path(c, this)))
}

/// `cFEStateRewardGallery_v27` (0x001dfaa8): returns 0.
pub fn c_fe_state_reward_gallery_v27(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn c_fe_state_reward_gallery_v27_a(c: &mut Cpu) {
    adapt(c, c_fe_state_reward_gallery_v27_a_entry)
}

fn c_fe_state_reward_gallery_v27_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(c_fe_state_reward_gallery_v27(c, this)))
}

/// `cFEStateRewardGallery_GetItemRecord` (0x001dfad0): returns 0.
pub fn c_fe_state_reward_gallery_get_item_record(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn c_fe_state_reward_gallery_get_item_record_a(c: &mut Cpu) {
    adapt(c, c_fe_state_reward_gallery_get_item_record_a_entry)
}

fn c_fe_state_reward_gallery_get_item_record_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(c_fe_state_reward_gallery_get_item_record(c, this)))
}

/// `cFEStateRewardGallery_GetItemPrice` (0x001dfad8): returns 0.
pub fn c_fe_state_reward_gallery_get_item_price(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn c_fe_state_reward_gallery_get_item_price_a(c: &mut Cpu) {
    adapt(c, c_fe_state_reward_gallery_get_item_price_a_entry)
}

fn c_fe_state_reward_gallery_get_item_price_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(c_fe_state_reward_gallery_get_item_price(c, this)))
}

/// `cFEStateRewardGallery_GetItemField0E` (0x001dfae0): returns 0.
pub fn c_fe_state_reward_gallery_get_item_field0_e(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn c_fe_state_reward_gallery_get_item_field0_e_a(c: &mut Cpu) {
    adapt(c, c_fe_state_reward_gallery_get_item_field0_e_a_entry)
}

fn c_fe_state_reward_gallery_get_item_field0_e_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(c_fe_state_reward_gallery_get_item_field0_e(
        c, this,
    )))
}

/// `cFEStateRewardGallery_GetItemName` (0x001dfae8): returns 0.
pub fn c_fe_state_reward_gallery_get_item_name(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn c_fe_state_reward_gallery_get_item_name_a(c: &mut Cpu) {
    adapt(c, c_fe_state_reward_gallery_get_item_name_a_entry)
}

fn c_fe_state_reward_gallery_get_item_name_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(c_fe_state_reward_gallery_get_item_name(c, this)))
}

/// `cFEStateSelectPersona_v29` (0x001e0940): returns 0.
pub fn c_fe_state_select_persona_v29(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn c_fe_state_select_persona_v29_a(c: &mut Cpu) {
    adapt(c, c_fe_state_select_persona_v29_a_entry)
}

fn c_fe_state_select_persona_v29_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(c_fe_state_select_persona_v29(c, this)))
}

/// `UIInputBase_v02` (0x001e1138): returns 0.
pub fn ui_input_base_v02(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_v02_a(c: &mut Cpu) {
    adapt(c, ui_input_base_v02_a_entry)
}

fn ui_input_base_v02_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_v02(c, this)))
}

/// `UIInputBase_IsStart` (0x001e1140): returns 0.
pub fn ui_input_base_is_start(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_is_start_a(c: &mut Cpu) {
    adapt(c, ui_input_base_is_start_a_entry)
}

fn ui_input_base_is_start_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_is_start(c, this)))
}

/// `UIInputBase_IsSelect` (0x001e1148): returns 0.
pub fn ui_input_base_is_select(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_is_select_a(c: &mut Cpu) {
    adapt(c, ui_input_base_is_select_a_entry)
}

fn ui_input_base_is_select_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_is_select(c, this)))
}

/// `UIInputBase_IsNext` (0x001e1150): returns 0.
pub fn ui_input_base_is_next(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_is_next_a(c: &mut Cpu) {
    adapt(c, ui_input_base_is_next_a_entry)
}

fn ui_input_base_is_next_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_is_next(c, this)))
}

/// `UIInputBase_IsPrevious` (0x001e1158): returns 0.
pub fn ui_input_base_is_previous(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_is_previous_a(c: &mut Cpu) {
    adapt(c, ui_input_base_is_previous_a_entry)
}

fn ui_input_base_is_previous_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_is_previous(c, this)))
}

/// `UIInputBase_IsOption` (0x001e1160): returns 0.
pub fn ui_input_base_is_option(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_is_option_a(c: &mut Cpu) {
    adapt(c, ui_input_base_is_option_a_entry)
}

fn ui_input_base_is_option_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_is_option(c, this)))
}

/// `UIInputBase_IsMisc` (0x001e1168): returns 0.
pub fn ui_input_base_is_misc(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_is_misc_a(c: &mut Cpu) {
    adapt(c, ui_input_base_is_misc_a_entry)
}

fn ui_input_base_is_misc_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_is_misc(c, this)))
}

/// `UIInputBase_IsNextHeld` (0x001e1170): returns 0.
pub fn ui_input_base_is_next_held(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_is_next_held_a(c: &mut Cpu) {
    adapt(c, ui_input_base_is_next_held_a_entry)
}

fn ui_input_base_is_next_held_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_is_next_held(c, this)))
}

/// `UIInputBase_IsPreviousHeld` (0x001e1178): returns 0.
pub fn ui_input_base_is_previous_held(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_is_previous_held_a(c: &mut Cpu) {
    adapt(c, ui_input_base_is_previous_held_a_entry)
}

fn ui_input_base_is_previous_held_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_is_previous_held(c, this)))
}

/// `UIInputBase_IsOptionHeld` (0x001e1180): returns 0.
pub fn ui_input_base_is_option_held(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_is_option_held_a(c: &mut Cpu) {
    adapt(c, ui_input_base_is_option_held_a_entry)
}

fn ui_input_base_is_option_held_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_is_option_held(c, this)))
}

/// `UIInputBase_IsMiscHeld` (0x001e1188): returns 0.
pub fn ui_input_base_is_misc_held(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_is_misc_held_a(c: &mut Cpu) {
    adapt(c, ui_input_base_is_misc_held_a_entry)
}

fn ui_input_base_is_misc_held_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_is_misc_held(c, this)))
}

/// `UIInputBase_IsNextReleased` (0x001e1190): returns 0.
pub fn ui_input_base_is_next_released(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_is_next_released_a(c: &mut Cpu) {
    adapt(c, ui_input_base_is_next_released_a_entry)
}

fn ui_input_base_is_next_released_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_is_next_released(c, this)))
}

/// `UIInputBase_IsPreviousReleased` (0x001e1198): returns 0.
pub fn ui_input_base_is_previous_released(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_is_previous_released_a(c: &mut Cpu) {
    adapt(c, ui_input_base_is_previous_released_a_entry)
}

fn ui_input_base_is_previous_released_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_is_previous_released(c, this)))
}

/// `UIInputBase_IsOptionReleased` (0x001e11a0): returns 0.
pub fn ui_input_base_is_option_released(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_is_option_released_a(c: &mut Cpu) {
    adapt(c, ui_input_base_is_option_released_a_entry)
}

fn ui_input_base_is_option_released_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_is_option_released(c, this)))
}

/// `UIInputBase_IsMiscReleased` (0x001e11a8): returns 0.
pub fn ui_input_base_is_misc_released(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_is_misc_released_a(c: &mut Cpu) {
    adapt(c, ui_input_base_is_misc_released_a_entry)
}

fn ui_input_base_is_misc_released_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_is_misc_released(c, this)))
}

/// `UIInputBase_IsUp` (0x001e11b0): returns 0.
pub fn ui_input_base_is_up(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_is_up_a(c: &mut Cpu) {
    adapt(c, ui_input_base_is_up_a_entry)
}

fn ui_input_base_is_up_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_is_up(c, this)))
}

/// `UIInputBase_IsDown` (0x001e11b8): returns 0.
pub fn ui_input_base_is_down(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_is_down_a(c: &mut Cpu) {
    adapt(c, ui_input_base_is_down_a_entry)
}

fn ui_input_base_is_down_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_is_down(c, this)))
}

/// `UIInputBase_IsLeft` (0x001e11c0): returns 0.
pub fn ui_input_base_is_left(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_is_left_a(c: &mut Cpu) {
    adapt(c, ui_input_base_is_left_a_entry)
}

fn ui_input_base_is_left_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_is_left(c, this)))
}

/// `UIInputBase_IsRight` (0x001e11c8): returns 0.
pub fn ui_input_base_is_right(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_is_right_a(c: &mut Cpu) {
    adapt(c, ui_input_base_is_right_a_entry)
}

fn ui_input_base_is_right_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_is_right(c, this)))
}

/// `UIInputBase_IsUpHeld` (0x001e11d0): returns 0.
pub fn ui_input_base_is_up_held(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_is_up_held_a(c: &mut Cpu) {
    adapt(c, ui_input_base_is_up_held_a_entry)
}

fn ui_input_base_is_up_held_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_is_up_held(c, this)))
}

/// `UIInputBase_IsDownHeld` (0x001e11d8): returns 0.
pub fn ui_input_base_is_down_held(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_is_down_held_a(c: &mut Cpu) {
    adapt(c, ui_input_base_is_down_held_a_entry)
}

fn ui_input_base_is_down_held_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_is_down_held(c, this)))
}

/// `UIInputBase_IsLeftHeld` (0x001e11e0): returns 0.
pub fn ui_input_base_is_left_held(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_is_left_held_a(c: &mut Cpu) {
    adapt(c, ui_input_base_is_left_held_a_entry)
}

fn ui_input_base_is_left_held_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_is_left_held(c, this)))
}

/// `UIInputBase_IsRightHeld` (0x001e11e8): returns 0.
pub fn ui_input_base_is_right_held(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_is_right_held_a(c: &mut Cpu) {
    adapt(c, ui_input_base_is_right_held_a_entry)
}

fn ui_input_base_is_right_held_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_is_right_held(c, this)))
}

/// `UIInputBase_IsRShift1` (0x001e11f0): returns 0.
pub fn ui_input_base_is_r_shift1(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_is_r_shift1_a(c: &mut Cpu) {
    adapt(c, ui_input_base_is_r_shift1_a_entry)
}

fn ui_input_base_is_r_shift1_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_is_r_shift1(c, this)))
}

/// `UIInputBase_IsRShift2` (0x001e11f8): returns 0.
pub fn ui_input_base_is_r_shift2(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_is_r_shift2_a(c: &mut Cpu) {
    adapt(c, ui_input_base_is_r_shift2_a_entry)
}

fn ui_input_base_is_r_shift2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_is_r_shift2(c, this)))
}

/// `UIInputBase_IsLShift1` (0x001e1200): returns 0.
pub fn ui_input_base_is_l_shift1(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_is_l_shift1_a(c: &mut Cpu) {
    adapt(c, ui_input_base_is_l_shift1_a_entry)
}

fn ui_input_base_is_l_shift1_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_is_l_shift1(c, this)))
}

/// `UIInputBase_IsLShift2` (0x001e1208): returns 0.
pub fn ui_input_base_is_l_shift2(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_is_l_shift2_a(c: &mut Cpu) {
    adapt(c, ui_input_base_is_l_shift2_a_entry)
}

fn ui_input_base_is_l_shift2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_is_l_shift2(c, this)))
}

/// `UIInputBase_IsRShift1Held` (0x001e1210): returns 0.
pub fn ui_input_base_is_r_shift1_held(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_is_r_shift1_held_a(c: &mut Cpu) {
    adapt(c, ui_input_base_is_r_shift1_held_a_entry)
}

fn ui_input_base_is_r_shift1_held_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_is_r_shift1_held(c, this)))
}

/// `UIInputBase_IsRShift2Held` (0x001e1218): returns 0.
pub fn ui_input_base_is_r_shift2_held(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_is_r_shift2_held_a(c: &mut Cpu) {
    adapt(c, ui_input_base_is_r_shift2_held_a_entry)
}

fn ui_input_base_is_r_shift2_held_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_is_r_shift2_held(c, this)))
}

/// `UIInputBase_IsLShift1Held` (0x001e1220): returns 0.
pub fn ui_input_base_is_l_shift1_held(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_is_l_shift1_held_a(c: &mut Cpu) {
    adapt(c, ui_input_base_is_l_shift1_held_a_entry)
}

fn ui_input_base_is_l_shift1_held_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_is_l_shift1_held(c, this)))
}

/// `UIInputBase_IsLShift2Held` (0x001e1228): returns 0.
pub fn ui_input_base_is_l_shift2_held(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_is_l_shift2_held_a(c: &mut Cpu) {
    adapt(c, ui_input_base_is_l_shift2_held_a_entry)
}

fn ui_input_base_is_l_shift2_held_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_is_l_shift2_held(c, this)))
}

/// `UIInputBase_IsCamZoom` (0x001e1230): returns 0.
pub fn ui_input_base_is_cam_zoom(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_is_cam_zoom_a(c: &mut Cpu) {
    adapt(c, ui_input_base_is_cam_zoom_a_entry)
}

fn ui_input_base_is_cam_zoom_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_is_cam_zoom(c, this)))
}

/// `UIInputBase_IsCamPan` (0x001e1238): returns 0.
pub fn ui_input_base_is_cam_pan(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_is_cam_pan_a(c: &mut Cpu) {
    adapt(c, ui_input_base_is_cam_pan_a_entry)
}

fn ui_input_base_is_cam_pan_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_is_cam_pan(c, this)))
}

/// `UIInputBase_IsCamRotate` (0x001e1240): returns 0.
pub fn ui_input_base_is_cam_rotate(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_is_cam_rotate_a(c: &mut Cpu) {
    adapt(c, ui_input_base_is_cam_rotate_a_entry)
}

fn ui_input_base_is_cam_rotate_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_is_cam_rotate(c, this)))
}

/// `UIInputBase_IsAnyButton` (0x001e1278): returns 0.
pub fn ui_input_base_is_any_button(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_is_any_button_a(c: &mut Cpu) {
    adapt(c, ui_input_base_is_any_button_a_entry)
}

fn ui_input_base_is_any_button_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_is_any_button(c, this)))
}

/// `UIInputBase_v41` (0x001e1280): returns 0.
pub fn ui_input_base_v41(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_v41_a(c: &mut Cpu) {
    adapt(c, ui_input_base_v41_a_entry)
}

fn ui_input_base_v41_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_v41(c, this)))
}

/// `UIInputBase_v42` (0x001e1288): returns 0.
pub fn ui_input_base_v42(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_v42_a(c: &mut Cpu) {
    adapt(c, ui_input_base_v42_a_entry)
}

fn ui_input_base_v42_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_v42(c, this)))
}

/// `UIInputBase_v43` (0x001e1290): returns 0.
pub fn ui_input_base_v43(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_v43_a(c: &mut Cpu) {
    adapt(c, ui_input_base_v43_a_entry)
}

fn ui_input_base_v43_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_v43(c, this)))
}

/// `UIInputBase_v45` (0x001e12a0): returns 0.
pub fn ui_input_base_v45(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ui_input_base_v45_a(c: &mut Cpu) {
    adapt(c, ui_input_base_v45_a_entry)
}

fn ui_input_base_v45_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ui_input_base_v45(c, this)))
}

/// `OVScreenPeakChallengeResults_HandleInput` (0x001e8e90): returns 0.
pub fn ov_screen_peak_challenge_results_handle_input(_c: &mut Cpu, _this: u64) -> u64 {
    0
}
pub fn ov_screen_peak_challenge_results_handle_input_a(c: &mut Cpu) {
    adapt(c, ov_screen_peak_challenge_results_handle_input_a_entry)
}

fn ov_screen_peak_challenge_results_handle_input_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(ov_screen_peak_challenge_results_handle_input(
        c, this,
    )))
}

/// `cFEStateRewardGallery_v26` (0x001dfaa0): returns 0xffff_ffff_ffff_ffff.
pub fn c_fe_state_reward_gallery_v26(_c: &mut Cpu, _this: u64) -> u64 {
    0xffff_ffff_ffff_ffff
}
pub fn c_fe_state_reward_gallery_v26_a(c: &mut Cpu) {
    adapt(c, c_fe_state_reward_gallery_v26_a_entry)
}

fn c_fe_state_reward_gallery_v26_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(c_fe_state_reward_gallery_v26(c, this)))
}

/// `cFEStateChallengeReceivedPopup_TransitionOut` (0x001e0ab8): returns 1.
pub fn c_fe_state_challenge_received_popup_transition_out(_c: &mut Cpu, _this: u64) -> u64 {
    1
}
pub fn c_fe_state_challenge_received_popup_transition_out_a(c: &mut Cpu) {
    adapt(
        c,
        c_fe_state_challenge_received_popup_transition_out_a_entry,
    )
}

fn c_fe_state_challenge_received_popup_transition_out_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(
        c_fe_state_challenge_received_popup_transition_out(c, this),
    ))
}

/// `cFEStateRewardGallery_InitButtons` (0x001dfac0): returns without touching `v0`.
pub fn c_fe_state_reward_gallery_init_buttons(_c: &mut Cpu, _this: u64) {}
pub fn c_fe_state_reward_gallery_init_buttons_a(c: &mut Cpu) {
    adapt(c, c_fe_state_reward_gallery_init_buttons_a_entry)
}

fn c_fe_state_reward_gallery_init_buttons_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    c_fe_state_reward_gallery_init_buttons(c, this);
    Ok(Out::VOID)
}

/// `cFEStateRewardGallery_v29` (0x001dfac8): returns without touching `v0`.
pub fn c_fe_state_reward_gallery_v29(_c: &mut Cpu, _this: u64) {}
pub fn c_fe_state_reward_gallery_v29_a(c: &mut Cpu) {
    adapt(c, c_fe_state_reward_gallery_v29_a_entry)
}

fn c_fe_state_reward_gallery_v29_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    c_fe_state_reward_gallery_v29(c, this);
    Ok(Out::VOID)
}

/// `FEUISound_v03` (0x001e0770): returns without touching `v0`.
pub fn feui_sound_v03(_c: &mut Cpu, _this: u64) {}
pub fn feui_sound_v03_a(c: &mut Cpu) {
    adapt(c, feui_sound_v03_a_entry)
}

fn feui_sound_v03_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    feui_sound_v03(c, this);
    Ok(Out::VOID)
}

/// `FEUISound_v04` (0x001e0778): returns without touching `v0`.
pub fn feui_sound_v04(_c: &mut Cpu, _this: u64) {}
pub fn feui_sound_v04_a(c: &mut Cpu) {
    adapt(c, feui_sound_v04_a_entry)
}

fn feui_sound_v04_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    feui_sound_v04(c, this);
    Ok(Out::VOID)
}

/// `cFEStateSelectPersona_v32` (0x001e0948): returns without touching `v0`.
pub fn c_fe_state_select_persona_v32(_c: &mut Cpu, _this: u64) {}
pub fn c_fe_state_select_persona_v32_a(c: &mut Cpu) {
    adapt(c, c_fe_state_select_persona_v32_a_entry)
}

fn c_fe_state_select_persona_v32_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    c_fe_state_select_persona_v32(c, this);
    Ok(Out::VOID)
}

/// `UIInputBase_PollUsbKeyboard` (0x001e12a8): returns without touching `v0`.
pub fn ui_input_base_poll_usb_keyboard(_c: &mut Cpu, _this: u64) {}
pub fn ui_input_base_poll_usb_keyboard_a(c: &mut Cpu) {
    adapt(c, ui_input_base_poll_usb_keyboard_a_entry)
}

fn ui_input_base_poll_usb_keyboard_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    ui_input_base_poll_usb_keyboard(c, this);
    Ok(Out::VOID)
}

/// `UIInputBase_GetCamZoom` (0x001e1248): the float result is 0.0 (`mtc1 zero, f0`).
pub fn ui_input_base_get_cam_zoom(_c: &mut Cpu, _this: u64) -> f32 {
    0.0
}
pub fn ui_input_base_get_cam_zoom_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    c.f[0] = ui_input_base_get_cam_zoom(c, this).to_bits();
    abi::ret(c);
}

/// `UIInputBase_GetCamPan` (0x001e1258): the float result is 0.0 (`mtc1 zero, f0`).
pub fn ui_input_base_get_cam_pan(_c: &mut Cpu, _this: u64) -> f32 {
    0.0
}
pub fn ui_input_base_get_cam_pan_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    c.f[0] = ui_input_base_get_cam_pan(c, this).to_bits();
    abi::ret(c);
}

/// `UIInputBase_GetCamRotate` (0x001e1268): the float result is 0.0 (`mtc1 zero, f0`).
pub fn ui_input_base_get_cam_rotate(_c: &mut Cpu, _this: u64) -> f32 {
    0.0
}
pub fn ui_input_base_get_cam_rotate_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    c.f[0] = ui_input_base_get_cam_rotate(c, this).to_bits();
    abi::ret(c);
}

// ---------------------------------------------------------------------------------------------
// OVScreenMessageCenter: the in-game message list (`cOVState_MESSAGECENTER`).

/// `OVScreenMessageCenter` fields. The five row tables are eight widget pointers each.
pub mod mc {
    pub const MODE: u32 = 0x18;
    pub const OWNER_ARG: u32 = 0x98;
    /// "UnreadMail<i>" icons.
    pub const ROW_UNREAD: u32 = 0x9c;
    /// "FAQIcon<i>" tint boxes.
    pub const ROW_ICON: u32 = 0xbc;
    /// "From<i>" sender names.
    pub const ROW_FROM: u32 = 0xdc;
    /// "Subject<i>" subject lines.
    pub const ROW_SUBJECT: u32 = 0xfc;
    /// "Number<i>" row numbers.
    pub const ROW_NUMBER: u32 = 0x11c;
    pub const TOTAL_LABEL: u32 = 0x13c;
    pub const UNREAD_LABEL: u32 = 0x140;
    pub const MENU: u32 = 0x144;
    pub const VIEW_BOX: u32 = 0x148;
    pub const BUTTON_A: u32 = 0x14c;
    pub const BUTTON_B: u32 = 0x150;
    pub const EMPTY_LABEL: u32 = 0x154;
    pub const BUTTON_LABEL: u32 = 0x158;
    pub const ARROW_UP: u32 = 0x15c;
    pub const ARROW_DOWN: u32 = 0x160;
    pub const TINT_CLOSED: u32 = 0x164;
    pub const TINT_OPEN: u32 = 0x168;
    pub const TINT_PLAIN: u32 = 0x16c;
    pub const DELETED: u32 = 0x170;
    pub const SCROLL: u32 = 0x174;
    pub const SCREEN: u32 = 0x17c;
    /// `cUIMenu` byte fields.
    pub const MENU_SELECTED: u32 = 0x95;
    pub const MENU_SCROLL: u32 = 0x98;
}

/// The popup item table (`0x18`-byte records) and the popup definition table (`0x14`-byte
/// records) the message list indexes by message id / definition index.
pub const POPUP_ITEMS: u32 = 0x004c_6c08;
pub const POPUP_DEFS: u32 = 0x0044_1630;

pub const MC_COUNT_GROUP: u32 = 0x001e_2bb8;
pub const MC_GROUP_MESSAGE_ID: u32 = 0x001e_2c80;
pub const MC_IS_MESSAGE_OF_TYPE: u32 = 0x001e_2d58;
pub const MC_GET_INDEX_IN_TYPE: u32 = 0x001e_2dc0;
pub const MC_SENDER_NAME_HASH: u32 = 0x001e_2ea0;
pub const MC_REMOVE_MESSAGE: u32 = 0x001e_31b8;
pub const MC_GET_MESSAGE_COUNT: u32 = 0x001e_33e8;
pub const MC_GET_UNREAD_COUNT: u32 = 0x001e_3408;
pub const MC_GET_MESSAGE_ID: u32 = 0x001e_3620;
pub const MC_GET_MESSAGE_VARIANT: u32 = 0x001e_3650;
pub const MC_GET_LIST_INDEX: u32 = 0x001e_3680;
pub const MC_GET_INBOX: u32 = 0x001e_39f8;
pub const MC_IS_FLAG_SET: u32 = 0x001e_3a30;
pub const MC_SET_FLAG: u32 = 0x001e_3a78;
pub const MC_REFRESH_LIST: u32 = 0x001e_48b0;
pub const MC_UPDATE_COUNT_TEXT: u32 = 0x001e_4758;
pub const MC_UPDATE_BUTTON_TEXT: u32 = 0x001e_4458;
pub const MC_UPDATE_SCROLL_ARROWS: u32 = 0x001e_4658;
pub const MC_HIDE_WIDGET: u32 = 0x001e_4840;
pub const MC_SHOW_WIDGET: u32 = 0x001e_4878;
pub const MC_SET_ROW: u32 = 0x001e_4c78;
pub const MC_SET_ROW_SUBJECT: u32 = 0x001e_4f70;
pub const MC_GET_GROUP_VARIANT: u32 = 0x001e_4b80;
pub const MC_OPEN_VIEW_POPUP: u32 = 0x001e_50c8;
pub const MC_VIEW_POPUP_CTOR: u32 = 0x001e_51d0;
pub const MC_DELETE_MESSAGE: u32 = 0x001e_5148;
pub const MC_GET_MENU_LIST_COUNT: u32 = 0x0039_b760;
pub const MC_MENU_SELECT: u32 = 0x0039_b960;
pub const MC_LIST_ADD: u32 = 0x0039_f290;
pub const MC_TRANSITION: u32 = 0x0039_f190;
pub const MC_SCREEN_FIND_FRAME: u32 = 0x0039_c778;
pub const MC_SHUTDOWN_ENTER: u32 = 0x0020_a380;
pub const MC_PDA_TEMPLATE_ADD: u32 = 0x0020_d110;
pub const MC_PDA_TEMPLATE_REMOVE: u32 = 0x0020_d190;
pub const MC_SHUTDOWN_LEAVE: u32 = 0x0020_a430;
pub const ENGINE_LOOKUP: u32 = 0x0039_8380;
pub const UI_STATE_HIDE_OBJECT: u32 = 0x0039_e8b8;
pub const UI_STATE_SHOW_OBJECT: u32 = 0x0039_e948;
pub const WIDE_SPRINTF: u32 = 0x002c_26d0;
pub const ALLOC: u32 = 0x0031_7d70;
pub const STR_VIEW_POPUP_TAG: u64 = 0x0046_e240;
pub const STR_MESSAGE_CENTER_SCREEN: u32 = 0x0046_df88;
pub const STR_TRANSITION_OUT: u64 = 0x0046_e050;
pub const STR_BTN_VIEW: u64 = 0x0046_e060;
pub const STR_BTN_COLLAPSE: u64 = 0x0046_e070;
pub const STR_BTN_EXPAND: u64 = 0x0046_e080;
pub const STR_TOTAL_MSG: u64 = 0x0046_e0a8;
pub const STR_UNREAD_MSG: u64 = 0x0046_e0c0;
pub const STR_FOLDER: u64 = 0x004a_20d8;
pub const STR_MINUS_FOLDER: u64 = 0x0046_df68;
pub const STR_QUESTMARK: u64 = 0x0046_df78;
/// The `char*` globals (`gp - 0x1048`, `gp - 0x1058`) the first two widget names are read from.
pub const GP_NAME_A: i32 = -0x1048;
pub const GP_NAME_B: i32 = -0x1058;
pub const GP_ONLINE: i32 = -0x102c;
pub const GP_SHOWN: i32 = -0x1030;
pub const GP_FLAG_WORD: i32 = -0x1024;
pub const GP_STRINGS: i32 = -0x848;
/// The state stack depth and the current-state word `Shutdown` pops.
pub const GP_STATE_DEPTH: i32 = -0x69c;
pub const GP_STATE_CURRENT: i32 = -0x6a0;
pub const STATE_STACK: u32 = 0x0053_66e8;
pub const STATE_TABLE: u32 = 0x0044_28f0;
/// The message-center vtable pointer is set twice by the constructor (base, then own).
pub const MC_FLAG_PDA: u64 = 7;
pub const MC_LIST_GROUP: u64 = 4;
pub const MC_VIEW_ID: u64 = 0x25;
/// Widget names of the row tables, with the `%d` of the row index.
pub const ROW_NAME_PREFIXES: [&str; 5] = ["UnreadMail", "FAQIcon", "From", "Subject", "Number"];
pub const FMT_NUMBER_DOT: u64 = 0x004a_2118;
pub const FMT_PLUS: u64 = 0x004a_2100;
pub const FMT_MINUS: u64 = 0x004a_2108;
pub const FMT_ARROW: u64 = 0x004a_2110;

/// The record of popup item `id`.
pub fn popup_item(id: u64) -> u64 {
    sx((id as u32).wrapping_mul(0x18).wrapping_add(POPUP_ITEMS))
}

/// The record of popup definition `def`.
pub fn popup_def(def: u64) -> u64 {
    sx((def as u32).wrapping_mul(0x14).wrapping_add(POPUP_DEFS))
}

/// The hash `StrHash` returns for `text` (a sign-extended 32-bit word).
pub fn native_hash(text: &str) -> u64 {
    sx(crate::ui_boundaries::str_hash_bytes(text.as_bytes()))
}

/// `OVScreenMessageCenter::OVScreenMessageCenter(engine, a2)` (0x1e3c00).
pub fn message_center_ctor(c: &mut Cpu, this: u64, engine: u64, a2: u64) -> Ret {
    call(c, UI_STATE_CTOR_2, &[this, engine])?;
    wr(c, this, mc::OWNER_ARG, a2);
    wr(c, this, 0x48, 0);
    wr(c, this, state::VTABLE, MESSAGE_CENTER_BASE_VTABLE);
    wr(c, this, 0x4c, 0);
    wr(c, this, 0x54, 0);
    let sprite = c.lhu(0x004a_2088);
    wr(c, this, state::VTABLE, MESSAGE_CENTER_VTABLE);
    c.sh(at(this, 0x58), sprite);
    for row in 0..8u32 {
        wr(c, this, mc::ROW_UNREAD + 4 * row, 0);
        wr(c, this, mc::ROW_ICON + 4 * row, 0);
        wr(c, this, mc::ROW_FROM + 4 * row, 0);
        wr(c, this, mc::ROW_SUBJECT + 4 * row, 0);
        wr(c, this, mc::ROW_NUMBER + 4 * row, 0);
    }
    for field in [
        mc::TOTAL_LABEL,
        mc::UNREAD_LABEL,
        mc::MENU,
        mc::BUTTON_A,
        mc::BUTTON_B,
        mc::EMPTY_LABEL,
        mc::BUTTON_LABEL,
        mc::ARROW_UP,
        mc::ARROW_DOWN,
    ] {
        wr(c, this, field, 0);
    }
    for (name, field) in [
        (STR_FOLDER, mc::TINT_CLOSED),
        (STR_MINUS_FOLDER, mc::TINT_OPEN),
        (STR_QUESTMARK, mc::TINT_PLAIN),
    ] {
        let engine = rd(c, this, state::ENGINE);
        let hash = call(c, STR_HASH, &[name])?;
        let color = call(c, ENGINE_LOOKUP, &[offset_of(engine, 0x58), hash])?;
        wr(c, this, field, color);
    }
    let flags = gword(c, GP_FLAG_WORD);
    if flags == u64::MAX {
        wr(c, this, mc::MODE, 2);
        return Ok(this);
    }
    let flag = call(c, MC_IS_FLAG_SET, &[MC_FLAG_PDA])?;
    wr(c, this, mc::MODE, if flag == 0 { 1 } else { 0 });
    call(c, MC_SET_FLAG, &[MC_FLAG_PDA, 1])?;
    Ok(this)
}

/// `OVScreenMessageCenter::Init()` (0x1e3d58).
pub fn message_center_init(c: &mut Cpu, this: u64) -> Ret {
    add_screen(c, this, STR_MESSAGE_CENTER_SCREEN, mc::SCREEN)?;
    call(c, MC_SHUTDOWN_ENTER, &[this])?;
    let mode = rd(c, this, mc::MODE);
    if mode == 0 || mode == 1 {
        call(c, MC_PDA_TEMPLATE_ADD, &[])?;
    }
    wr(c, this, mc::SCROLL, 0);
    let messages = call(c, MC_GET_MESSAGE_COUNT, &[])?;
    let inbox = call(c, MC_COUNT_GROUP, &[MC_LIST_GROUP, 1])?;
    let total = sx((messages as u32).wrapping_add(inbox as u32));
    let menu = rd(c, this, mc::MENU);
    call(c, MC_GET_MENU_LIST_COUNT, &[menu, total & 0xff])?;
    call(c, MC_REFRESH_LIST, &[this])?;
    call(c, MC_UPDATE_COUNT_TEXT, &[this])?;
    call(c, MC_UPDATE_BUTTON_TEXT, &[this])?;
    call(c, MC_UPDATE_SCROLL_ARROWS, &[this])?;
    let shown = global(c, GP_SHOWN);
    c.sw(shown, 1);
    Ok(1)
}

/// `OVScreenMessageCenter::Shutdown()` (0x1e3e30): undo the PDA flag, pop the state stack.
pub fn message_center_shutdown(c: &mut Cpu, this: u64) -> Ret {
    let mode = rd(c, this, mc::MODE);
    if mode == 1 || mode == 0 {
        let flag = if mode == 1 { 0 } else { 1 };
        call(c, MC_SET_FLAG, &[MC_FLAG_PDA, flag])?;
        call(c, MC_PDA_TEMPLATE_REMOVE, &[])?;
        let depth = gword(c, GP_STATE_DEPTH);
        let depth = sx((depth as u32).wrapping_sub(1));
        let slot = sx((depth as u32) << 2);
        let depth_address = global(c, GP_STATE_DEPTH);
        c.sw(depth_address, depth);
        let entry = c.lw(sx((slot as u32).wrapping_add(STATE_STACK)) as u32);
        let entry = sx((entry as u32) << 2);
        let next = c.lw(sx((entry as u32).wrapping_add(STATE_TABLE)) as u32);
        let current = global(c, GP_STATE_CURRENT);
        c.sw(current, next);
    }
    call(c, MC_SHUTDOWN_LEAVE, &[this])
}

/// `OVScreenMessageCenter::OnWidgetCreated(widget)` (0x1e3ec0): remember the named widgets and
/// fill the row tables (`UnreadMail<i>`, `FAQIcon<i>`, `From<i>`, `Subject<i>`, `Number<i>`).
/// The names of the row widgets are formatted and hashed natively (the old body formats them
/// into a stack buffer and hashes that; both private calls disappear).
pub fn message_center_on_widget_created(c: &mut Cpu, this: u64, widget: u64) -> Ret {
    let id = rd(c, widget, 0x38);
    let name = gword(c, GP_NAME_A);
    let mut hash = call(c, STR_HASH, &[name])?;
    if id == hash {
        wr(c, this, mc::BUTTON_A, widget);
    } else {
        hash = call(c, STR_HASH, &[0x004a_20e0])?;
        if id == hash {
            wr(c, this, mc::BUTTON_B, widget);
        }
    }
    let name = gword(c, GP_NAME_B);
    hash = call(c, STR_HASH, &[name])?;
    if id == hash {
        wr(c, this, mc::EMPTY_LABEL, widget);
        return Ok(hash);
    }
    for (name, field) in [
        (0x004a_20e8u64, mc::BUTTON_LABEL),
        (0x0046_dfa0, mc::TOTAL_LABEL),
        (0x0046_dfb8, mc::UNREAD_LABEL),
    ] {
        hash = call(c, STR_HASH, &[name])?;
        if id == hash {
            wr(c, this, field, widget);
            return Ok(hash);
        }
    }
    hash = call(c, STR_HASH, &[0x0046_dfd0])?;
    if id == hash {
        return vcall(c, widget, WIDGET_VTABLE, WIDGET_SET_VISIBLE, &[0]);
    }
    for (name, field) in [
        (0x0046_dfe0u64, mc::MENU),
        (0x0046_dff0, mc::ARROW_DOWN),
        (0x004a_20f0, mc::ARROW_UP),
    ] {
        hash = call(c, STR_HASH, &[name])?;
        if id == hash {
            wr(c, this, field, widget);
            return Ok(hash);
        }
    }
    hash = call(c, STR_HASH, &[0x0046_e000])?;
    if id == hash {
        wr(c, this, mc::VIEW_BOX, widget);
        return vcall(c, widget, WIDGET_VTABLE, WIDGET_SET_VISIBLE, &[0]);
    }
    for row in 0..8u32 {
        let names = ROW_NAME_PREFIXES.map(|prefix| native_hash(&format!("{prefix}{row}")));
        if id == names[0] {
            wr(c, this, mc::ROW_UNREAD + 4 * row, widget);
            return Ok(names[0]);
        }
        if id == names[1] {
            wr(c, this, mc::ROW_ICON + 4 * row, widget);
            // The old arm leaves `this + 4 * row` (the base of the store address) in v0.
            return Ok(offset_of(this, 4 * row));
        }
        if id == names[2] {
            wr(c, this, mc::ROW_FROM + 4 * row, widget);
            // The old arm leaves `this + 4 * row` (the base of the store address) in v0.
            return Ok(offset_of(this, 4 * row));
        }
        if id == names[3] {
            wr(c, this, mc::ROW_SUBJECT + 4 * row, widget);
            return vcall(c, widget, WIDGET_VTABLE, 0xd8, &[1]);
        }
        if id == names[4] {
            wr(c, this, mc::ROW_NUMBER + 4 * row, widget);
            // The old arm leaves `this + 4 * row` (the base of the store address) in v0.
            return Ok(offset_of(this, 4 * row));
        }
    }
    Ok(0x0047_0000)
}

/// `OVScreenMessageCenter::OnActivate()` (0x1e4168).
pub fn message_center_on_activate(c: &mut Cpu, this: u64) -> Ret {
    let mode = rd(c, this, mc::MODE);
    if mode == 0 || mode == 1 {
        let index = call(c, MC_GET_LIST_INDEX, &[MC_VIEW_ID])?;
        let menu = rd(c, this, mc::MENU);
        call(c, MC_MENU_SELECT, &[menu, index])?;
        let menu = rd(c, this, mc::MENU);
        vcall(c, menu, WIDGET_VTABLE, 0x38, &[1])?;
        return call(c, MC_OPEN_VIEW_POPUP, &[this, MC_VIEW_ID, u64::MAX]);
    }
    let menu = rd(c, this, mc::MENU);
    vcall(c, menu, WIDGET_VTABLE, 0x38, &[1])
}

/// `OVScreenMessageCenter::OnWidgetAction(widget, event)` (0x1e4200). `None`: `v0` untouched
/// (no widget).
pub fn message_center_on_widget_action(
    c: &mut Cpu,
    this: u64,
    widget: u64,
    event: u64,
) -> Result<Option<u64>, Unwound> {
    if widget == 0 {
        return Ok(None);
    }
    let inbox = call(c, MC_GET_INBOX, &[])?;
    let groups = call(c, MC_COUNT_GROUP, &[MC_LIST_GROUP, 1])?;
    let messages = call(c, MC_GET_MESSAGE_COUNT, &[])?;
    if event == 5 {
        let sum = sx((groups as u32).wrapping_add(messages as u32));
        if (sum as i64) <= 0 {
            return Ok(Some(sum));
        }
        let menu = rd(c, this, mc::MENU);
        let current = c.lbu(at(menu, mc::MENU_SELECTED));
        let index = sx((messages as u32)
            .wrapping_sub(current as u32)
            .wrapping_sub(1));
        if (index as i64) >= 0 {
            let id = call(c, MC_GET_MESSAGE_ID, &[index])?;
            let mask = rd(c, inbox, 0xc8);
            let bit = sx(1u32 << (index as u32 & 31));
            wr(c, inbox, 0xc8, mask | bit);
            let next = sx((current as u32).wrapping_add(1));
            return call(c, MC_OPEN_VIEW_POPUP, &[this, id, next]).map(Some);
        }
        let past_end = sx((index as u32).wrapping_add(groups as u32));
        if (past_end as i64) < 0 {
            return Ok(Some(0x004c_0000));
        }
        let id = rd(c, widget, 0x18);
        let item = popup_item(id);
        let def = rd(c, item, 4);
        let entry = popup_def(def);
        let enabled = rd(c, entry, 0x10);
        if enabled != 0 {
            let start = rd(c, entry, 4);
            if id == start {
                let flag = call(c, MC_IS_FLAG_SET, &[def])?;
                let def = rd(c, item, 4);
                call(c, MC_SET_FLAG, &[def, flag ^ 1])?;
                call(c, MC_REFRESH_LIST, &[this])?;
                call(c, MC_UPDATE_SCROLL_ARROWS, &[this])?;
                return call(c, MC_UPDATE_BUTTON_TEXT, &[this]).map(Some);
            }
        }
        let next = sx((current as u32).wrapping_add(1));
        return call(c, MC_OPEN_VIEW_POPUP, &[this, id, next]).map(Some);
    }
    if event == 1 {
        let mut result = 0;
        for row in 0..8u32 {
            let object = rd(c, this, mc::ROW_SUBJECT + 4 * row);
            result = vcall(c, object, WIDGET_VTABLE, 0x28, &[0])?;
        }
        return Ok(Some(result));
    }
    if event < 6 {
        return Ok(Some(1));
    }
    if event == 6 {
        let hash = call(c, STR_HASH, &[STR_TRANSITION_OUT])?;
        let screen = rd(c, this, mc::SCREEN);
        let frame = call(c, MC_SCREEN_FIND_FRAME, &[screen, hash])?;
        if frame != 0xffff {
            let screen = rd(c, this, mc::SCREEN);
            call(c, START_SCREEN, &[screen, frame & 0xffff, 1])?;
        }
        let engine = rd(c, this, state::ENGINE);
        let result = call(c, MC_TRANSITION, &[offset_of(engine, 0x18), 1])?;
        let shown = global(c, GP_SHOWN);
        c.sw(shown, 0);
        return Ok(Some(result));
    }
    if event != 7 {
        return Ok(Some(7));
    }
    wr(c, this, mc::DELETED, 0);
    if (messages as i64) <= 0 {
        return Ok(Some(7));
    }
    let menu = rd(c, this, mc::MENU);
    let current = c.lbu(at(menu, mc::MENU_SELECTED));
    let index = sx((messages as u32)
        .wrapping_sub(current as u32)
        .wrapping_sub(1));
    if (index as i64) >= 0 {
        call(c, MC_DELETE_MESSAGE, &[this, index])?;
        wr(c, this, mc::DELETED, 1);
    }
    call(c, MC_UPDATE_BUTTON_TEXT, &[this]).map(Some)
}

/// Set the button label to the localised text named by the string at `text`.
fn message_center_set_button_label(c: &mut Cpu, this: u64, text: u64) -> Ret {
    let hash = call(c, STR_HASH, &[text])?;
    let label = rd(c, this, mc::BUTTON_LABEL);
    call(c, TEXT_SET_ID, &[label, hash])
}

/// `OVScreenMessageCenter::UpdateButtonText()` (0x1e4458): the view/collapse/expand label.
pub fn message_center_update_button_text(c: &mut Cpu, this: u64) -> Ret {
    let menu = rd(c, this, mc::MENU);
    let base = c.lbu(at(menu, mc::MENU_SELECTED));
    let count = call(c, MC_GET_MESSAGE_COUNT, &[])?;
    let diff = sx((count as u32).wrapping_sub(base as u32));
    let first = rd(c, this, mc::BUTTON_A);
    if (sx((diff as u32).wrapping_sub(1)) as i64) >= 0 {
        call(c, MC_SHOW_WIDGET, &[this, first])?;
        let second = rd(c, this, mc::BUTTON_B);
        call(c, MC_SHOW_WIDGET, &[this, second])?;
        if rd(c, this, mc::BUTTON_LABEL) == 0 {
            return Ok(0);
        }
        return message_center_set_button_label(c, this, STR_BTN_VIEW);
    }
    call(c, MC_HIDE_WIDGET, &[this, first])?;
    let second = rd(c, this, mc::BUTTON_B);
    call(c, MC_HIDE_WIDGET, &[this, second])?;
    if rd(c, this, mc::BUTTON_LABEL) == 0 {
        return Ok(0);
    }
    let id = call(
        c,
        MC_GROUP_MESSAGE_ID,
        &[MC_LIST_GROUP, sx(0u32.wrapping_sub(diff as u32)), 1],
    )?;
    let item = popup_item(id);
    let def = rd(c, item, 4);
    let entry = popup_def(def);
    let start = rd(c, entry, 4);
    if id != start {
        return message_center_set_button_label(c, this, STR_BTN_VIEW);
    }
    let flag = call(c, MC_IS_FLAG_SET, &[def])?;
    let text = if flag != 0 {
        STR_BTN_COLLAPSE
    } else {
        STR_BTN_EXPAND
    };
    message_center_set_button_label(c, this, text)
}

/// `OVScreenMessageCenter::OnWidgetNotify(_, key, value)` (0x1e4578).
pub fn message_center_on_widget_notify(c: &mut Cpu, this: u64, key: u64, value: u64) -> Ret {
    let index = sx((key as u32).wrapping_sub(4));
    if index >= 6 {
        return Ok(0x101);
    }
    match index {
        0 => {
            wr(c, this, mc::SCROLL, value);
            call(c, MC_UPDATE_SCROLL_ARROWS, &[this])?;
            call(c, MC_REFRESH_LIST, &[this])?;
            Ok(0x101)
        }
        1 => {
            call(c, MC_UPDATE_BUTTON_TEXT, &[this])?;
            Ok(0x101)
        }
        2 | 3 => Ok(1),
        4 => {
            let deleted = rd(c, this, mc::DELETED);
            Ok((deleted != 0) as u64)
        }
        _ => Ok(0),
    }
}

/// `OVScreenMessageCenter::OnChildEvent(_, event)` (0x1e4610).
pub fn message_center_on_child_event(c: &mut Cpu, this: u64, event: u64) -> Ret {
    if event != 0x14 {
        return Ok(0x14);
    }
    call(c, MC_REFRESH_LIST, &[this])?;
    call(c, MC_UPDATE_COUNT_TEXT, &[this])?;
    let engine = rd(c, this, state::ENGINE);
    call(c, MC_TRANSITION, &[offset_of(engine, 0x18), 1])
}

/// `OVScreenMessageCenter::UpdateScrollArrows()` (0x1e4658): show the up arrow when scrolled,
/// the down arrow when more than eight rows follow.
pub fn message_center_update_scroll_arrows(c: &mut Cpu, this: u64) -> Ret {
    let scroll = rd(c, this, mc::SCROLL);
    let up = rd(c, this, mc::ARROW_UP);
    vcall(
        c,
        up,
        WIDGET_VTABLE,
        WIDGET_SET_VISIBLE,
        &[(scroll != 0) as u64],
    )?;
    let online = gword(c, GP_ONLINE);
    let messages = call(c, MC_GET_MESSAGE_COUNT, &[])?;
    let inbox = call(c, MC_COUNT_GROUP, &[MC_LIST_GROUP, (online != 0) as u64])?;
    let total = sx((messages as u32).wrapping_add(inbox as u32));
    let scroll = rd(c, this, mc::SCROLL);
    let window_end = sx((scroll as u32).wrapping_add(8));
    let down = rd(c, this, mc::ARROW_DOWN);
    let visible = ((window_end as i64) < (total as i64)) as u64;
    vcall(c, down, WIDGET_VTABLE, WIDGET_SET_VISIBLE, &[visible])
}

/// `localisedText(owner->strings, hash(label))`: the owner's string manager at `+0x8c`, its
/// table at `+4`, slot `{delta @ 0x20, fn @ 0x24}`. The slot's function is read after the hash
/// call, as the old body does.
fn message_center_localised(c: &mut Cpu, owner: u64, label: u64) -> Ret {
    let manager = rd(c, owner, 0x8c);
    let table = rd(c, manager, 4);
    let delta = c.lh(at(table, 0x20));
    let receiver = sx((manager as u32).wrapping_add(delta as u32));
    let hash = call(c, STR_HASH, &[label])?;
    let target = c.lw(at(table, 0x24)) as u32;
    call(c, target, &[receiver, hash])
}

/// `OVScreenMessageCenter::UpdateCountText()` (0x1e4758): "N messages" / "N unread".
pub fn message_center_update_count_text(c: &mut Cpu, this: u64) -> Ret {
    let total = rd(c, this, mc::TOTAL_LABEL);
    let owner = gword(c, GP_STRINGS);
    if total != 0 {
        let format = message_center_localised(c, owner, STR_TOTAL_MSG)?;
        let count = call(c, MC_GET_MESSAGE_COUNT, &[])?;
        lend(c, 0xb0, |c, buffer| -> Ret {
            call(c, WIDE_SPRINTF, &[sx(buffer), format, count])?;
            let label = rd(c, this, mc::TOTAL_LABEL);
            call(c, TEXT_SET_WIDE, &[label, sx(buffer)])
        })?;
    }
    let unread = rd(c, this, mc::UNREAD_LABEL);
    let owner = gword(c, GP_STRINGS);
    if unread == 0 {
        return Ok(owner);
    }
    let format = message_center_localised(c, owner, STR_UNREAD_MSG)?;
    let count = call(c, MC_GET_UNREAD_COUNT, &[])?;
    lend(c, 0xb0, |c, buffer| -> Ret {
        call(c, WIDE_SPRINTF, &[sx(buffer), format, count])?;
        let label = rd(c, this, mc::UNREAD_LABEL);
        call(c, TEXT_SET_WIDE, &[label, sx(buffer)])
    })
}

/// `OVScreenMessageCenter::HideWidget(widget)` (0x1e4840): `widget->setVisible(0)` when set.
pub fn message_center_hide_widget(
    c: &mut Cpu,
    _this: u64,
    widget: u64,
) -> Result<Option<u64>, Unwound> {
    if widget == 0 {
        return Ok(None);
    }
    vcall(c, widget, WIDGET_VTABLE, WIDGET_SET_VISIBLE, &[0]).map(Some)
}

/// `OVScreenMessageCenter::ShowWidget(widget)` (0x1e4878): `widget->setVisible(1)` when set.
pub fn message_center_show_widget(
    c: &mut Cpu,
    _this: u64,
    widget: u64,
) -> Result<Option<u64>, Unwound> {
    if widget == 0 {
        return Ok(None);
    }
    vcall(c, widget, WIDGET_VTABLE, WIDGET_SET_VISIBLE, &[1]).map(Some)
}

/// `OVScreenMessageCenter::RefreshList()` (0x1e48b0): rebuild the eight rows from the local and
/// the online messages. Returns the scroll byte it leaves in `v0`.
pub fn message_center_refresh_list(c: &mut Cpu, this: u64) -> Ret {
    let online = gword(c, GP_ONLINE);
    let flag = (online != 0) as u64;
    let groups = call(c, MC_COUNT_GROUP, &[MC_LIST_GROUP, flag])?;
    let local = call(c, MC_GET_MESSAGE_COUNT, &[])?;
    let total = sx((local as u32).wrapping_add(groups as u32));
    let shown;
    if total == 0 {
        shown = 0;
        for name in [
            0x0046_e0d0u64,
            0x0046_e0e0,
            0x0046_e0f0,
            0x0046_e100,
            0x0046_e118,
        ] {
            call(c, UI_STATE_HIDE_OBJECT, &[this, name])?;
        }
        call(c, UI_STATE_SHOW_OBJECT, &[this, 0x0046_e130])?;
        for field in [
            mc::EMPTY_LABEL,
            mc::BUTTON_LABEL,
            mc::BUTTON_A,
            mc::BUTTON_B,
        ] {
            let widget = rd(c, this, field);
            call(c, MC_HIDE_WIDGET, &[this, widget])?;
        }
    } else {
        shown = total;
        for name in [0x0046_e0d0u64, 0x0046_e0e0, 0x0046_e0f0, 0x0046_e100] {
            call(c, UI_STATE_SHOW_OBJECT, &[this, name])?;
        }
        call(c, UI_STATE_HIDE_OBJECT, &[this, 0x0046_e130])?;
        for field in [mc::EMPTY_LABEL, mc::BUTTON_LABEL] {
            let widget = rd(c, this, field);
            call(c, MC_SHOW_WIDGET, &[this, widget])?;
        }
        let mut row = 0u64;
        while (row as i64) < 8 {
            let scroll = rd(c, this, mc::SCROLL);
            let next = sx((row as u32).wrapping_add(1));
            let remaining = sx((local as u32).wrapping_sub(scroll as u32));
            let index = sx((remaining as u32).wrapping_sub(next as u32));
            if (index as i64) >= 0 {
                let id = call(c, MC_GET_MESSAGE_ID, &[index])?;
                let variant = call(c, MC_GET_MESSAGE_VARIANT, &[index])?;
                call(c, MC_SET_ROW, &[this, index, row, id, variant])?;
            } else {
                let past_end = sx((index as u32).wrapping_add(groups as u32));
                let online = gword(c, GP_ONLINE);
                if (past_end as i64) >= 0 {
                    let mode = if online == 0 { 1 } else { 0 };
                    let id = call(c, MC_GROUP_MESSAGE_ID, &[MC_LIST_GROUP, !index, mode])?;
                    let variant = call(c, MC_GET_GROUP_VARIANT, &[this, id])?;
                    call(c, MC_SET_ROW, &[this, u64::MAX, row, id, variant & 0xff])?;
                } else {
                    let offset = sx((row as u32) << 2);
                    for table in [
                        mc::ROW_UNREAD,
                        mc::ROW_ICON,
                        mc::ROW_FROM,
                        mc::ROW_NUMBER,
                        mc::ROW_SUBJECT,
                    ] {
                        let widget = rd(c, sx(at(this, table).wrapping_add(offset as u32)), 0);
                        call(c, MC_HIDE_WIDGET, &[this, widget])?;
                    }
                }
            }
            row = next;
        }
    }
    let menu = rd(c, this, mc::MENU);
    let selected = c.lbu(at(menu, mc::MENU_SELECTED));
    call(c, MC_GET_MENU_LIST_COUNT, &[menu, shown & 0xff])?;
    let menu = rd(c, this, mc::MENU);
    c.sb(at(menu, mc::MENU_SELECTED), selected);
    let menu = rd(c, this, mc::MENU);
    let scroll = c.lbu(at(this, mc::SCROLL));
    c.sb(at(menu, mc::MENU_SCROLL), scroll);
    Ok(scroll)
}

/// `OVScreenMessageCenter::GetGroupVariant(id)` (0x1e4b80): the variant byte of a group row,
/// `0xff` outside the online list or for a message-less item.
pub fn message_center_get_group_variant(c: &mut Cpu, _this: u64, id: u64) -> Ret {
    let online = gword(c, GP_ONLINE);
    if online == 0 {
        return Ok(0xff);
    }
    let item = popup_item(id);
    if rd(c, item, 8) != 1 {
        return Ok(0xff);
    }
    let value = call(c, MC_GET_INDEX_IN_TYPE, &[id])?;
    let def = rd(c, item, 4);
    let entry = popup_def(def);
    let kind = rd(c, entry, 0xc);
    let mut value = value;
    let divisor: i32 = if kind == 4 {
        10
    } else if (kind as i64) < 5 {
        if kind == 3 {
            let halved = (value as u32).wrapping_add((value as u32) >> 31) as i32 >> 1;
            value = sx(halved as u32);
            10
        } else {
            1
        }
    } else if kind == 5 {
        11
    } else if kind == 8 {
        4
    } else {
        1
    };
    let remainder = (value as u32 as i32).wrapping_rem(divisor);
    Ok(remainder as u32 as u64 & 0xff)
}

/// The sprintf'd text of a row's number cell (`"%d."`, `"+"`, `"-"` or `" >"`) and the widget.
fn message_center_row_number_text(
    c: &mut Cpu,
    this: u64,
    entry: u64,
    item: u64,
    id: u64,
    slot: u64,
    cell: u64,
) -> Ret {
    // The old frame's 0x30-byte text buffer is the scratch below the caller's stack pointer.
    lend(c, 0xb0, |c, buffer| -> Ret {
        let enabled = rd(c, entry, 0x10);
        if enabled == 0 {
            let scroll = rd(c, this, mc::SCROLL);
            let number = sx((scroll as u32).wrapping_add(slot as u32));
            let number = sx((number as u32).wrapping_add(1));
            call(c, SPRINTF, &[sx(buffer), FMT_NUMBER_DOT, number])?;
        } else {
            let start = rd(c, entry, 4);
            if id != start {
                call(c, SPRINTF, &[sx(buffer), FMT_ARROW])?;
            } else {
                let def = rd(c, item, 4);
                let flag = call(c, MC_IS_FLAG_SET, &[def])?;
                let format = if flag != 0 { FMT_MINUS } else { FMT_PLUS };
                call(c, SPRINTF, &[sx(buffer), format])?;
            }
        }
        let widget = rd(c, cell, 0);
        call(c, TEXT_SET_STRING, &[widget, sx(buffer)])?;
        let widget = rd(c, cell, 0);
        vcall(c, widget, WIDGET_VTABLE, WIDGET_SET_VISIBLE, &[1])
    })
}

/// `OVScreenMessageCenter::SetRow(index, slot, id, variant)` (0x1e4c78): fill row `slot` for the
/// message `index` (`-1`: a group header) of message id `id`.
pub fn message_center_set_row(
    c: &mut Cpu,
    this: u64,
    index: u64,
    slot: u64,
    id: u64,
    variant: u64,
) -> Ret {
    let item = popup_item(id);
    let def = rd(c, item, 4);
    let entry = popup_def(def);
    let level = variant & 0xff;
    let inbox = call(c, MC_GET_INBOX, &[])?;
    let offset = sx((slot as u32) << 2);
    let cell = |table: u32| sx(at(this, table).wrapping_add(offset as u32));
    if index != u64::MAX {
        let mask = rd(c, inbox, 0xc8);
        let bit = sx(1u32 << (index as u32 & 31));
        if mask & bit == 0 {
            let widget = rd(c, cell(mc::ROW_UNREAD), 0);
            call(c, MC_SHOW_WIDGET, &[this, widget])?;
        } else {
            let widget = rd(c, cell(mc::ROW_UNREAD), 0);
            call(c, MC_HIDE_WIDGET, &[this, widget])?;
        }
        let widget = rd(c, cell(mc::ROW_ICON), 0);
        call(c, MC_HIDE_WIDGET, &[this, widget])?;
    } else {
        let enabled = rd(c, entry, 0x10);
        if enabled != 0 {
            let start = rd(c, entry, 4);
            let tint = if id != start {
                rd(c, this, mc::TINT_PLAIN)
            } else {
                let def = rd(c, item, 4);
                let flag = call(c, MC_IS_FLAG_SET, &[def])?;
                if flag != 0 {
                    rd(c, this, mc::TINT_OPEN)
                } else {
                    rd(c, this, mc::TINT_CLOSED)
                }
            };
            let icon = rd(c, cell(mc::ROW_ICON), 0);
            wr(c, icon, 0x7c, tint);
            wr(c, icon, 0x78, index);
        }
        let widget = rd(c, cell(mc::ROW_UNREAD), 0);
        call(c, MC_HIDE_WIDGET, &[this, widget])?;
        let widget = rd(c, cell(mc::ROW_ICON), 0);
        call(c, MC_SHOW_WIDGET, &[this, widget])?;
    }
    let number_cell = cell(mc::ROW_NUMBER);
    if rd(c, number_cell, 0) != 0 {
        message_center_row_number_text(c, this, entry, item, id, slot, number_cell)?;
    }
    let from_cell = cell(mc::ROW_FROM);
    let from = rd(c, from_cell, 0);
    if from != 0 {
        let sender = rd(c, item, 0xc);
        let hash = call(c, MC_SENDER_NAME_HASH, &[sender])?;
        let widget = rd(c, from_cell, 0);
        call(c, TEXT_SET_ID, &[widget, hash])?;
        let widget = rd(c, from_cell, 0);
        vcall(c, widget, WIDGET_VTABLE, WIDGET_SET_VISIBLE, &[1])?;
        let widget = rd(c, from_cell, 0);
        wr(c, widget, 0x18, id);
    }
    let has_subject = rd(c, item, 8);
    let subject_cell = cell(mc::ROW_SUBJECT);
    if has_subject == 1 {
        return call(c, MC_SET_ROW_SUBJECT, &[this, slot, id, level]);
    }
    let widget = rd(c, subject_cell, 0);
    if widget == 0 {
        return Ok(sx(at(this, mc::ROW_SUBJECT)));
    }
    let text = rd(c, item, 0x10);
    call(c, TEXT_SET_ID, &[widget, text])?;
    let widget = rd(c, subject_cell, 0);
    vcall(c, widget, WIDGET_VTABLE, WIDGET_SET_VISIBLE, &[1])
}

/// The subject formats of `SetRowSubject`: loss/win percentage, aggression, foreshadow and
/// beat-the-peak texts (each takes the variant level as `%d`).
const FMT_SUBJECT_LOSS: u32 = 0x0046_e140;
const FMT_SUBJECT_WIN: u32 = 0x0046_e160;
const FMT_SUBJECT_AGGRESSION: u32 = 0x0046_e180;
const FMT_SUBJECT_FORESHADOW: u32 = 0x0046_e1a0;
const FMT_SUBJECT_BEAT_PEAK: u32 = 0x0046_e1c0;

/// The subject format of message `id`, or `None` when the old body's private buffer stays
/// unwritten (a category-3 id outside `0x73..=0x8a`, or an id of none of the four categories).
/// Category-3 ids alternate loss (even offset from `0x73`) / win (odd offset).
fn message_center_subject_format(c: &mut Cpu, id: u64) -> Result<Option<u32>, Unwound> {
    if call(c, MC_IS_MESSAGE_OF_TYPE, &[3, id])? != 0 {
        let index = (id as u32).wrapping_sub(0x73);
        return Ok(if index >= 0x18 {
            None
        } else if index & 1 == 0 {
            Some(FMT_SUBJECT_LOSS)
        } else {
            Some(FMT_SUBJECT_WIN)
        });
    }
    if call(c, MC_IS_MESSAGE_OF_TYPE, &[5, id])? != 0 {
        return Ok(Some(FMT_SUBJECT_AGGRESSION));
    }
    if call(c, MC_IS_MESSAGE_OF_TYPE, &[4, id])? != 0 {
        return Ok(Some(FMT_SUBJECT_FORESHADOW));
    }
    if call(c, MC_IS_MESSAGE_OF_TYPE, &[8, id])? != 0 {
        return Ok(Some(FMT_SUBJECT_BEAT_PEAK));
    }
    Ok(None)
}

/// `OVScreenMessageCenter::SetRowSubject(slot, id, level)` (0x1e4f70): set the subject text of
/// row `slot` to the "level N" text of message `id` and show it. The text is formatted and
/// hashed natively (the old body formats into a private stack buffer that only `StrHash` reads).
/// An id of no category leaves the old buffer unwritten (it hashed stack garbage): the natural
/// code sets and shows nothing.
pub fn message_center_set_row_subject(
    c: &mut Cpu,
    this: u64,
    slot: u64,
    id: u64,
    level: u64,
) -> Ret {
    let level = level & 0xff;
    let format = message_center_subject_format(c, id)?;
    let offset = sx((slot as u32) << 2);
    let cell = sx(at(this, mc::ROW_SUBJECT).wrapping_add(offset as u32));
    let widget = rd(c, cell, 0);
    let Some(format) = format else {
        return Ok(offset);
    };
    if widget == 0 {
        return Ok(offset);
    }
    let text = sprintf_guest_format(c, format, &[Arg::Int(level)]);
    let hash = sx(crate::ui_boundaries::str_hash_bytes(&text));
    call(c, TEXT_SET_ID, &[widget, hash])?;
    let widget = rd(c, cell, 0);
    vcall(c, widget, WIDGET_VTABLE, WIDGET_SET_VISIBLE, &[1])
}

/// `OVScreenMessageCenter::OpenViewPopup(id, arg)` (0x1e50c8): allocate and queue a view popup.
pub fn message_center_open_view_popup(c: &mut Cpu, this: u64, id: u64, arg: u64) -> Ret {
    let memory = call(c, ALLOC, &[0x70, STR_VIEW_POPUP_TAG, 0, 0])?;
    let engine = rd(c, this, state::ENGINE);
    let popup = call(c, MC_VIEW_POPUP_CTOR, &[memory, engine, this, id, arg])?;
    let screen = rd(c, this, mc::SCREEN);
    let custom = rd(c, screen, 0xd0);
    let stack = rd(c, custom, 0x10);
    call(c, MC_LIST_ADD, &[offset_of(stack, 0x18), popup])
}

/// `OVScreenMessageCenter::DeleteMessage(index)` (0x1e5148): drop the message and keep the
/// selection inside the shrunken list.
pub fn message_center_delete_message(c: &mut Cpu, this: u64, index: u64) -> Ret {
    call(c, MC_REMOVE_MESSAGE, &[index])?;
    let menu = rd(c, this, mc::MENU);
    let selected = c.lbu(at(menu, mc::MENU_SELECTED));
    let groups = call(c, MC_COUNT_GROUP, &[MC_LIST_GROUP, 1])?;
    let messages = call(c, MC_GET_MESSAGE_COUNT, &[])?;
    let total = sx((groups as u32).wrapping_add(messages as u32));
    let menu = rd(c, this, mc::MENU);
    let mut selected_after = selected;
    if !((selected as i64) < (total as i64)) {
        selected_after = sx((selected as u32).wrapping_sub(1));
    }
    c.sb(at(menu, mc::MENU_SELECTED), selected_after);
    call(c, MC_REFRESH_LIST, &[this])?;
    call(c, MC_UPDATE_COUNT_TEXT, &[this])?;
    call(c, MC_UPDATE_SCROLL_ARROWS, &[this])
}

pub fn message_center_ctor_a(c: &mut Cpu) {
    adapt(c, message_center_ctor_a_entry)
}

fn message_center_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let engine = a.d(1);
    let a2 = a.d(2);
    Ok(Out::raw(message_center_ctor(c, this, engine, a2)?))
}

pub fn message_center_init_a(c: &mut Cpu) {
    adapt(c, message_center_init_a_entry)
}

fn message_center_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(message_center_init(c, this)?))
}

pub fn message_center_shutdown_a(c: &mut Cpu) {
    adapt(c, message_center_shutdown_a_entry)
}

fn message_center_shutdown_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(message_center_shutdown(c, this)?))
}

pub fn message_center_set_row_subject_a(c: &mut Cpu) {
    adapt(c, message_center_set_row_subject_a_entry)
}

fn message_center_set_row_subject_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let slot = a.d(1);
    let id = a.d(2);
    let level = a.d(3);
    Ok(Out::raw(message_center_set_row_subject(
        c, this, slot, id, level,
    )?))
}

pub fn message_center_on_widget_created_a(c: &mut Cpu) {
    adapt(c, message_center_on_widget_created_a_entry)
}

fn message_center_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    Ok(Out::raw(message_center_on_widget_created(c, this, widget)?))
}

pub fn message_center_on_activate_a(c: &mut Cpu) {
    adapt(c, message_center_on_activate_a_entry)
}

fn message_center_on_activate_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(message_center_on_activate(c, this)?))
}

pub fn message_center_on_widget_action_a(c: &mut Cpu) {
    adapt(c, message_center_on_widget_action_a_entry)
}

fn message_center_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let event = a.d(2);
    Ok(message_center_on_widget_action(c, this, widget, event)?.map_or(Out::VOID, Out::raw))
}

pub fn message_center_update_button_text_a(c: &mut Cpu) {
    adapt(c, message_center_update_button_text_a_entry)
}

fn message_center_update_button_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(message_center_update_button_text(c, this)?))
}

pub fn message_center_on_widget_notify_a(c: &mut Cpu) {
    adapt(c, message_center_on_widget_notify_a_entry)
}

fn message_center_on_widget_notify_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let key = a.d(2);
    let value = a.d(3);
    Ok(Out::raw(message_center_on_widget_notify(
        c, this, key, value,
    )?))
}

pub fn message_center_on_child_event_a(c: &mut Cpu) {
    adapt(c, message_center_on_child_event_a_entry)
}

fn message_center_on_child_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let event = a.d(2);
    Ok(Out::raw(message_center_on_child_event(c, this, event)?))
}

pub fn message_center_update_scroll_arrows_a(c: &mut Cpu) {
    adapt(c, message_center_update_scroll_arrows_a_entry)
}

fn message_center_update_scroll_arrows_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(message_center_update_scroll_arrows(c, this)?))
}

pub fn message_center_update_count_text_a(c: &mut Cpu) {
    adapt(c, message_center_update_count_text_a_entry)
}

fn message_center_update_count_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(message_center_update_count_text(c, this)?))
}

pub fn message_center_hide_widget_a(c: &mut Cpu) {
    adapt(c, message_center_hide_widget_a_entry)
}

fn message_center_hide_widget_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    Ok(message_center_hide_widget(c, this, widget)?.map_or(Out::VOID, Out::raw))
}

pub fn message_center_show_widget_a(c: &mut Cpu) {
    adapt(c, message_center_show_widget_a_entry)
}

fn message_center_show_widget_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    Ok(message_center_show_widget(c, this, widget)?.map_or(Out::VOID, Out::raw))
}

pub fn message_center_refresh_list_a(c: &mut Cpu) {
    adapt(c, message_center_refresh_list_a_entry)
}

fn message_center_refresh_list_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(message_center_refresh_list(c, this)?))
}

pub fn message_center_get_group_variant_a(c: &mut Cpu) {
    adapt(c, message_center_get_group_variant_a_entry)
}

fn message_center_get_group_variant_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let id = a.d(1);
    Ok(Out::raw(message_center_get_group_variant(c, this, id)?))
}

pub fn message_center_set_row_a(c: &mut Cpu) {
    adapt(c, message_center_set_row_a_entry)
}

fn message_center_set_row_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let index = a.d(1);
    let slot = a.d(2);
    let id = a.d(3);
    let variant = a.d(4);
    Ok(Out::raw(message_center_set_row(
        c, this, index, slot, id, variant,
    )?))
}

pub fn message_center_open_view_popup_a(c: &mut Cpu) {
    adapt(c, message_center_open_view_popup_a_entry)
}

fn message_center_open_view_popup_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let id = a.d(1);
    let arg = a.d(2);
    Ok(Out::raw(message_center_open_view_popup(c, this, id, arg)?))
}

pub fn message_center_delete_message_a(c: &mut Cpu) {
    adapt(c, message_center_delete_message_a_entry)
}

fn message_center_delete_message_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let index = a.d(1);
    Ok(Out::raw(message_center_delete_message(c, this, index)?))
}

// ---------------------------------------------------------------------------------------------
// OVScreenPeakChallengeResults::Init

pub const STR_PEAK_RESULTS_SCREEN: u32 = 0x0046_e8b0;
pub const STR_PEAK_RESULTS_SCREEN_2: u64 = 0x0046_e378;
pub const PEAK_GET_OBJECT: u32 = 0x0039_d860;
pub const PEAK_BE_GET: u32 = 0x0014_dc80;
pub const PEAK_BE_GET_INTERFACE: u32 = 0x0014_dd58;
pub const PEAK_BE_PLAYER_SLOT: u32 = 0x0014_6e98;
pub const PEAK_EVENT_NAME: u32 = 0x001f_d190;
pub const PEAK_FLOAT_TEXT: u32 = 0x0041_39f8;
pub const PEAK_TEXT_FORMAT: u32 = 0x0020_a1a8;
/// The event/track byte, the "did not finish" word, the finishing time word and the per-player
/// result tables the results screen reads.
pub const PEAK_TRACK: u32 = 0x0053_5c12;
pub const PEAK_DNF: u32 = 0x0053_66a8;
pub const PEAK_TIME: u32 = 0x0053_6640;
pub const PEAK_STATUS: u32 = 0x0053_6730;
pub const PEAK_HIDDEN: u32 = 0x0053_66d0;
pub const PEAK_SLOT_IDS: u32 = 0x0046_e9b0;
pub const PEAK_SLOT_TEXTS: u32 = 0x0044_1d10;
pub const GP_SECONDS_SCALE: i32 = -0x5784;
pub const GP_TIME_SCALE: i32 = -0x5780;
pub const STR_DNF: u64 = 0x004a_2160;
pub const FMT_INT_2: u64 = 0x004a_2138;
pub const FMT_OVERLAY_OPT: &str = "overlayOpt";

/// `(float)(unsigned)word`: the compiler's conversion (a word with the sign bit set is halved
/// keeping its low bit, converted and doubled), in PS2 floats.
pub fn unsigned_to_float(word: u64) -> FpuF32 {
    if (word as i64) < 0 {
        let half = sx((word as u32) >> 1);
        let folded = (word & 1) | half;
        let value = FpuF32::from_i32(folded as i32);
        value + value
    } else {
        FpuF32::from_i32(word as i32)
    }
}

/// Look up a text object of the screen by name (`screen->getObjectByHashName(hash(name))`).
fn peak_object(c: &mut Cpu, this: u64, name: u64) -> Ret {
    let hash = call(c, STR_HASH, &[name])?;
    let screen = rd(c, this, state::SCREEN);
    call(c, PEAK_GET_OBJECT, &[screen, hash])
}

/// Set `widget` to the localised text named by the string at `name`.
fn peak_text_id(c: &mut Cpu, widget: u64, name: u64) -> Ret {
    let hash = call(c, STR_HASH, &[name])?;
    call(c, TEXT_SET_ID, &[widget, hash])
}

/// `format(float(word) * scale)` as the text pointer the string formatter returns.
fn peak_time_text(c: &mut Cpu, word: u64, scale: i32) -> Ret {
    let address = global(c, scale);
    let factor = FpuF32(c.lw(address) as u32);
    c.f[12] = (unsigned_to_float(word) * factor).0;
    let rounded = call(c, PEAK_FLOAT_TEXT, &[])?;
    call(c, PEAK_TEXT_FORMAT, &[rounded])
}

/// `OVScreenPeakChallengeResults::Init()` (0x1e8920): create the two screens, fill the title,
/// the finish time (seconds for tracks 6..8, otherwise the counts), the result caption and the
/// option rows. Row names are formatted and hashed natively (the old body formats them into a
/// private stack buffer that only `StrHash` reads).
pub fn peak_results_init(c: &mut Cpu, this: u64) -> Ret {
    add_screen(c, this, STR_PEAK_RESULTS_SCREEN, state::SCREEN)?;
    let engine = rd(c, this, state::ENGINE);
    let hash = call(c, STR_HASH, &[STR_PEAK_RESULTS_SCREEN_2])?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, hash, 0])?;
    if screen != 0 {
        call(c, START_SCREEN, &[screen, 0, 0])?;
    }
    call(c, MC_SHUTDOWN_ENTER, &[this])?;
    let handle = call(c, PEAK_BE_GET, &[])?;
    call(c, PEAK_BE_GET_INTERFACE, &[handle, 0])?;
    let handle = call(c, PEAK_BE_GET, &[])?;
    let interface = call(c, PEAK_BE_GET_INTERFACE, &[handle, 1])?;
    let strings = gword(c, GP_STRINGS);
    let track = c.lb(PEAK_TRACK);
    let manager = rd(c, strings, 0xc0) as u32;
    let player = call(c, PEAK_BE_PLAYER_SLOT, &[interface, 0])?;
    let heading = peak_object(c, this, 0x004a_21b0)?;
    peak_text_id(c, heading, 0x0046_e5f0)?;
    let subtitle = peak_object(c, this, 0x004a_21b8)?;
    if (track as i64) < 12 && (track as i64) >= 6 {
        let name = call(c, PEAK_EVENT_NAME, &[track])?;
        call(c, TEXT_SET_WIDE, &[subtitle, name])?;
    }
    let first = peak_object(c, this, 0x0046_e8c8)?;
    let second = peak_object(c, this, 0x0046_e8e0)?;
    let third = peak_object(c, this, 0x0046_e8f8)?;
    let fourth = peak_object(c, this, 0x0046_e908)?;
    let seconds_track = sx((track as u32).wrapping_sub(6)) < 3;
    if seconds_track {
        peak_text_id(c, first, 0x0046_e918)?;
        peak_text_id(c, third, 0x0046_e938)?;
        let word = read_game_mode_man(c, manager, |m| sx(m.time_limit));
        let text = peak_time_text(c, word, GP_SECONDS_SCALE)?;
        call(c, TEXT_SET_STRING, &[second, text])?;
        if c.lw(PEAK_DNF) != 0 {
            call(c, TEXT_SET_STRING, &[fourth, STR_DNF])?;
        } else {
            let word = c.lw(PEAK_TIME);
            let text = peak_time_text(c, word, GP_TIME_SCALE)?;
            call(c, TEXT_SET_STRING, &[fourth, text])?;
        }
    } else {
        peak_text_id(c, first, 0x0046_e950)?;
        peak_text_id(c, third, 0x0046_e970)?;
        // The old frame's 32-byte text buffer: scratch below the caller's stack pointer.
        lend(c, 0xe0, |c, buffer| -> Result<(), Unwound> {
            let count = read_game_mode_man(c, manager, |m| sx(m.point_target));
            call(c, SPRINTF, &[sx(buffer), FMT_INT_2, count])?;
            call(c, TEXT_SET_STRING, &[second, sx(buffer)])?;
            if c.lw(PEAK_DNF) == 0 {
                let time = c.lw(PEAK_TIME);
                call(c, SPRINTF, &[sx(buffer), FMT_INT_2, time])?;
                call(c, TEXT_SET_STRING, &[fourth, sx(buffer)])?;
            } else {
                call(c, TEXT_SET_STRING, &[fourth, STR_DNF])?;
            }
            Ok(())
        })?;
    }
    let caption = peak_object(c, this, 0x0046_e660)?;
    let player_offset = sx((player as u32) << 2);
    let status = c.lw(sx((player_offset as u32).wrapping_add(PEAK_STATUS)) as u32);
    let text = if status == 0 || status == 1 || status == 2 || status == 3 {
        0x0046_e670
    } else if seconds_track {
        0x0046_e980
    } else {
        0x0046_e998
    };
    peak_text_id(c, caption, text)?;
    let hidden = c.lw(sx((player_offset as u32).wrapping_add(PEAK_HIDDEN)) as u32);
    if hidden != 0 {
        vcall(c, caption, WIDGET_VTABLE, WIDGET_SET_VISIBLE, &[0])?;
    }
    let ids = [
        c.lw(PEAK_SLOT_IDS),
        c.lw(PEAK_SLOT_IDS + 4),
        c.lw(PEAK_SLOT_IDS + 8),
    ];
    for row in 0..5u32 {
        let hash = native_hash(&format!("{FMT_OVERLAY_OPT}{row}"));
        let screen = rd(c, this, state::SCREEN);
        let widget = call(c, PEAK_GET_OBJECT, &[screen, hash])?;
        if widget == 0 {
            continue;
        }
        if row < 3 {
            let id = ids[row as usize];
            let pointer = c.lw(((id as u32) << 2).wrapping_add(PEAK_SLOT_TEXTS));
            let hash = call(c, STR_HASH, &[pointer])?;
            call(c, TEXT_SET_ID, &[widget, hash])?;
            wr(c, widget, 0x18, id);
        } else {
            vcall(c, widget, WIDGET_VTABLE, WIDGET_SET_VISIBLE, &[0])?;
            vcall(c, widget, WIDGET_VTABLE, 0x40, &[1])?;
        }
    }
    Ok(0)
}

pub fn peak_results_init_a(c: &mut Cpu) {
    adapt(c, peak_results_init_a_entry)
}

fn peak_results_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(peak_results_init(c, this)?))
}

/// The replacements of this unit are not installed yet: the orchestrator installs after the
/// combined qualification (`CANDIDATES`).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x001c_a8a0,
        buy_popup_reset_params_a,
        "cUIStateBuyPopup_ResetParams",
    ),
    (
        0x001c_a900,
        buy_popup_set_song_credit_params_a,
        "cUIStateBuyPopup_SetSongCreditParams",
    ),
    (
        0x001c_a980,
        buy_popup_set_music_track_params_a,
        "cUIStateBuyPopup_SetMusicTrackParams",
    ),
    (
        0x001c_aa18,
        buy_popup_set_reward_item_params_a,
        "cUIStateBuyPopup_SetRewardItemParams",
    ),
    (
        0x001c_ab10,
        buy_popup_set_item_params_a,
        "cUIStateBuyPopup_SetItemParams",
    ),
    (0x001c_aba8, buy_popup_ctor_a, "cUIStateBuyPopup_ctor"),
    (0x001c_ac30, buy_popup_init_a, "cUIStateBuyPopup_Init"),
    (
        0x001c_ac98,
        buy_popup_on_widget_created_a,
        "cUIStateBuyPopup_OnWidgetCreated",
    ),
    (
        0x001c_aed8,
        buy_popup_on_widget_notify_a,
        "cUIStateBuyPopup_OnWidgetNotify",
    ),
    (
        0x001c_af00,
        buy_popup_on_widget_action_a,
        "cUIStateBuyPopup_OnWidgetAction",
    ),
    (
        0x001c_af58,
        buy_popup_set_uber_trick_params_a,
        "cUIStateBuyPopup_SetUberTrickParams",
    ),
    (
        0x001c_afc0,
        buy_popup_set_attrib_params_a,
        "cUIStateBuyPopup_SetAttribParams",
    ),
    (0x001d_ccf8, ui_input_base_v39_a, "UIInputBase_v39"),
    (0x001d_dc48, buy_popup_ctor_2_a, "cUIStateBuyPopup_ctor_2"),
    (0x001d_dc90, buy_popup_dtor_a, "cUIStateBuyPopup_dtor"),
    (
        0x001d_dcc8,
        buy_popup_set_song_credit_params_thunk_a,
        "cUIStateBuyPopup_SetSongCreditParams_Thunk",
    ),
    (
        0x001d_dce8,
        buy_popup_set_music_track_params_thunk_a,
        "cUIStateBuyPopup_SetMusicTrackParams_Thunk",
    ),
    (
        0x001d_dd08,
        buy_popup_set_reward_item_params_thunk_a,
        "cUIStateBuyPopup_SetRewardItemParams_Thunk",
    ),
    (
        0x001d_f3e0,
        rule_select_ctor_2_a,
        "cFEStateRuleSelect_ctor_2",
    ),
    (0x001d_f418, rule_select_dtor_a, "cFEStateRuleSelect_dtor"),
    (
        0x001d_f6a8,
        net_ssx_world_ctor_2_a,
        "cFEStateNetSSXWorld_ctor_2",
    ),
    (
        0x001d_f6e8,
        net_ssx_world_dtor_a,
        "cFEStateNetSSXWorld_dtor",
    ),
    (
        0x001d_f9d8,
        reward_gallery_ctor_2_a,
        "cFEStateRewardGallery_ctor_2",
    ),
    (
        0x001d_fa10,
        reward_gallery_dtor_a,
        "cFEStateRewardGallery_dtor",
    ),
    (
        0x001d_fe30,
        reward_gallery_toys_ctor_2_a,
        "cFEStateRewardGalleryToys_ctor_2",
    ),
    (
        0x001d_fe68,
        reward_gallery_toys_dtor_a,
        "cFEStateRewardGalleryToys_dtor",
    ),
    (
        0x001d_fec8,
        reward_gallery_toys_get_item_record_a,
        "cFEStateRewardGalleryToys_GetItemRecord",
    ),
    (
        0x001d_fed8,
        reward_gallery_toys_get_item_price_a,
        "cFEStateRewardGalleryToys_GetItemPrice",
    ),
    (
        0x001d_fef0,
        reward_gallery_toys_get_item_field0_e_a,
        "cFEStateRewardGalleryToys_GetItemField0E",
    ),
    (
        0x001d_fef8,
        reward_gallery_toys_get_item_name_a,
        "cFEStateRewardGalleryToys_GetItemName",
    ),
    (
        0x001d_ffd0,
        preview_reward_ctor_2_a,
        "cFEStatePreviewReward_ctor_2",
    ),
    (
        0x001e_0098,
        mountain_room_ctor_2_a,
        "cFEStateMountainRoom_ctor_2",
    ),
    (
        0x001e_00e0,
        mountain_room_hide_widget48_a,
        "cFEStateMountainRoom_HideWidget48",
    ),
    (0x001e_0740, feui_sound_v01_a, "FEUISound_v01"),
    (0x001e_0820, mp_circuit_ctor_2_a, "cFEStateMPCircuit_ctor_2"),
    (0x001e_0858, mp_circuit_dtor_a, "cFEStateMPCircuit_dtor"),
    (
        0x001e_08d8,
        select_persona_ctor_2_a,
        "cFEStateSelectPersona_ctor_2",
    ),
    (
        0x001e_0918,
        select_persona_dtor_a,
        "cFEStateSelectPersona_dtor",
    ),
    (
        0x001e_0a08,
        challenge_received_popup_ctor_2_a,
        "cFEStateChallengeReceivedPopup_ctor_2",
    ),
    (
        0x001e_0a50,
        challenge_received_popup_dtor_a,
        "cFEStateChallengeReceivedPopup_dtor",
    ),
    (0x001e_1108, ui_input_base_dtor_a, "UIInputBase_dtor"),
    (0x001e_1298, ui_input_base_set_port_a, "UIInputBase_SetPort"),
    (
        0x001e_3c00,
        message_center_ctor_a,
        "OVScreenMessageCenter_ctor",
    ),
    (
        0x001e_3d58,
        message_center_init_a,
        "OVScreenMessageCenter_Init",
    ),
    (
        0x001e_3ec0,
        message_center_on_widget_created_a,
        "OVScreenMessageCenter_OnWidgetCreated",
    ),
    (
        0x001e_4168,
        message_center_on_activate_a,
        "OVScreenMessageCenter_OnActivate",
    ),
    (
        0x001e_4200,
        message_center_on_widget_action_a,
        "OVScreenMessageCenter_OnWidgetAction",
    ),
    (
        0x001e_4458,
        message_center_update_button_text_a,
        "OVScreenMessageCenter_UpdateButtonText",
    ),
    (
        0x001e_4578,
        message_center_on_widget_notify_a,
        "OVScreenMessageCenter_OnWidgetNotify",
    ),
    (
        0x001e_4610,
        message_center_on_child_event_a,
        "OVScreenMessageCenter_OnChildEvent",
    ),
    (
        0x001e_4658,
        message_center_update_scroll_arrows_a,
        "OVScreenMessageCenter_UpdateScrollArrows",
    ),
    (
        0x001e_4758,
        message_center_update_count_text_a,
        "OVScreenMessageCenter_UpdateCountText",
    ),
    (
        0x001e_4840,
        message_center_hide_widget_a,
        "OVScreenMessageCenter_HideWidget",
    ),
    (
        0x001e_4878,
        message_center_show_widget_a,
        "OVScreenMessageCenter_ShowWidget",
    ),
    (
        0x001e_48b0,
        message_center_refresh_list_a,
        "OVScreenMessageCenter_RefreshList",
    ),
    (
        0x001e_4b80,
        message_center_get_group_variant_a,
        "OVScreenMessageCenter_GetGroupVariant",
    ),
    (
        0x001e_4c78,
        message_center_set_row_a,
        "OVScreenMessageCenter_SetRow",
    ),
    (
        0x001e_4f70,
        message_center_set_row_subject_a,
        "OVScreenMessageCenter_SetRowSubject",
    ),
    (
        0x001e_50c8,
        message_center_open_view_popup_a,
        "OVScreenMessageCenter_OpenViewPopup",
    ),
    (
        0x001e_5148,
        message_center_delete_message_a,
        "OVScreenMessageCenter_DeleteMessage",
    ),
    (
        0x001e_8e70,
        peak_results_update_a,
        "OVScreenPeakChallengeResults_Update",
    ),
    (
        0x001e_8e98,
        peak_results_on_widget_notify_a,
        "OVScreenPeakChallengeResults_OnWidgetNotify",
    ),
    (
        0x001e_8ea8,
        peak_results_on_widget_action_a,
        "OVScreenPeakChallengeResults_OnWidgetAction",
    ),
    (
        0x001e_8ed0,
        peak_results_on_activate_a,
        "OVScreenPeakChallengeResults_OnActivate",
    ),
    (
        0x0021_cae0,
        message_center_dtor_a,
        "OVScreenMessageCenter_dtor",
    ),
    (
        0x001e_8920,
        peak_results_init_a,
        "OVScreenPeakChallengeResults_Init",
    ),
    (
        0x0021_ce00,
        peak_results_dtor_a,
        "OVScreenPeakChallengeResults_dtor",
    ),
    (
        0x0021_ce28,
        peak_results_ctor_a,
        "OVScreenPeakChallengeResults_ctor",
    ),
    (
        0x001d_fa88,
        c_fe_state_reward_gallery_get_icon_path_a,
        "cFEStateRewardGallery_GetIconPath",
    ),
    (
        0x001d_faa8,
        c_fe_state_reward_gallery_v27_a,
        "cFEStateRewardGallery_v27",
    ),
    (
        0x001d_fad0,
        c_fe_state_reward_gallery_get_item_record_a,
        "cFEStateRewardGallery_GetItemRecord",
    ),
    (
        0x001d_fad8,
        c_fe_state_reward_gallery_get_item_price_a,
        "cFEStateRewardGallery_GetItemPrice",
    ),
    (
        0x001d_fae0,
        c_fe_state_reward_gallery_get_item_field0_e_a,
        "cFEStateRewardGallery_GetItemField0E",
    ),
    (
        0x001d_fae8,
        c_fe_state_reward_gallery_get_item_name_a,
        "cFEStateRewardGallery_GetItemName",
    ),
    (
        0x001e_0940,
        c_fe_state_select_persona_v29_a,
        "cFEStateSelectPersona_v29",
    ),
    (0x001e_1138, ui_input_base_v02_a, "UIInputBase_v02"),
    (0x001e_1140, ui_input_base_is_start_a, "UIInputBase_IsStart"),
    (
        0x001e_1148,
        ui_input_base_is_select_a,
        "UIInputBase_IsSelect",
    ),
    (0x001e_1150, ui_input_base_is_next_a, "UIInputBase_IsNext"),
    (
        0x001e_1158,
        ui_input_base_is_previous_a,
        "UIInputBase_IsPrevious",
    ),
    (
        0x001e_1160,
        ui_input_base_is_option_a,
        "UIInputBase_IsOption",
    ),
    (0x001e_1168, ui_input_base_is_misc_a, "UIInputBase_IsMisc"),
    (
        0x001e_1170,
        ui_input_base_is_next_held_a,
        "UIInputBase_IsNextHeld",
    ),
    (
        0x001e_1178,
        ui_input_base_is_previous_held_a,
        "UIInputBase_IsPreviousHeld",
    ),
    (
        0x001e_1180,
        ui_input_base_is_option_held_a,
        "UIInputBase_IsOptionHeld",
    ),
    (
        0x001e_1188,
        ui_input_base_is_misc_held_a,
        "UIInputBase_IsMiscHeld",
    ),
    (
        0x001e_1190,
        ui_input_base_is_next_released_a,
        "UIInputBase_IsNextReleased",
    ),
    (
        0x001e_1198,
        ui_input_base_is_previous_released_a,
        "UIInputBase_IsPreviousReleased",
    ),
    (
        0x001e_11a0,
        ui_input_base_is_option_released_a,
        "UIInputBase_IsOptionReleased",
    ),
    (
        0x001e_11a8,
        ui_input_base_is_misc_released_a,
        "UIInputBase_IsMiscReleased",
    ),
    (0x001e_11b0, ui_input_base_is_up_a, "UIInputBase_IsUp"),
    (0x001e_11b8, ui_input_base_is_down_a, "UIInputBase_IsDown"),
    (0x001e_11c0, ui_input_base_is_left_a, "UIInputBase_IsLeft"),
    (0x001e_11c8, ui_input_base_is_right_a, "UIInputBase_IsRight"),
    (
        0x001e_11d0,
        ui_input_base_is_up_held_a,
        "UIInputBase_IsUpHeld",
    ),
    (
        0x001e_11d8,
        ui_input_base_is_down_held_a,
        "UIInputBase_IsDownHeld",
    ),
    (
        0x001e_11e0,
        ui_input_base_is_left_held_a,
        "UIInputBase_IsLeftHeld",
    ),
    (
        0x001e_11e8,
        ui_input_base_is_right_held_a,
        "UIInputBase_IsRightHeld",
    ),
    (
        0x001e_11f0,
        ui_input_base_is_r_shift1_a,
        "UIInputBase_IsRShift1",
    ),
    (
        0x001e_11f8,
        ui_input_base_is_r_shift2_a,
        "UIInputBase_IsRShift2",
    ),
    (
        0x001e_1200,
        ui_input_base_is_l_shift1_a,
        "UIInputBase_IsLShift1",
    ),
    (
        0x001e_1208,
        ui_input_base_is_l_shift2_a,
        "UIInputBase_IsLShift2",
    ),
    (
        0x001e_1210,
        ui_input_base_is_r_shift1_held_a,
        "UIInputBase_IsRShift1Held",
    ),
    (
        0x001e_1218,
        ui_input_base_is_r_shift2_held_a,
        "UIInputBase_IsRShift2Held",
    ),
    (
        0x001e_1220,
        ui_input_base_is_l_shift1_held_a,
        "UIInputBase_IsLShift1Held",
    ),
    (
        0x001e_1228,
        ui_input_base_is_l_shift2_held_a,
        "UIInputBase_IsLShift2Held",
    ),
    (
        0x001e_1230,
        ui_input_base_is_cam_zoom_a,
        "UIInputBase_IsCamZoom",
    ),
    (
        0x001e_1238,
        ui_input_base_is_cam_pan_a,
        "UIInputBase_IsCamPan",
    ),
    (
        0x001e_1240,
        ui_input_base_is_cam_rotate_a,
        "UIInputBase_IsCamRotate",
    ),
    (
        0x001e_1278,
        ui_input_base_is_any_button_a,
        "UIInputBase_IsAnyButton",
    ),
    (0x001e_1280, ui_input_base_v41_a, "UIInputBase_v41"),
    (0x001e_1288, ui_input_base_v42_a, "UIInputBase_v42"),
    (0x001e_1290, ui_input_base_v43_a, "UIInputBase_v43"),
    (0x001e_12a0, ui_input_base_v45_a, "UIInputBase_v45"),
    (
        0x001e_8e90,
        ov_screen_peak_challenge_results_handle_input_a,
        "OVScreenPeakChallengeResults_HandleInput",
    ),
    (
        0x001d_faa0,
        c_fe_state_reward_gallery_v26_a,
        "cFEStateRewardGallery_v26",
    ),
    (
        0x001e_0ab8,
        c_fe_state_challenge_received_popup_transition_out_a,
        "cFEStateChallengeReceivedPopup_TransitionOut",
    ),
    (
        0x001d_fac0,
        c_fe_state_reward_gallery_init_buttons_a,
        "cFEStateRewardGallery_InitButtons",
    ),
    (
        0x001d_fac8,
        c_fe_state_reward_gallery_v29_a,
        "cFEStateRewardGallery_v29",
    ),
    (0x001e_0770, feui_sound_v03_a, "FEUISound_v03"),
    (0x001e_0778, feui_sound_v04_a, "FEUISound_v04"),
    (
        0x001e_0948,
        c_fe_state_select_persona_v32_a,
        "cFEStateSelectPersona_v32",
    ),
    (
        0x001e_12a8,
        ui_input_base_poll_usb_keyboard_a,
        "UIInputBase_PollUsbKeyboard",
    ),
    (
        0x001e_1248,
        ui_input_base_get_cam_zoom_a,
        "UIInputBase_GetCamZoom",
    ),
    (
        0x001e_1258,
        ui_input_base_get_cam_pan_a,
        "UIInputBase_GetCamPan",
    ),
    (
        0x001e_1268,
        ui_input_base_get_cam_rotate_a,
        "UIInputBase_GetCamRotate",
    ),
    (
        0x001e_3e30,
        message_center_shutdown_a,
        "OVScreenMessageCenter_Shutdown",
    ),
];

#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &str)] = &[
    (
        0x001c_a8a0,
        buy_popup_reset_params_a,
        "cUIStateBuyPopup_ResetParams",
    ),
    (
        0x001c_a900,
        buy_popup_set_song_credit_params_a,
        "cUIStateBuyPopup_SetSongCreditParams",
    ),
    (
        0x001c_a980,
        buy_popup_set_music_track_params_a,
        "cUIStateBuyPopup_SetMusicTrackParams",
    ),
    (
        0x001c_aa18,
        buy_popup_set_reward_item_params_a,
        "cUIStateBuyPopup_SetRewardItemParams",
    ),
    (
        0x001c_ab10,
        buy_popup_set_item_params_a,
        "cUIStateBuyPopup_SetItemParams",
    ),
    (0x001c_aba8, buy_popup_ctor_a, "cUIStateBuyPopup_ctor"),
    (0x001c_ac30, buy_popup_init_a, "cUIStateBuyPopup_Init"),
    (
        0x001c_ac98,
        buy_popup_on_widget_created_a,
        "cUIStateBuyPopup_OnWidgetCreated",
    ),
    (
        0x001c_aed8,
        buy_popup_on_widget_notify_a,
        "cUIStateBuyPopup_OnWidgetNotify",
    ),
    (
        0x001c_af00,
        buy_popup_on_widget_action_a,
        "cUIStateBuyPopup_OnWidgetAction",
    ),
    (
        0x001c_af58,
        buy_popup_set_uber_trick_params_a,
        "cUIStateBuyPopup_SetUberTrickParams",
    ),
    (
        0x001c_afc0,
        buy_popup_set_attrib_params_a,
        "cUIStateBuyPopup_SetAttribParams",
    ),
    (0x001d_ccf8, ui_input_base_v39_a, "UIInputBase_v39"),
    (0x001d_dc48, buy_popup_ctor_2_a, "cUIStateBuyPopup_ctor_2"),
    (0x001d_dc90, buy_popup_dtor_a, "cUIStateBuyPopup_dtor"),
    (
        0x001d_dcc8,
        buy_popup_set_song_credit_params_thunk_a,
        "cUIStateBuyPopup_SetSongCreditParams_Thunk",
    ),
    (
        0x001d_dce8,
        buy_popup_set_music_track_params_thunk_a,
        "cUIStateBuyPopup_SetMusicTrackParams_Thunk",
    ),
    (
        0x001d_dd08,
        buy_popup_set_reward_item_params_thunk_a,
        "cUIStateBuyPopup_SetRewardItemParams_Thunk",
    ),
    (
        0x001d_f3e0,
        rule_select_ctor_2_a,
        "cFEStateRuleSelect_ctor_2",
    ),
    (0x001d_f418, rule_select_dtor_a, "cFEStateRuleSelect_dtor"),
    (
        0x001d_f6a8,
        net_ssx_world_ctor_2_a,
        "cFEStateNetSSXWorld_ctor_2",
    ),
    (
        0x001d_f6e8,
        net_ssx_world_dtor_a,
        "cFEStateNetSSXWorld_dtor",
    ),
    (
        0x001d_f9d8,
        reward_gallery_ctor_2_a,
        "cFEStateRewardGallery_ctor_2",
    ),
    (
        0x001d_fa10,
        reward_gallery_dtor_a,
        "cFEStateRewardGallery_dtor",
    ),
    (
        0x001d_fe30,
        reward_gallery_toys_ctor_2_a,
        "cFEStateRewardGalleryToys_ctor_2",
    ),
    (
        0x001d_fe68,
        reward_gallery_toys_dtor_a,
        "cFEStateRewardGalleryToys_dtor",
    ),
    (
        0x001d_fec8,
        reward_gallery_toys_get_item_record_a,
        "cFEStateRewardGalleryToys_GetItemRecord",
    ),
    (
        0x001d_fed8,
        reward_gallery_toys_get_item_price_a,
        "cFEStateRewardGalleryToys_GetItemPrice",
    ),
    (
        0x001d_fef0,
        reward_gallery_toys_get_item_field0_e_a,
        "cFEStateRewardGalleryToys_GetItemField0E",
    ),
    (
        0x001d_fef8,
        reward_gallery_toys_get_item_name_a,
        "cFEStateRewardGalleryToys_GetItemName",
    ),
    (
        0x001d_ffd0,
        preview_reward_ctor_2_a,
        "cFEStatePreviewReward_ctor_2",
    ),
    (
        0x001e_0098,
        mountain_room_ctor_2_a,
        "cFEStateMountainRoom_ctor_2",
    ),
    (
        0x001e_00e0,
        mountain_room_hide_widget48_a,
        "cFEStateMountainRoom_HideWidget48",
    ),
    (0x001e_0740, feui_sound_v01_a, "FEUISound_v01"),
    (0x001e_0820, mp_circuit_ctor_2_a, "cFEStateMPCircuit_ctor_2"),
    (0x001e_0858, mp_circuit_dtor_a, "cFEStateMPCircuit_dtor"),
    (
        0x001e_08d8,
        select_persona_ctor_2_a,
        "cFEStateSelectPersona_ctor_2",
    ),
    (
        0x001e_0918,
        select_persona_dtor_a,
        "cFEStateSelectPersona_dtor",
    ),
    (
        0x001e_0a08,
        challenge_received_popup_ctor_2_a,
        "cFEStateChallengeReceivedPopup_ctor_2",
    ),
    (
        0x001e_0a50,
        challenge_received_popup_dtor_a,
        "cFEStateChallengeReceivedPopup_dtor",
    ),
    (0x001e_1108, ui_input_base_dtor_a, "UIInputBase_dtor"),
    (0x001e_1298, ui_input_base_set_port_a, "UIInputBase_SetPort"),
    (
        0x001e_3c00,
        message_center_ctor_a,
        "OVScreenMessageCenter_ctor",
    ),
    (
        0x001e_3d58,
        message_center_init_a,
        "OVScreenMessageCenter_Init",
    ),
    (
        0x001e_3e30,
        message_center_shutdown_a,
        "OVScreenMessageCenter_Shutdown",
    ),
    (
        0x001e_3ec0,
        message_center_on_widget_created_a,
        "OVScreenMessageCenter_OnWidgetCreated",
    ),
    (
        0x001e_4168,
        message_center_on_activate_a,
        "OVScreenMessageCenter_OnActivate",
    ),
    (
        0x001e_4200,
        message_center_on_widget_action_a,
        "OVScreenMessageCenter_OnWidgetAction",
    ),
    (
        0x001e_4458,
        message_center_update_button_text_a,
        "OVScreenMessageCenter_UpdateButtonText",
    ),
    (
        0x001e_4578,
        message_center_on_widget_notify_a,
        "OVScreenMessageCenter_OnWidgetNotify",
    ),
    (
        0x001e_4610,
        message_center_on_child_event_a,
        "OVScreenMessageCenter_OnChildEvent",
    ),
    (
        0x001e_4658,
        message_center_update_scroll_arrows_a,
        "OVScreenMessageCenter_UpdateScrollArrows",
    ),
    (
        0x001e_4758,
        message_center_update_count_text_a,
        "OVScreenMessageCenter_UpdateCountText",
    ),
    (
        0x001e_4840,
        message_center_hide_widget_a,
        "OVScreenMessageCenter_HideWidget",
    ),
    (
        0x001e_4878,
        message_center_show_widget_a,
        "OVScreenMessageCenter_ShowWidget",
    ),
    (
        0x001e_48b0,
        message_center_refresh_list_a,
        "OVScreenMessageCenter_RefreshList",
    ),
    (
        0x001e_4b80,
        message_center_get_group_variant_a,
        "OVScreenMessageCenter_GetGroupVariant",
    ),
    (
        0x001e_4c78,
        message_center_set_row_a,
        "OVScreenMessageCenter_SetRow",
    ),
    (
        0x001e_4f70,
        message_center_set_row_subject_a,
        "OVScreenMessageCenter_SetRowSubject",
    ),
    (
        0x001e_50c8,
        message_center_open_view_popup_a,
        "OVScreenMessageCenter_OpenViewPopup",
    ),
    (
        0x001e_5148,
        message_center_delete_message_a,
        "OVScreenMessageCenter_DeleteMessage",
    ),
    (
        0x001e_8e70,
        peak_results_update_a,
        "OVScreenPeakChallengeResults_Update",
    ),
    (
        0x001e_8e98,
        peak_results_on_widget_notify_a,
        "OVScreenPeakChallengeResults_OnWidgetNotify",
    ),
    (
        0x001e_8ea8,
        peak_results_on_widget_action_a,
        "OVScreenPeakChallengeResults_OnWidgetAction",
    ),
    (
        0x001e_8ed0,
        peak_results_on_activate_a,
        "OVScreenPeakChallengeResults_OnActivate",
    ),
    (
        0x0021_cae0,
        message_center_dtor_a,
        "OVScreenMessageCenter_dtor",
    ),
    (
        0x001e_8920,
        peak_results_init_a,
        "OVScreenPeakChallengeResults_Init",
    ),
    (
        0x0021_ce00,
        peak_results_dtor_a,
        "OVScreenPeakChallengeResults_dtor",
    ),
    (
        0x0021_ce28,
        peak_results_ctor_a,
        "OVScreenPeakChallengeResults_ctor",
    ),
    (
        0x001d_fa88,
        c_fe_state_reward_gallery_get_icon_path_a,
        "cFEStateRewardGallery_GetIconPath",
    ),
    (
        0x001d_faa8,
        c_fe_state_reward_gallery_v27_a,
        "cFEStateRewardGallery_v27",
    ),
    (
        0x001d_fad0,
        c_fe_state_reward_gallery_get_item_record_a,
        "cFEStateRewardGallery_GetItemRecord",
    ),
    (
        0x001d_fad8,
        c_fe_state_reward_gallery_get_item_price_a,
        "cFEStateRewardGallery_GetItemPrice",
    ),
    (
        0x001d_fae0,
        c_fe_state_reward_gallery_get_item_field0_e_a,
        "cFEStateRewardGallery_GetItemField0E",
    ),
    (
        0x001d_fae8,
        c_fe_state_reward_gallery_get_item_name_a,
        "cFEStateRewardGallery_GetItemName",
    ),
    (
        0x001e_0940,
        c_fe_state_select_persona_v29_a,
        "cFEStateSelectPersona_v29",
    ),
    (0x001e_1138, ui_input_base_v02_a, "UIInputBase_v02"),
    (0x001e_1140, ui_input_base_is_start_a, "UIInputBase_IsStart"),
    (
        0x001e_1148,
        ui_input_base_is_select_a,
        "UIInputBase_IsSelect",
    ),
    (0x001e_1150, ui_input_base_is_next_a, "UIInputBase_IsNext"),
    (
        0x001e_1158,
        ui_input_base_is_previous_a,
        "UIInputBase_IsPrevious",
    ),
    (
        0x001e_1160,
        ui_input_base_is_option_a,
        "UIInputBase_IsOption",
    ),
    (0x001e_1168, ui_input_base_is_misc_a, "UIInputBase_IsMisc"),
    (
        0x001e_1170,
        ui_input_base_is_next_held_a,
        "UIInputBase_IsNextHeld",
    ),
    (
        0x001e_1178,
        ui_input_base_is_previous_held_a,
        "UIInputBase_IsPreviousHeld",
    ),
    (
        0x001e_1180,
        ui_input_base_is_option_held_a,
        "UIInputBase_IsOptionHeld",
    ),
    (
        0x001e_1188,
        ui_input_base_is_misc_held_a,
        "UIInputBase_IsMiscHeld",
    ),
    (
        0x001e_1190,
        ui_input_base_is_next_released_a,
        "UIInputBase_IsNextReleased",
    ),
    (
        0x001e_1198,
        ui_input_base_is_previous_released_a,
        "UIInputBase_IsPreviousReleased",
    ),
    (
        0x001e_11a0,
        ui_input_base_is_option_released_a,
        "UIInputBase_IsOptionReleased",
    ),
    (
        0x001e_11a8,
        ui_input_base_is_misc_released_a,
        "UIInputBase_IsMiscReleased",
    ),
    (0x001e_11b0, ui_input_base_is_up_a, "UIInputBase_IsUp"),
    (0x001e_11b8, ui_input_base_is_down_a, "UIInputBase_IsDown"),
    (0x001e_11c0, ui_input_base_is_left_a, "UIInputBase_IsLeft"),
    (0x001e_11c8, ui_input_base_is_right_a, "UIInputBase_IsRight"),
    (
        0x001e_11d0,
        ui_input_base_is_up_held_a,
        "UIInputBase_IsUpHeld",
    ),
    (
        0x001e_11d8,
        ui_input_base_is_down_held_a,
        "UIInputBase_IsDownHeld",
    ),
    (
        0x001e_11e0,
        ui_input_base_is_left_held_a,
        "UIInputBase_IsLeftHeld",
    ),
    (
        0x001e_11e8,
        ui_input_base_is_right_held_a,
        "UIInputBase_IsRightHeld",
    ),
    (
        0x001e_11f0,
        ui_input_base_is_r_shift1_a,
        "UIInputBase_IsRShift1",
    ),
    (
        0x001e_11f8,
        ui_input_base_is_r_shift2_a,
        "UIInputBase_IsRShift2",
    ),
    (
        0x001e_1200,
        ui_input_base_is_l_shift1_a,
        "UIInputBase_IsLShift1",
    ),
    (
        0x001e_1208,
        ui_input_base_is_l_shift2_a,
        "UIInputBase_IsLShift2",
    ),
    (
        0x001e_1210,
        ui_input_base_is_r_shift1_held_a,
        "UIInputBase_IsRShift1Held",
    ),
    (
        0x001e_1218,
        ui_input_base_is_r_shift2_held_a,
        "UIInputBase_IsRShift2Held",
    ),
    (
        0x001e_1220,
        ui_input_base_is_l_shift1_held_a,
        "UIInputBase_IsLShift1Held",
    ),
    (
        0x001e_1228,
        ui_input_base_is_l_shift2_held_a,
        "UIInputBase_IsLShift2Held",
    ),
    (
        0x001e_1230,
        ui_input_base_is_cam_zoom_a,
        "UIInputBase_IsCamZoom",
    ),
    (
        0x001e_1238,
        ui_input_base_is_cam_pan_a,
        "UIInputBase_IsCamPan",
    ),
    (
        0x001e_1240,
        ui_input_base_is_cam_rotate_a,
        "UIInputBase_IsCamRotate",
    ),
    (
        0x001e_1278,
        ui_input_base_is_any_button_a,
        "UIInputBase_IsAnyButton",
    ),
    (0x001e_1280, ui_input_base_v41_a, "UIInputBase_v41"),
    (0x001e_1288, ui_input_base_v42_a, "UIInputBase_v42"),
    (0x001e_1290, ui_input_base_v43_a, "UIInputBase_v43"),
    (0x001e_12a0, ui_input_base_v45_a, "UIInputBase_v45"),
    (
        0x001e_8e90,
        ov_screen_peak_challenge_results_handle_input_a,
        "OVScreenPeakChallengeResults_HandleInput",
    ),
    (
        0x001d_faa0,
        c_fe_state_reward_gallery_v26_a,
        "cFEStateRewardGallery_v26",
    ),
    (
        0x001e_0ab8,
        c_fe_state_challenge_received_popup_transition_out_a,
        "cFEStateChallengeReceivedPopup_TransitionOut",
    ),
    (
        0x001d_fac0,
        c_fe_state_reward_gallery_init_buttons_a,
        "cFEStateRewardGallery_InitButtons",
    ),
    (
        0x001d_fac8,
        c_fe_state_reward_gallery_v29_a,
        "cFEStateRewardGallery_v29",
    ),
    (0x001e_0770, feui_sound_v03_a, "FEUISound_v03"),
    (0x001e_0778, feui_sound_v04_a, "FEUISound_v04"),
    (
        0x001e_0948,
        c_fe_state_select_persona_v32_a,
        "cFEStateSelectPersona_v32",
    ),
    (
        0x001e_12a8,
        ui_input_base_poll_usb_keyboard_a,
        "UIInputBase_PollUsbKeyboard",
    ),
    (
        0x001e_1248,
        ui_input_base_get_cam_zoom_a,
        "UIInputBase_GetCamZoom",
    ),
    (
        0x001e_1258,
        ui_input_base_get_cam_pan_a,
        "UIInputBase_GetCamPan",
    ),
    (
        0x001e_1268,
        ui_input_base_get_cam_rotate_a,
        "UIInputBase_GetCamRotate",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T1, T2, T3};

    // This module's private data range, gate word and magic (assignments.json, writer 5).
    const DATA: u32 = 0x0130_0000;
    const GATE: u32 = 0x0130_f000;
    const MAGIC: u32 = 0x4e31_3605;
    /// The state object under test (0x1000 bytes of random words, then the wired fields).
    const THIS: u32 = DATA;
    const ENGINE: u32 = DATA + 0x1000;
    const OWNER_STRINGS: u32 = DATA + 0x1100;
    const MANAGER: u32 = DATA + 0x1200;
    const MANAGER_VT: u32 = DATA + 0x1300;
    const ITEM: u32 = DATA + 0x1400;
    const MENU: u32 = DATA + 0x1500;
    const INBOX: u32 = DATA + 0x1600;
    const SCREEN: u32 = DATA + 0x1700;
    const CUSTOM: u32 = DATA + 0x1800;
    const STACK_OBJECT: u32 = DATA + 0x1900;
    const POPUP: u32 = DATA + 0x1a00;
    const NAMES: u32 = DATA + 0x1b00;
    const WIDGETS: u32 = DATA + 0x2000;
    const WIDGET_VT: u32 = DATA + 0x3000;
    const ANSWERS: u32 = DATA + 0x4000;
    const JOURNAL: u32 = DATA + 0x4400;
    const COUNT: u32 = DATA + 0x5404;
    const UNWIND_AT: u32 = DATA + 0x5408;
    const SEED: u32 = DATA + 0x540c;
    const RESULT: u32 = DATA + 0x5410;
    /// The entry under test and, for `SetRowSubject`, the category `IsMessageOfType` accepts.
    const ENTRY_WORD: u32 = DATA + 0x5414;
    const SUBJECT_TYPE: u32 = DATA + 0x5418;
    const MAX_CALLS: u32 = 128;
    /// Every virtual slot of the fixture's tables points at this hooked, otherwise unused target.
    const VIRT: u32 = 0x0020_0ac0;
    /// The formats the old body sprintf's a widget name with: a private stack buffer that only
    /// `StrHash` reads. The typed side formats and hashes natively; both calls are mapped away.
    const LOOKUP_FORMATS: [u32; 11] = [
        0x0046_e140,
        0x0046_e160,
        0x0046_e180,
        0x0046_e1a0,
        0x0046_e1c0,
        0x0046_e010,
        0x0046_e020,
        0x004a_20f8,
        0x0046_e030,
        0x0046_e040,
        0x0046_e4c0,
    ];
    const VALS: [u64; 8] = [
        0,
        1,
        2,
        3,
        0x1_0000_0005,
        u64::MAX,
        0x8000_0000,
        0x7fff_ffff,
    ];
    const FLAGS: [u64; 6] = [0, 1, 2, 3, 0x1_0000_0001, u64::MAX];

    fn wide(pointer: u32, seed: u32) -> u64 {
        match seed % 3 {
            0 => pointer as u64,
            1 => 0x1234_5678_0000_0000 | pointer as u64,
            _ => 0xffff_ffff_0000_0000 | pointer as u64,
        }
    }

    fn widget(k: u32) -> u32 {
        WIDGETS + 0x100 * (k % 16)
    }

    fn private_stack(pointer: u64) -> bool {
        (difftest::SP - 0x1000..difftest::SP).contains(&(pointer as u32))
    }

    fn internal(target: u32, a0: u64, a1: u64) -> bool {
        (target == SPRINTF && LOOKUP_FORMATS.contains(&(a1 as u32)) && private_stack(a0))
            || (target == STR_HASH && private_stack(a0))
    }

    fn map(_c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        if internal(call[0] as u32, call[1], call[2]) {
            return fakes::Map::Drop(0);
        }
        fakes::Map::Keep
    }

    macro_rules! fake_slots {
        ($(($name:ident, $module:ident, $slot:ident, $old:ident, $target:expr)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c);
                    }
                    fake(c, $target);
                }
            )*

            fn install_fakes() {
                $(fakes::hook(
                    ssx3_game_base::ports::named(stringify!(ee::$module::$slot)), $name);)*
            }
        };
    }

    // Every guest callee of the candidates: the callees answer from a per-seed table.
    fake_slots!(
        (
            fake_00146e98,
            s01,
            OVERRIDE_00146E98,
            f_00146e98__generated,
            0x0014_6e98
        ),
        (
            fake_0014dc80,
            s01,
            OVERRIDE_0014DC80,
            f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            fake_0014dd58,
            s01,
            OVERRIDE_0014DD58,
            f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            fake_00198af0,
            s03,
            OVERRIDE_00198AF0,
            f_00198af0__generated,
            0x0019_8af0
        ),
        (
            fake_001a1cd0,
            s03,
            OVERRIDE_001A1CD0,
            f_001a1cd0__generated,
            0x001a_1cd0
        ),
        (
            fake_001a8500,
            s03,
            OVERRIDE_001A8500,
            f_001a8500__generated,
            0x001a_8500
        ),
        (
            fake_001a85d0,
            s03,
            OVERRIDE_001A85D0,
            f_001a85d0__generated,
            0x001a_85d0
        ),
        (
            fake_001ca8a0,
            s04,
            OVERRIDE_001CA8A0,
            f_001ca8a0__generated,
            0x001c_a8a0
        ),
        (
            fake_001ca900,
            s04,
            OVERRIDE_001CA900,
            f_001ca900__generated,
            0x001c_a900
        ),
        (
            fake_001ca980,
            s04,
            OVERRIDE_001CA980,
            f_001ca980__generated,
            0x001c_a980
        ),
        (
            fake_001caa18,
            s04,
            OVERRIDE_001CAA18,
            f_001caa18__generated,
            0x001c_aa18
        ),
        (
            fake_001d00c0,
            s04,
            OVERRIDE_001D00C0,
            f_001d00c0__generated,
            0x001d_00c0
        ),
        (
            fake_001dfac8,
            s04,
            OVERRIDE_001DFAC8,
            f_001dfac8__generated,
            0x001d_fac8
        ),
        (
            fake_001e2bb8,
            s04,
            OVERRIDE_001E2BB8,
            f_001e2bb8__generated,
            0x001e_2bb8
        ),
        (
            fake_001e2c80,
            s04,
            OVERRIDE_001E2C80,
            f_001e2c80__generated,
            0x001e_2c80
        ),
        (
            fake_001e2d58,
            s04,
            OVERRIDE_001E2D58,
            f_001e2d58__generated,
            0x001e_2d58
        ),
        (
            fake_001e2dc0,
            s04,
            OVERRIDE_001E2DC0,
            f_001e2dc0__generated,
            0x001e_2dc0
        ),
        (
            fake_001e2ea0,
            s04,
            OVERRIDE_001E2EA0,
            f_001e2ea0__generated,
            0x001e_2ea0
        ),
        (
            fake_001e31b8,
            s04,
            OVERRIDE_001E31B8,
            f_001e31b8__generated,
            0x001e_31b8
        ),
        (
            fake_001e33e8,
            s04,
            OVERRIDE_001E33E8,
            f_001e33e8__generated,
            0x001e_33e8
        ),
        (
            fake_001e3408,
            s04,
            OVERRIDE_001E3408,
            f_001e3408__generated,
            0x001e_3408
        ),
        (
            fake_001e3620,
            s04,
            OVERRIDE_001E3620,
            f_001e3620__generated,
            0x001e_3620
        ),
        (
            fake_001e3650,
            s04,
            OVERRIDE_001E3650,
            f_001e3650__generated,
            0x001e_3650
        ),
        (
            fake_001e3680,
            s04,
            OVERRIDE_001E3680,
            f_001e3680__generated,
            0x001e_3680
        ),
        (
            fake_001e39f8,
            s04,
            OVERRIDE_001E39F8,
            f_001e39f8__generated,
            0x001e_39f8
        ),
        (
            fake_001e3a30,
            s04,
            OVERRIDE_001E3A30,
            f_001e3a30__generated,
            0x001e_3a30
        ),
        (
            fake_001e3a78,
            s04,
            OVERRIDE_001E3A78,
            f_001e3a78__generated,
            0x001e_3a78
        ),
        (
            fake_001e4458,
            s04,
            OVERRIDE_001E4458,
            f_001e4458__generated,
            0x001e_4458
        ),
        (
            fake_001e4578,
            s04,
            OVERRIDE_001E4578,
            f_001e4578__generated,
            0x001e_4578
        ),
        (
            fake_001e4658,
            s04,
            OVERRIDE_001E4658,
            f_001e4658__generated,
            0x001e_4658
        ),
        (
            fake_001e4758,
            s04,
            OVERRIDE_001E4758,
            f_001e4758__generated,
            0x001e_4758
        ),
        (
            fake_001e4840,
            s04,
            OVERRIDE_001E4840,
            f_001e4840__generated,
            0x001e_4840
        ),
        (
            fake_001e4878,
            s04,
            OVERRIDE_001E4878,
            f_001e4878__generated,
            0x001e_4878
        ),
        (
            fake_001e48b0,
            s04,
            OVERRIDE_001E48B0,
            f_001e48b0__generated,
            0x001e_48b0
        ),
        (
            fake_001e4b80,
            s04,
            OVERRIDE_001E4B80,
            f_001e4b80__generated,
            0x001e_4b80
        ),
        (
            fake_001e4c78,
            s04,
            OVERRIDE_001E4C78,
            f_001e4c78__generated,
            0x001e_4c78
        ),
        (
            fake_001e4f70,
            s04,
            OVERRIDE_001E4F70,
            f_001e4f70__generated,
            0x001e_4f70
        ),
        (
            fake_001e50c8,
            s04,
            OVERRIDE_001E50C8,
            f_001e50c8__generated,
            0x001e_50c8
        ),
        (
            fake_001e5148,
            s04,
            OVERRIDE_001E5148,
            f_001e5148__generated,
            0x001e_5148
        ),
        (
            fake_001e51d0,
            s04,
            OVERRIDE_001E51D0,
            f_001e51d0__generated,
            0x001e_51d0
        ),
        (
            fake_001fd190,
            s04,
            OVERRIDE_001FD190,
            f_001fd190__generated,
            0x001f_d190
        ),
        (
            fake_00200ac0,
            s05,
            OVERRIDE_00200AC0,
            f_00200ac0__generated,
            0x0020_0ac0
        ),
        (
            fake_0020a1a8,
            s05,
            OVERRIDE_0020A1A8,
            f_0020a1a8__generated,
            0x0020_a1a8
        ),
        (
            fake_0020a380,
            s05,
            OVERRIDE_0020A380,
            f_0020a380__generated,
            0x0020_a380
        ),
        (
            fake_0020a430,
            s05,
            OVERRIDE_0020A430,
            f_0020a430__generated,
            0x0020_a430
        ),
        (
            fake_0020d110,
            s05,
            OVERRIDE_0020D110,
            f_0020d110__generated,
            0x0020_d110
        ),
        (
            fake_0020d190,
            s05,
            OVERRIDE_0020D190,
            f_0020d190__generated,
            0x0020_d190
        ),
        (
            fake_0020e900,
            s05,
            OVERRIDE_0020E900,
            f_0020e900__generated,
            0x0020_e900
        ),
        (
            fake_0028b180,
            s07,
            OVERRIDE_0028B180,
            f_0028b180__generated,
            0x0028_b180
        ),
        (
            fake_00294f78,
            s08,
            OVERRIDE_00294F78,
            f_00294f78__generated,
            0x0029_4f78
        ),
        (
            fake_002c26d0,
            s08,
            OVERRIDE_002C26D0,
            f_002c26d0__generated,
            0x002c_26d0
        ),
        (
            fake_00317670,
            s10,
            OVERRIDE_00317670,
            f_00317670__generated,
            0x0031_7670
        ),
        (
            fake_00317d70,
            s10,
            OVERRIDE_00317D70,
            f_00317d70__generated,
            0x0031_7d70
        ),
        (
            fake_00317e50,
            s10,
            OVERRIDE_00317E50,
            f_00317e50__generated,
            0x0031_7e50
        ),
        (
            fake_00318260,
            s10,
            OVERRIDE_00318260,
            f_00318260__generated,
            0x0031_8260
        ),
        (
            fake_00397cc0,
            s13,
            OVERRIDE_00397CC0,
            f_00397cc0__generated,
            0x0039_7cc0
        ),
        (
            fake_00398380,
            s13,
            OVERRIDE_00398380,
            f_00398380__generated,
            0x0039_8380
        ),
        (
            fake_0039b760,
            s13,
            OVERRIDE_0039B760,
            f_0039b760__generated,
            0x0039_b760
        ),
        (
            fake_0039b960,
            s13,
            OVERRIDE_0039B960,
            f_0039b960__generated,
            0x0039_b960
        ),
        (
            fake_0039c778,
            s13,
            OVERRIDE_0039C778,
            f_0039c778__generated,
            0x0039_c778
        ),
        (
            fake_0039c870,
            s13,
            OVERRIDE_0039C870,
            f_0039c870__generated,
            0x0039_c870
        ),
        (
            fake_0039d860,
            s13,
            OVERRIDE_0039D860,
            f_0039d860__generated,
            0x0039_d860
        ),
        (
            fake_0039e2a0,
            s13,
            OVERRIDE_0039E2A0,
            f_0039e2a0__generated,
            0x0039_e2a0
        ),
        (
            fake_0039e318,
            s13,
            OVERRIDE_0039E318,
            f_0039e318__generated,
            0x0039_e318
        ),
        (
            fake_0039e390,
            s13,
            OVERRIDE_0039E390,
            f_0039e390__generated,
            0x0039_e390
        ),
        (
            fake_0039e4c0,
            s13,
            OVERRIDE_0039E4C0,
            f_0039e4c0__generated,
            0x0039_e4c0
        ),
        (
            fake_0039e8b8,
            s13,
            OVERRIDE_0039E8B8,
            f_0039e8b8__generated,
            0x0039_e8b8
        ),
        (
            fake_0039e948,
            s13,
            OVERRIDE_0039E948,
            f_0039e948__generated,
            0x0039_e948
        ),
        (
            fake_0039f190,
            s13,
            OVERRIDE_0039F190,
            f_0039f190__generated,
            0x0039_f190
        ),
        (
            fake_0039f290,
            s13,
            OVERRIDE_0039F290,
            f_0039f290__generated,
            0x0039_f290
        ),
        (
            fake_003a0c50,
            s13,
            OVERRIDE_003A0C50,
            f_003a0c50__generated,
            0x003a_0c50
        ),
        (
            fake_003a0e90,
            s13,
            OVERRIDE_003A0E90,
            f_003a0e90__generated,
            0x003a_0e90
        ),
        (
            fake_003a1000,
            s13,
            OVERRIDE_003A1000,
            f_003a1000__generated,
            0x003a_1000
        ),
        (
            fake_003e6448,
            s14,
            OVERRIDE_003E6448,
            f_003e6448__generated,
            0x003e_6448
        ),
        (
            fake_004139f8,
            s15,
            OVERRIDE_004139F8,
            f_004139f8__generated,
            0x0041_39f8
        ),
        (
            fake_00417828,
            s15,
            OVERRIDE_00417828,
            f_00417828__generated,
            0x0041_7828
        ),
    );

    /// Registers beyond a3 that the callee really reads (recorded in the journal).
    fn journalled(target: u32) -> bool {
        matches!(target, BUY_REWARD_ITEM | MC_SET_ROW | MC_VIEW_POPUP_CTOR)
    }

    const COUNTS: [u64; 9] = [0, 1, 2, 3, 5, 8, 9, 12, 0x1_0000_0002];
    const FRAMES: [u64; 5] = [0xffff, 3, 0x1_0000_ffff, 0x1_0005, 0];

    /// `sprintf(buf, format, argument)` for the `%d` formats the old bodies use.
    fn format_c(c: &mut Cpu, format: u32, argument: u32) -> Vec<u8> {
        let mut out = Vec::new();
        let mut cursor = format;
        loop {
            let byte = c.lbu(cursor) as u8;
            cursor += 1;
            if byte == 0 {
                break;
            }
            if byte == b'%' {
                let spec = c.lbu(cursor) as u8;
                cursor += 1;
                assert!(spec == b'd', "unexpected format");
                out.extend_from_slice((argument as i32).to_string().as_bytes());
            } else {
                out.push(byte);
            }
        }
        out
    }

    fn fake(c: &mut Cpu, target: u32) {
        let (a0, a1, a2) = (c.g[A0][0], c.g[A1][0], c.g[A2][0]);
        // The old body's private sprintf/StrHash pairs take no call index, answer-table slot or
        // unwind point, so both sides see the same indices.
        let private = internal(target, a0, a1);
        let n = c.bus.read32(COUNT);
        if !private {
            assert!(n < MAX_CALLS, "unbounded fixture");
            c.bus.write32(COUNT, n + 1);
        }
        let seed = c.bus.read32(SEED);
        if !private && journalled(target) {
            let record = JOURNAL + n * 0x10;
            c.bus.write32(record, target);
            c.bus.write64(record + 8, c.g[T0][0]);
        }
        let hash = if target == STR_HASH && (a0 as u32) < 0x0200_0000 {
            sx(crate::ui_boundaries::str_hash(c, a0 as u32))
        } else {
            0
        };
        let mut formatted = 0;
        if private && target == SPRINTF {
            let text = format_c(c, a1 as u32, a2 as u32);
            for (i, byte) in text.iter().enumerate() {
                c.bus.write8(a0 as u32 + i as u32, *byte);
            }
            c.bus.write8(a0 as u32 + text.len() as u32, 0);
            formatted = text.len() as u64;
        }
        fakes::fake_call(c, target);
        if private {
            c.g[V0][0] = if target == STR_HASH { hash } else { formatted };
            return;
        }
        let mut answer = c.bus.read64(ANSWERS + 8 * n);
        match target {
            STR_HASH => answer = hash,
            // `SetRowSubject` picks its format from the category the fixture accepts.
            MC_IS_MESSAGE_OF_TYPE if c.bus.read32(ENTRY_WORD) == 0x001e_4f70 => {
                answer = (a0 == c.bus.read32(SUBJECT_TYPE) as u64) as u64
            }
            CREATE_SCREEN => answer = if seed % 5 == 0 { 0 } else { sx(SCREEN) },
            MC_GET_INBOX => answer = sx(INBOX),
            ALLOC | MC_VIEW_POPUP_CTOR => answer = sx(POPUP),
            MC_GET_MESSAGE_COUNT | MC_COUNT_GROUP | MC_GET_UNREAD_COUNT => {
                answer = COUNTS[(answer % 9) as usize]
            }
            MC_GET_MESSAGE_ID | MC_GROUP_MESSAGE_ID => answer &= 7,
            MC_SCREEN_FIND_FRAME => answer = FRAMES[(answer % 5) as usize],
            MC_IS_FLAG_SET => answer &= 3,
            PEAK_BE_PLAYER_SLOT => answer &= 3,
            PEAK_GET_OBJECT => {
                answer = if answer & 3 == 0 {
                    0
                } else {
                    sx(widget(answer as u32))
                }
            }
            _ => {}
        }
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix((target as u64) << 32 ^ (n as u64) << 8 ^ i as u64);
        }
        c.g[V0][0] = answer;
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    fn fill_table(c: &mut Cpu, base: u32, seed: u32) {
        for slot in (0..0x200u32).step_by(8) {
            let delta = [0i16, 4, -4, 8][((seed + slot / 8) % 4) as usize];
            c.bus.write16(base + slot, delta as u16);
            c.bus.write32(base + slot + 4, VIRT);
        }
    }

    fn fill_random(c: &mut Cpu, rng: &mut difftest::Rng, base: u32, bytes: u32) {
        for offset in (0..bytes).step_by(4) {
            c.bus.write32(base + offset, rng.next_u32());
        }
    }

    fn put_string(c: &mut Cpu, address: u32, text: &str) {
        for (i, byte) in text.bytes().enumerate() {
            c.bus.write8(address + i as u32, byte);
        }
        c.bus.write8(address + text.len() as u32, 0);
    }

    fn hash_of(c: &mut Cpu, string: u32) -> u64 {
        sx(crate::ui_boundaries::str_hash(c, string))
    }

    fn put(c: &mut Cpu, a0: u64, a1: u64, a2: u64, a3: u64, t0: u64) {
        c.g[A0][0] = a0;
        c.g[A1][0] = a1;
        c.g[A2][0] = a2;
        c.g[A3][0] = a3;
        c.g[T0][0] = t0;
    }

    fn widget_or_zero(rng: &mut difftest::Rng) -> u32 {
        let r = rng.next_u32();
        if r % 6 == 0 { 0 } else { widget(r / 6) }
    }

    /// The message-center object: every pointer field points at a widget (or is empty), the
    /// menu, screen and engine are wired, the popup item/definition tables are small.
    fn message_center_object(c: &mut Cpu, rng: &mut difftest::Rng, seed: u32) {
        c.bus.write32(THIS + 0x10, ENGINE);
        c.bus.write32(THIS + 0x18, [0, 1, 2, 3][seed as usize % 4]);
        c.bus.write32(THIS + 0x20, widget(seed));
        for offset in (0x9c..0x148u32).step_by(4) {
            let word = widget_or_zero(rng);
            c.bus.write32(THIS + offset, word);
        }
        c.bus.write32(THIS + 0x144, MENU);
        for offset in (0x148..0x164u32).step_by(4) {
            let word = widget_or_zero(rng);
            c.bus.write32(THIS + offset, word);
        }
        c.bus.write32(THIS + 0x170, [0, 1][(seed / 2) as usize % 2]);
        c.bus.write32(
            THIS + 0x174,
            [0, 1, 2, 3, 5, 8, 12][(seed / 3) as usize % 7],
        );
        c.bus.write32(THIS + 0x17c, SCREEN);
        c.bus.write32(MENU + 8, WIDGET_VT);
        c.bus
            .write8(MENU + 0x95, [0, 1, 2, 3, 5, 9][(seed / 5) as usize % 6]);
        c.bus.write32(SCREEN + 0xd0, CUSTOM);
        c.bus.write32(CUSTOM + 0x10, STACK_OBJECT);
        for k in 0..16 {
            c.bus.write32(widget(k) + 0x18, rng.next_u32() & 7);
        }
    }

    /// The `%d` formats the old bodies sprintf into a small stack buffer (`LOOKUP_FORMATS`),
    /// as the typed code documents them: the row widget names (`ROW_NAME_PREFIXES`, in the
    /// order the old loop tries them), the subject texts of `SetRowSubject` and the option rows
    /// of the peak results. On hash words the format has conversions the private `sprintf`
    /// does not know, or runs on and overwrites the saved return address.
    fn lookup_formats(c: &mut Cpu) {
        for (format, text) in [
            (0x0046_e010, "UnreadMail%d"),
            (0x0046_e020, "FAQIcon%d"),
            (0x004a_20f8, "From%d"),
            (0x0046_e030, "Subject%d"),
            (0x0046_e040, "Number%d"),
            (FMT_SUBJECT_LOSS, "Loss level %d"),
            (FMT_SUBJECT_WIN, "Win level %d"),
            (FMT_SUBJECT_AGGRESSION, "Aggression %d"),
            (FMT_SUBJECT_FORESHADOW, "Foreshadow %d"),
            (FMT_SUBJECT_BEAT_PEAK, "Beat peak %d"),
            (0x0046_e4c0, "overlayOpt%d"),
        ] {
            put_string(c, format, text);
        }
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut rng = fakes::machine(c, seed, 0x4e31_3605_0000_0000 ^ entry as u64, 0);
        difftest::elf_image(c);
        if matches!(entry, 0x001e_3ec0 | 0x001e_4f70 | 0x001e_8920) {
            lookup_formats(c);
        }
        install_fakes();
        c.bus.write32(GATE, MAGIC);
        c.pc = entry;
        c.bus.write32(COUNT, 0);
        c.bus.write32(ENTRY_WORD, entry);
        c.bus.write32(SEED, seed);
        c.bus.write32(
            UNWIND_AT,
            if seed < 16 {
                u32::MAX
            } else {
                (seed - 16) % 20
            },
        );
        // Random contents, then the structure the candidates walk.
        fill_random(c, &mut rng, THIS, 0x1000);
        for k in 0..16 {
            fill_random(c, &mut rng, widget(k), 0x100);
            c.bus.write32(widget(k) + 8, WIDGET_VT);
        }
        for object in [
            ENGINE,
            OWNER_STRINGS,
            MANAGER,
            ITEM,
            MENU,
            INBOX,
            SCREEN,
            CUSTOM,
            STACK_OBJECT,
            POPUP,
        ] {
            fill_random(c, &mut rng, object, 0x100);
        }
        fill_table(c, WIDGET_VT, seed);
        fill_table(c, MANAGER_VT, seed + 1);
        for n in 0..MAX_CALLS {
            let value: u64 = match rng.next_u32() % 10 {
                0 | 1 => 0,
                2 => 1,
                3 => 2,
                4 | 5 => widget(rng.next_u32()) as u64,
                6 => wide(THIS, rng.next_u32()),
                7 => 0x18,
                8 => u64::MAX,
                _ => 0x1_0000_0000 | rng.next_u32() as u64,
            };
            c.bus.write64(ANSWERS + 8 * n, value);
        }
        put_string(c, NAMES, "name_a");
        put_string(c, NAMES + 0x20, "name_b");
        // The globals the message center reads.
        let gp = c.g[GP][0] as u32;
        c.bus.write32(gp - 0x848, OWNER_STRINGS);
        c.bus.write32(OWNER_STRINGS + 0x8c, MANAGER);
        c.bus.write32(MANAGER + 4, MANAGER_VT);
        c.bus.write32(gp - 0x102c, [0, 1][seed as usize % 2]);
        c.bus
            .write32(gp - 0x1024, [0xffff_ffff, 0, 5][(seed / 2) as usize % 3]);
        c.bus.write32(gp - 0x1048, NAMES);
        c.bus.write32(gp - 0x1058, NAMES + 0x20);
        c.bus.write32(gp - 0x69c, [1, 2, 3][seed as usize % 3]);
        c.bus.write32(gp + 0xda0, rng.next_u32());
        for i in 0..4u32 {
            c.bus.write32(0x0053_66e8 + 4 * i, i % 3);
            c.bus.write32(0x0044_28f0 + 4 * i, rng.next_u32());
        }
        // Popup items and definitions: small ids, a start id that some items equal.
        for id in 0..8u32 {
            let item = POPUP_ITEMS + 0x18 * id;
            c.bus.write32(item + 4, id / 2);
            c.bus
                .write32(item + 8, [0, 1, 1, 2][rng.next_u32() as usize % 4]);
            c.bus.write32(item + 0xc, rng.next_u32() & 0xffff);
            c.bus.write32(item + 0x10, rng.next_u32() & 0xffff);
        }
        for def in 0..4u32 {
            let record = POPUP_DEFS + 0x14 * def;
            c.bus.write32(record + 4, def * 2 + seed % 2);
            c.bus.write32(
                record + 0xc,
                [3, 4, 5, 8, 0, 1, 6][rng.next_u32() as usize % 7],
            );
            c.bus
                .write32(record + 0x10, [0, 1, 1][rng.next_u32() as usize % 3]);
        }
        // Defaults: this, a widget, three values.
        put(
            c,
            wide(THIS, seed),
            wide(widget(seed), seed + 1),
            VALS[(seed % 8) as usize],
            VALS[((seed / 3) % 8) as usize],
            VALS[((seed / 5) % 8) as usize],
        );
        c.bus.write32(THIS + 0x10, ENGINE);
        c.bus.write32(ENGINE, if seed % 3 == 0 { 0 } else { INBOX });
        fixture(c, &mut rng, seed, entry);
        let _ = (A1, A2, A3, T1, T2, T3);
    }

    /// Entry-specific registers and memory (the defaults of `setup` are this, a widget, values).
    fn fixture(c: &mut Cpu, rng: &mut difftest::Rng, seed: u32, entry: u32) {
        let this = wide(THIS, seed);
        let value = |k: u32| VALS[((seed / (k + 1) + k) % 8) as usize];
        match entry {
            // cUIStateBuyPopup parameter setters: the block is `this + 0x48`.
            0x001c_a8a0 => put(c, wide(THIS + 0x48, seed), value(1), value(2), value(3), 0),
            0x001c_af58 | 0x001c_afc0 => put(c, this, value(1), value(2), value(3), 0),
            0x001c_a900 | 0x001c_a980 | 0x001c_ab10 => put(
                c,
                wide(THIS + 0x48, seed),
                wide(NAMES, seed + 1),
                value(2),
                value(3),
                0,
            ),
            0x001c_aa18 => {
                let kinds: [u64; 12] = [
                    3,
                    4,
                    5,
                    6,
                    7,
                    8,
                    0,
                    2,
                    9,
                    0x1_0000_0004,
                    u64::MAX,
                    0xffff_ffff_ffff_fffd,
                ];
                put(
                    c,
                    wide(THIS + 0x48, seed),
                    kinds[seed as usize % 12],
                    wide(NAMES, seed + 1),
                    value(2),
                    value(3),
                );
            }
            0x001c_aba8 => {
                let indexes: [u64; 8] = [
                    0,
                    5,
                    0x7f,
                    0x80,
                    0xff,
                    0x1_0000_0003,
                    0x1_0000_0085,
                    u64::MAX,
                ];
                put(
                    c,
                    this,
                    wide(ENGINE, seed + 1),
                    wide(widget(2), seed + 2),
                    indexes[seed as usize % 8],
                    0,
                );
            }
            0x001c_ac98 => {
                let names: [u32; 9] = [
                    STR_ITEM_TYPE as u32,
                    STR_ITEM_NAME as u32,
                    STR_QUESTION as u32,
                    STR_COST_ANSWER as u32,
                    STR_HAVE_ANSWER as u32,
                    STR_CREDITS_REMAIN as u32,
                    STR_GROUP_CREDIT as u32,
                    STR_GROUP_CASH as u32,
                    0,
                ];
                let name = names[(seed / 2) as usize % 9];
                let id = if name == 0 {
                    0x1234_5678
                } else {
                    hash_of(c, name) as u32
                };
                c.bus.write32(widget(seed) + 0x38, id);
                for (k, field) in [0x54u32, 0x5c, 0x64].into_iter().enumerate() {
                    c.bus.write32(
                        THIS + field,
                        [1, 2, 3, 0, 5][(seed as usize / (k + 1) + k) % 5],
                    );
                    let word = rng.next_u32();
                    c.bus.write32(THIS + field + 4, word);
                }
                c.bus.write32(
                    THIS + 0x50,
                    [0, 0xffff_ffff, 1, 5, 0x7fff_ffff, 0x8000_0000][(seed / 3) as usize % 6],
                );
                put(c, this, wide(widget(seed), seed + 1), 0, 0, 0);
            }
            0x001c_aed8 => {
                let keys: [u64; 10] = [
                    0,
                    6,
                    7,
                    9,
                    10,
                    11,
                    0x1_0000_0003,
                    u64::MAX,
                    0x1_0000_000a,
                    5,
                ];
                put(c, this, 0, keys[seed as usize % 10], 0, 0);
            }
            0x001c_af00 => {
                let events: [u64; 6] = [5, 5, 5, 0, 6, 0x1_0000_0005];
                let id = if seed % 2 == 0 {
                    hash_of(c, STR_YES as u32) as u32
                } else {
                    0x77
                };
                c.bus.write32(widget(seed) + 0x38, id);
                let pointer = if seed % 7 == 6 {
                    0
                } else {
                    wide(widget(seed), seed + 1)
                };
                put(c, this, pointer, events[(seed / 2) as usize % 6], 0, 0);
            }
            // Thunks: the block is `this + 0x48`; the arguments pass through.
            0x001d_dcc8 | 0x001d_dce8 | 0x001d_dd08 => {
                put(c, this, value(1), value(2), value(3), value(4))
            }
            // `UIInputBase::v39(out, value)` and `SetPort(port)`.
            0x001d_ccf8 => put(c, wide(THIS + 0x100, seed), value(1), 0, 0, 0),
            0x001e_1298 => put(c, this, value(1), 0, 0, 0),
            0x001e_00e0 => {
                c.bus.write32(THIS + 0x48, widget(seed));
                put(c, this, 0, 0, 0, 0);
            }
            0x001d_fec8 => {
                let indexes: [u64; 6] = [0, 1, 2, 7, 0x1_0000_0002, u64::MAX];
                put(c, this, indexes[seed as usize % 6], 0, 0, 0);
            }
            0x001d_fed8 | 0x001d_fef0 | 0x001d_fef8 => {
                let halves: [u16; 6] = [0, 1, 5, 0x7fff, 0x8000, 0xffff];
                c.bus.write16(ITEM + 0xc, halves[seed as usize % 6]);
                put(c, this, wide(ITEM, seed + 1), 0, 0, 0);
            }
            0x001e_0a50 => {
                c.bus.write32(THIS + 0x20, widget(seed));
                put(c, this, FLAGS[seed as usize % 6], 0, 0, 0);
            }
            0x001e_8e98 => {
                let keys: [u64; 6] = [6, 5, 0, 7, 0x1_0000_0006, u64::MAX];
                put(c, this, 0, keys[seed as usize % 6], 0, 0);
            }
            0x001e_8ea8 => {
                let events: [u64; 5] = [5, 5, 4, 6, 0x1_0000_0005];
                let pointer = if seed % 5 == 4 {
                    0
                } else {
                    wide(widget(seed), seed + 1)
                };
                put(c, this, pointer, events[(seed / 2) as usize % 5], 0, 0);
            }
            0x0021_ce28 => put(c, this, wide(ENGINE, seed + 1), value(2), 0, 0),
            // OVScreenMessageCenter.
            0x001e_3c00 => {
                message_center_object(c, rng, seed);
                put(c, this, wide(ENGINE, seed + 1), value(2), 0, 0);
            }
            0x001e_3d58 | 0x001e_3e30 | 0x001e_4168 | 0x001e_4458 | 0x001e_4658 | 0x001e_4758
            | 0x001e_48b0 => {
                message_center_object(c, rng, seed);
                put(c, this, 0, 0, 0, 0);
            }
            0x001e_3ec0 => {
                message_center_object(c, rng, seed);
                let candidates: [u32; 19] = [
                    NAMES,
                    0x004a_20e0,
                    NAMES + 0x20,
                    0x004a_20e8,
                    0x0046_dfa0,
                    0x0046_dfb8,
                    0x0046_dfd0,
                    0x0046_dfe0,
                    0x0046_dff0,
                    0x004a_20f0,
                    0x0046_e000,
                    0,
                    1,
                    2,
                    3,
                    4,
                    5,
                    6,
                    7,
                ];
                let k = seed as usize % 20;
                let id = if k < 11 {
                    hash_of(c, candidates[k]) as u32
                } else if k < 19 {
                    let row = candidates[k] as u32;
                    let name = format!("{}{}", ROW_NAME_PREFIXES[(seed / 7) as usize % 5], row);
                    native_hash(&name) as u32
                } else {
                    0x1234_5678
                };
                c.bus.write32(widget(seed) + 0x38, id);
                put(c, this, wide(widget(seed), seed + 1), 0, 0, 0);
            }
            0x001e_4200 => {
                message_center_object(c, rng, seed);
                let events: [u64; 12] = [5, 5, 5, 1, 6, 7, 0, 2, 3, 4, 8, 0x1_0000_0005];
                let pointer = if seed % 9 == 8 {
                    0
                } else {
                    wide(widget(seed), seed + 1)
                };
                put(c, this, pointer, events[(seed / 2) as usize % 12], 0, 0);
            }
            0x001e_4578 => {
                message_center_object(c, rng, seed);
                let keys: [u64; 11] = [4, 5, 6, 7, 8, 9, 3, 10, 0x1_0000_0004, u64::MAX, 0];
                put(c, this, 0, keys[seed as usize % 11], value(2), 0);
            }
            0x001e_4610 => {
                message_center_object(c, rng, seed);
                let events: [u64; 4] = [0x14, 0x13, 0x1_0000_0014, 0];
                put(c, this, 0, events[seed as usize % 4], 0, 0);
            }
            0x001e_4840 | 0x001e_4878 => {
                message_center_object(c, rng, seed);
                let pointer = if seed % 4 == 3 {
                    0
                } else {
                    wide(widget(seed), seed + 1)
                };
                put(c, this, pointer, 0, 0, 0);
            }
            0x001e_4b80 => {
                message_center_object(c, rng, seed);
                let id = (seed as u64 % 8) | if seed % 3 == 1 { 0x1_0000_0000 } else { 0 };
                put(c, this, id, 0, 0, 0);
            }
            0x001e_4c78 => {
                message_center_object(c, rng, seed);
                let indexes: [u64; 8] = [u64::MAX, 0, 1, 5, 0x1f, 0x1_0000_0003, 0x20, 2];
                let variants: [u64; 4] = [0, 1, 0x1ff, 0x1_0000_0003];
                put(
                    c,
                    this,
                    indexes[seed as usize % 8],
                    (seed as u64 / 3) % 8,
                    (seed as u64 / 2) % 8,
                    variants[(seed / 4) as usize % 4],
                );
            }
            // SetRowSubject: each category in turn; category 3 only with ids of its 24-id range
            // (outside it, and for an id of no category, the old body hashes an unwritten stack
            // buffer, which the native code does not reproduce).
            0x001e_4f70 => {
                message_center_object(c, rng, seed);
                let category: u32 = [3, 5, 4, 8, 3][seed as usize % 5];
                c.bus.write32(SUBJECT_TYPE, category);
                let id = if category == 3 {
                    0x73 + (seed as u64 / 5) % 24
                } else {
                    VALS[(seed / 5) as usize % 8]
                };
                let slots: [u64; 5] = [0, 3, 7, 0x1_0000_0002, 5];
                let levels: [u64; 5] = [0, 9, 0x1ff, 0x1_0000_0003, 0xff];
                put(
                    c,
                    this,
                    slots[(seed / 3) as usize % 5],
                    id,
                    levels[(seed / 7) as usize % 5],
                    0,
                );
            }
            0x001e_50c8 => {
                message_center_object(c, rng, seed);
                put(c, this, value(1), value(2), 0, 0);
            }
            0x001e_5148 => {
                message_center_object(c, rng, seed);
                put(c, this, (seed as u64) % 10, 0, 0, 0);
            }
            0x0021_cae0 => {
                message_center_object(c, rng, seed);
                put(c, this, FLAGS[seed as usize % 6], 0, 0, 0);
            }
            0x001e_8920 => {
                c.bus.write32(THIS + 0x10, ENGINE);
                c.bus.write32(OWNER_STRINGS + 0xc0, POPUP);
                let words: [u32; 6] = [0, 100, 0xffff_ffff, 0x8000_0000, 59, 3601];
                c.bus.write32(POPUP + 0x78, words[seed as usize % 6]);
                c.bus.write32(POPUP + 0x7c, words[(seed / 2) as usize % 6]);
                let tracks: [u8; 10] = [0xff, 0, 5, 6, 7, 8, 9, 11, 12, 0x7f];
                c.bus.write8(0x0053_5c12, tracks[(seed / 3) as usize % 10]);
                c.bus.write32(0x0053_66a8, [0, 1][(seed / 5) as usize % 2]);
                c.bus.write32(0x0053_6640, words[(seed / 4) as usize % 6]);
                for slot in 0..4u32 {
                    c.bus.write32(
                        0x0053_6730 + 4 * slot,
                        [0, 1, 2, 3, 4, 7][((seed + slot) / 2) as usize % 6],
                    );
                    c.bus.write32(
                        0x0053_66d0 + 4 * slot,
                        [0, 1][((seed + slot) / 3) as usize % 2],
                    );
                }
                crate::difftest::adopt_stale::<ssx3_game_base::gamemode::GameModeMan>(c, POPUP);
                put(c, this, 0, 0, 0, 0);
            }
            0x001c_ac30 | 0x001d_dc48 | 0x001d_f3e0 | 0x001d_f6a8 | 0x001d_f9d8 | 0x001d_fe30
            | 0x001d_ffd0 | 0x001e_0098 | 0x001e_0820 | 0x001e_08d8 | 0x001e_0a08 | 0x001e_8e70
            | 0x001e_8ed0 => put(c, this, 0, 0, 0, 0),
            0x001d_dc90 | 0x001d_f418 | 0x001d_f6e8 | 0x001d_fa10 | 0x001d_fe68 | 0x001e_0740
            | 0x001e_0858 | 0x001e_0918 | 0x001e_1108 | 0x0021_ce00 => {
                put(c, this, FLAGS[seed as usize % 6], 0, 0, 0)
            }
            _ => {}
        }
    }

    macro_rules! boundary_test {
        ($name:ident, $entry:expr, $old:path, $new:path, $seeds:expr) => {
            #[test]
            fn $name() {
                fn new(c: &mut Cpu) {
                    $new(c);
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
                fakes::boundary_mapped(new, $seeds, &|c, seed| setup(c, seed, $entry), map, &[]);
            }
        };
        ($name:ident, $entry:expr, $old:path, $new:path, $seeds:expr, float) => {
            #[test]
            fn $name() {
                fn new(c: &mut Cpu) {
                    $new(c);
                    c.bus.write32(RESULT, c.f[0]);
                }
                fakes::boundary_mapped(new, $seeds, &|c, seed| setup(c, seed, $entry), map, &[]);
            }
        };
    }

    boundary_test!(
        t_001ca8a0_buy_popup_reset_params,
        0x001c_a8a0,
        ssx3_game_base::difftest::fakes::deleted_body,
        buy_popup_reset_params_a,
        32
    );
    boundary_test!(
        t_001ca900_buy_popup_set_song_credit_params,
        0x001c_a900,
        ssx3_game_base::difftest::fakes::deleted_body,
        buy_popup_set_song_credit_params_a,
        32
    );
    boundary_test!(
        t_001ca980_buy_popup_set_music_track_params,
        0x001c_a980,
        ssx3_game_base::difftest::fakes::deleted_body,
        buy_popup_set_music_track_params_a,
        32
    );
    boundary_test!(
        t_001caa18_buy_popup_set_reward_item_params,
        0x001c_aa18,
        ssx3_game_base::difftest::fakes::deleted_body,
        buy_popup_set_reward_item_params_a,
        48
    );
    boundary_test!(
        t_001cab10_buy_popup_set_item_params,
        0x001c_ab10,
        ssx3_game_base::difftest::fakes::deleted_body,
        buy_popup_set_item_params_a,
        32
    );
    boundary_test!(
        t_001caba8_buy_popup_ctor,
        0x001c_aba8,
        ssx3_game_base::difftest::fakes::deleted_body,
        buy_popup_ctor_a,
        48
    );
    boundary_test!(
        t_001cac30_buy_popup_init,
        0x001c_ac30,
        ssx3_game_base::difftest::fakes::deleted_body,
        buy_popup_init_a,
        32
    );
    boundary_test!(
        t_001cac98_buy_popup_on_widget_created,
        0x001c_ac98,
        ssx3_game_base::difftest::fakes::deleted_body,
        buy_popup_on_widget_created_a,
        96
    );
    boundary_test!(
        t_001caed8_buy_popup_on_widget_notify,
        0x001c_aed8,
        ssx3_game_base::difftest::fakes::deleted_body,
        buy_popup_on_widget_notify_a,
        32
    );
    boundary_test!(
        t_001caf00_buy_popup_on_widget_action,
        0x001c_af00,
        ssx3_game_base::difftest::fakes::deleted_body,
        buy_popup_on_widget_action_a,
        48
    );
    boundary_test!(
        t_001caf58_buy_popup_set_uber_trick_params,
        0x001c_af58,
        ssx3_game_base::difftest::fakes::deleted_body,
        buy_popup_set_uber_trick_params_a,
        32
    );
    boundary_test!(
        t_001cafc0_buy_popup_set_attrib_params,
        0x001c_afc0,
        ssx3_game_base::difftest::fakes::deleted_body,
        buy_popup_set_attrib_params_a,
        32
    );
    boundary_test!(
        t_001dccf8_ui_input_base_v39,
        0x001d_ccf8,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_v39_a,
        16
    );
    boundary_test!(
        t_001ddc48_buy_popup_ctor_2,
        0x001d_dc48,
        ssx3_game_base::difftest::fakes::deleted_body,
        buy_popup_ctor_2_a,
        32
    );
    boundary_test!(
        t_001ddc90_buy_popup_dtor,
        0x001d_dc90,
        ssx3_game_base::difftest::fakes::deleted_body,
        buy_popup_dtor_a,
        32
    );
    boundary_test!(
        t_001ddcc8_buy_popup_set_song_credit_params_thunk,
        0x001d_dcc8,
        ssx3_game_base::difftest::fakes::deleted_body,
        buy_popup_set_song_credit_params_thunk_a,
        32
    );
    boundary_test!(
        t_001ddce8_buy_popup_set_music_track_params_thunk,
        0x001d_dce8,
        ssx3_game_base::difftest::fakes::deleted_body,
        buy_popup_set_music_track_params_thunk_a,
        32
    );
    boundary_test!(
        t_001ddd08_buy_popup_set_reward_item_params_thunk,
        0x001d_dd08,
        ssx3_game_base::difftest::fakes::deleted_body,
        buy_popup_set_reward_item_params_thunk_a,
        32
    );
    boundary_test!(
        t_001df3e0_rule_select_ctor_2,
        0x001d_f3e0,
        ssx3_game_base::difftest::fakes::deleted_body,
        rule_select_ctor_2_a,
        16
    );
    boundary_test!(
        t_001df418_rule_select_dtor,
        0x001d_f418,
        ssx3_game_base::difftest::fakes::deleted_body,
        rule_select_dtor_a,
        32
    );
    boundary_test!(
        t_001df6a8_net_ssx_world_ctor_2,
        0x001d_f6a8,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_ssx_world_ctor_2_a,
        16
    );
    boundary_test!(
        t_001df6e8_net_ssx_world_dtor,
        0x001d_f6e8,
        ssx3_game_base::difftest::fakes::deleted_body,
        net_ssx_world_dtor_a,
        32
    );
    boundary_test!(
        t_001df9d8_reward_gallery_ctor_2,
        0x001d_f9d8,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_gallery_ctor_2_a,
        16
    );
    boundary_test!(
        t_001dfa10_reward_gallery_dtor,
        0x001d_fa10,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_gallery_dtor_a,
        32
    );
    boundary_test!(
        t_001dfe30_reward_gallery_toys_ctor_2,
        0x001d_fe30,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_gallery_toys_ctor_2_a,
        16
    );
    boundary_test!(
        t_001dfe68_reward_gallery_toys_dtor,
        0x001d_fe68,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_gallery_toys_dtor_a,
        32
    );
    boundary_test!(
        t_001dfec8_reward_gallery_toys_get_item_record,
        0x001d_fec8,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_gallery_toys_get_item_record_a,
        16
    );
    boundary_test!(
        t_001dfed8_reward_gallery_toys_get_item_price,
        0x001d_fed8,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_gallery_toys_get_item_price_a,
        16
    );
    boundary_test!(
        t_001dfef0_reward_gallery_toys_get_item_field0_e,
        0x001d_fef0,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_gallery_toys_get_item_field0_e_a,
        16
    );
    boundary_test!(
        t_001dfef8_reward_gallery_toys_get_item_name,
        0x001d_fef8,
        ssx3_game_base::difftest::fakes::deleted_body,
        reward_gallery_toys_get_item_name_a,
        16
    );
    boundary_test!(
        t_001dffd0_preview_reward_ctor_2,
        0x001d_ffd0,
        ssx3_game_base::difftest::fakes::deleted_body,
        preview_reward_ctor_2_a,
        16
    );
    boundary_test!(
        t_001e0098_mountain_room_ctor_2,
        0x001e_0098,
        ssx3_game_base::difftest::fakes::deleted_body,
        mountain_room_ctor_2_a,
        16
    );
    boundary_test!(
        t_001e00e0_mountain_room_hide_widget48,
        0x001e_00e0,
        ssx3_game_base::difftest::fakes::deleted_body,
        mountain_room_hide_widget48_a,
        32
    );
    boundary_test!(
        t_001e0740_feui_sound_v01,
        0x001e_0740,
        ssx3_game_base::difftest::fakes::deleted_body,
        feui_sound_v01_a,
        32
    );
    boundary_test!(
        t_001e0820_mp_circuit_ctor_2,
        0x001e_0820,
        ssx3_game_base::difftest::fakes::deleted_body,
        mp_circuit_ctor_2_a,
        16
    );
    boundary_test!(
        t_001e0858_mp_circuit_dtor,
        0x001e_0858,
        ssx3_game_base::difftest::fakes::deleted_body,
        mp_circuit_dtor_a,
        32
    );
    boundary_test!(
        t_001e08d8_select_persona_ctor_2,
        0x001e_08d8,
        ssx3_game_base::difftest::fakes::deleted_body,
        select_persona_ctor_2_a,
        16
    );
    boundary_test!(
        t_001e0918_select_persona_dtor,
        0x001e_0918,
        ssx3_game_base::difftest::fakes::deleted_body,
        select_persona_dtor_a,
        32
    );
    boundary_test!(
        t_001e0a08_challenge_received_popup_ctor_2,
        0x001e_0a08,
        ssx3_game_base::difftest::fakes::deleted_body,
        challenge_received_popup_ctor_2_a,
        16
    );
    boundary_test!(
        t_001e0a50_challenge_received_popup_dtor,
        0x001e_0a50,
        ssx3_game_base::difftest::fakes::deleted_body,
        challenge_received_popup_dtor_a,
        32
    );
    boundary_test!(
        t_001e1108_ui_input_base_dtor,
        0x001e_1108,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_dtor_a,
        32
    );
    boundary_test!(
        t_001e1298_ui_input_base_set_port,
        0x001e_1298,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_set_port_a,
        16
    );
    boundary_test!(
        t_001e3c00_message_center_ctor,
        0x001e_3c00,
        ssx3_game_base::difftest::fakes::deleted_body,
        message_center_ctor_a,
        64
    );
    boundary_test!(
        t_001e3d58_message_center_init,
        0x001e_3d58,
        ssx3_game_base::difftest::fakes::deleted_body,
        message_center_init_a,
        64
    );
    boundary_test!(
        t_001e3e30_message_center_shutdown,
        0x001e_3e30,
        ssx3_game_base::difftest::fakes::deleted_body,
        message_center_shutdown_a,
        48
    );
    boundary_test!(
        t_001e3ec0_message_center_on_widget_created,
        0x001e_3ec0,
        ssx3_game_base::difftest::fakes::deleted_body,
        message_center_on_widget_created_a,
        80
    );
    boundary_test!(
        t_001e4168_message_center_on_activate,
        0x001e_4168,
        ssx3_game_base::difftest::fakes::deleted_body,
        message_center_on_activate_a,
        48
    );
    boundary_test!(
        t_001e4200_message_center_on_widget_action,
        0x001e_4200,
        ssx3_game_base::difftest::fakes::deleted_body,
        message_center_on_widget_action_a,
        96
    );
    boundary_test!(
        t_001e4458_message_center_update_button_text,
        0x001e_4458,
        ssx3_game_base::difftest::fakes::deleted_body,
        message_center_update_button_text_a,
        64
    );
    boundary_test!(
        t_001e4578_message_center_on_widget_notify,
        0x001e_4578,
        ssx3_game_base::difftest::fakes::deleted_body,
        message_center_on_widget_notify_a,
        48
    );
    boundary_test!(
        t_001e4610_message_center_on_child_event,
        0x001e_4610,
        ssx3_game_base::difftest::fakes::deleted_body,
        message_center_on_child_event_a,
        32
    );
    boundary_test!(
        t_001e4658_message_center_update_scroll_arrows,
        0x001e_4658,
        ssx3_game_base::difftest::fakes::deleted_body,
        message_center_update_scroll_arrows_a,
        48
    );
    boundary_test!(
        t_001e4758_message_center_update_count_text,
        0x001e_4758,
        ssx3_game_base::difftest::fakes::deleted_body,
        message_center_update_count_text_a,
        48
    );
    boundary_test!(
        t_001e4840_message_center_hide_widget,
        0x001e_4840,
        ssx3_game_base::difftest::fakes::deleted_body,
        message_center_hide_widget_a,
        32
    );
    boundary_test!(
        t_001e4878_message_center_show_widget,
        0x001e_4878,
        ssx3_game_base::difftest::fakes::deleted_body,
        message_center_show_widget_a,
        32
    );
    boundary_test!(
        t_001e48b0_message_center_refresh_list,
        0x001e_48b0,
        ssx3_game_base::difftest::fakes::deleted_body,
        message_center_refresh_list_a,
        64
    );
    boundary_test!(
        t_001e4b80_message_center_get_group_variant,
        0x001e_4b80,
        ssx3_game_base::difftest::fakes::deleted_body,
        message_center_get_group_variant_a,
        48
    );
    boundary_test!(
        t_001e4c78_message_center_set_row,
        0x001e_4c78,
        ssx3_game_base::difftest::fakes::deleted_body,
        message_center_set_row_a,
        96
    );
    boundary_test!(
        t_001e4f70_message_center_set_row_subject,
        0x001e_4f70,
        ssx3_game_base::difftest::fakes::deleted_body,
        message_center_set_row_subject_a,
        96
    );
    boundary_test!(
        t_001e50c8_message_center_open_view_popup,
        0x001e_50c8,
        ssx3_game_base::difftest::fakes::deleted_body,
        message_center_open_view_popup_a,
        32
    );
    boundary_test!(
        t_001e5148_message_center_delete_message,
        0x001e_5148,
        ssx3_game_base::difftest::fakes::deleted_body,
        message_center_delete_message_a,
        48
    );
    boundary_test!(
        t_001e8e70_peak_results_update,
        0x001e_8e70,
        ssx3_game_base::difftest::fakes::deleted_body,
        peak_results_update_a,
        16
    );
    boundary_test!(
        t_001e8e98_peak_results_on_widget_notify,
        0x001e_8e98,
        ssx3_game_base::difftest::fakes::deleted_body,
        peak_results_on_widget_notify_a,
        16
    );
    boundary_test!(
        t_001e8ea8_peak_results_on_widget_action,
        0x001e_8ea8,
        ssx3_game_base::difftest::fakes::deleted_body,
        peak_results_on_widget_action_a,
        32
    );
    boundary_test!(
        t_001e8ed0_peak_results_on_activate,
        0x001e_8ed0,
        ssx3_game_base::difftest::fakes::deleted_body,
        peak_results_on_activate_a,
        16
    );
    boundary_test!(
        t_0021cae0_message_center_dtor,
        0x0021_cae0,
        ssx3_game_base::difftest::fakes::deleted_body,
        message_center_dtor_a,
        32
    );
    boundary_test!(
        t_001e8920_peak_results_init,
        0x001e_8920,
        ssx3_game_base::difftest::fakes::deleted_body,
        peak_results_init_a,
        64
    );
    boundary_test!(
        t_0021ce00_peak_results_dtor,
        0x0021_ce00,
        ssx3_game_base::difftest::fakes::deleted_body,
        peak_results_dtor_a,
        32
    );
    boundary_test!(
        t_0021ce28_peak_results_ctor,
        0x0021_ce28,
        ssx3_game_base::difftest::fakes::deleted_body,
        peak_results_ctor_a,
        32
    );
    boundary_test!(
        t_001dfa88_c_fe_state_reward_gallery_get_icon_path,
        0x001d_fa88,
        ssx3_game_base::difftest::fakes::deleted_body,
        c_fe_state_reward_gallery_get_icon_path_a,
        8
    );
    boundary_test!(
        t_001dfaa8_c_fe_state_reward_gallery_v27,
        0x001d_faa8,
        ssx3_game_base::difftest::fakes::deleted_body,
        c_fe_state_reward_gallery_v27_a,
        8
    );
    boundary_test!(
        t_001dfad0_c_fe_state_reward_gallery_get_item_record,
        0x001d_fad0,
        ssx3_game_base::difftest::fakes::deleted_body,
        c_fe_state_reward_gallery_get_item_record_a,
        8
    );
    boundary_test!(
        t_001dfad8_c_fe_state_reward_gallery_get_item_price,
        0x001d_fad8,
        ssx3_game_base::difftest::fakes::deleted_body,
        c_fe_state_reward_gallery_get_item_price_a,
        8
    );
    boundary_test!(
        t_001dfae0_c_fe_state_reward_gallery_get_item_field0_e,
        0x001d_fae0,
        ssx3_game_base::difftest::fakes::deleted_body,
        c_fe_state_reward_gallery_get_item_field0_e_a,
        8
    );
    boundary_test!(
        t_001dfae8_c_fe_state_reward_gallery_get_item_name,
        0x001d_fae8,
        ssx3_game_base::difftest::fakes::deleted_body,
        c_fe_state_reward_gallery_get_item_name_a,
        8
    );
    boundary_test!(
        t_001e0940_c_fe_state_select_persona_v29,
        0x001e_0940,
        ssx3_game_base::difftest::fakes::deleted_body,
        c_fe_state_select_persona_v29_a,
        8
    );
    boundary_test!(
        t_001e1138_ui_input_base_v02,
        0x001e_1138,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_v02_a,
        8
    );
    boundary_test!(
        t_001e1140_ui_input_base_is_start,
        0x001e_1140,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_is_start_a,
        8
    );
    boundary_test!(
        t_001e1148_ui_input_base_is_select,
        0x001e_1148,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_is_select_a,
        8
    );
    boundary_test!(
        t_001e1150_ui_input_base_is_next,
        0x001e_1150,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_is_next_a,
        8
    );
    boundary_test!(
        t_001e1158_ui_input_base_is_previous,
        0x001e_1158,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_is_previous_a,
        8
    );
    boundary_test!(
        t_001e1160_ui_input_base_is_option,
        0x001e_1160,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_is_option_a,
        8
    );
    boundary_test!(
        t_001e1168_ui_input_base_is_misc,
        0x001e_1168,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_is_misc_a,
        8
    );
    boundary_test!(
        t_001e1170_ui_input_base_is_next_held,
        0x001e_1170,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_is_next_held_a,
        8
    );
    boundary_test!(
        t_001e1178_ui_input_base_is_previous_held,
        0x001e_1178,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_is_previous_held_a,
        8
    );
    boundary_test!(
        t_001e1180_ui_input_base_is_option_held,
        0x001e_1180,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_is_option_held_a,
        8
    );
    boundary_test!(
        t_001e1188_ui_input_base_is_misc_held,
        0x001e_1188,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_is_misc_held_a,
        8
    );
    boundary_test!(
        t_001e1190_ui_input_base_is_next_released,
        0x001e_1190,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_is_next_released_a,
        8
    );
    boundary_test!(
        t_001e1198_ui_input_base_is_previous_released,
        0x001e_1198,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_is_previous_released_a,
        8
    );
    boundary_test!(
        t_001e11a0_ui_input_base_is_option_released,
        0x001e_11a0,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_is_option_released_a,
        8
    );
    boundary_test!(
        t_001e11a8_ui_input_base_is_misc_released,
        0x001e_11a8,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_is_misc_released_a,
        8
    );
    boundary_test!(
        t_001e11b0_ui_input_base_is_up,
        0x001e_11b0,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_is_up_a,
        8
    );
    boundary_test!(
        t_001e11b8_ui_input_base_is_down,
        0x001e_11b8,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_is_down_a,
        8
    );
    boundary_test!(
        t_001e11c0_ui_input_base_is_left,
        0x001e_11c0,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_is_left_a,
        8
    );
    boundary_test!(
        t_001e11c8_ui_input_base_is_right,
        0x001e_11c8,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_is_right_a,
        8
    );
    boundary_test!(
        t_001e11d0_ui_input_base_is_up_held,
        0x001e_11d0,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_is_up_held_a,
        8
    );
    boundary_test!(
        t_001e11d8_ui_input_base_is_down_held,
        0x001e_11d8,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_is_down_held_a,
        8
    );
    boundary_test!(
        t_001e11e0_ui_input_base_is_left_held,
        0x001e_11e0,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_is_left_held_a,
        8
    );
    boundary_test!(
        t_001e11e8_ui_input_base_is_right_held,
        0x001e_11e8,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_is_right_held_a,
        8
    );
    boundary_test!(
        t_001e11f0_ui_input_base_is_r_shift1,
        0x001e_11f0,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_is_r_shift1_a,
        8
    );
    boundary_test!(
        t_001e11f8_ui_input_base_is_r_shift2,
        0x001e_11f8,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_is_r_shift2_a,
        8
    );
    boundary_test!(
        t_001e1200_ui_input_base_is_l_shift1,
        0x001e_1200,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_is_l_shift1_a,
        8
    );
    boundary_test!(
        t_001e1208_ui_input_base_is_l_shift2,
        0x001e_1208,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_is_l_shift2_a,
        8
    );
    boundary_test!(
        t_001e1210_ui_input_base_is_r_shift1_held,
        0x001e_1210,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_is_r_shift1_held_a,
        8
    );
    boundary_test!(
        t_001e1218_ui_input_base_is_r_shift2_held,
        0x001e_1218,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_is_r_shift2_held_a,
        8
    );
    boundary_test!(
        t_001e1220_ui_input_base_is_l_shift1_held,
        0x001e_1220,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_is_l_shift1_held_a,
        8
    );
    boundary_test!(
        t_001e1228_ui_input_base_is_l_shift2_held,
        0x001e_1228,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_is_l_shift2_held_a,
        8
    );
    boundary_test!(
        t_001e1230_ui_input_base_is_cam_zoom,
        0x001e_1230,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_is_cam_zoom_a,
        8
    );
    boundary_test!(
        t_001e1238_ui_input_base_is_cam_pan,
        0x001e_1238,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_is_cam_pan_a,
        8
    );
    boundary_test!(
        t_001e1240_ui_input_base_is_cam_rotate,
        0x001e_1240,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_is_cam_rotate_a,
        8
    );
    boundary_test!(
        t_001e1278_ui_input_base_is_any_button,
        0x001e_1278,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_is_any_button_a,
        8
    );
    boundary_test!(
        t_001e1280_ui_input_base_v41,
        0x001e_1280,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_v41_a,
        8
    );
    boundary_test!(
        t_001e1288_ui_input_base_v42,
        0x001e_1288,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_v42_a,
        8
    );
    boundary_test!(
        t_001e1290_ui_input_base_v43,
        0x001e_1290,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_v43_a,
        8
    );
    boundary_test!(
        t_001e12a0_ui_input_base_v45,
        0x001e_12a0,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_v45_a,
        8
    );
    boundary_test!(
        t_001e8e90_ov_screen_peak_challenge_results_handle_input,
        0x001e_8e90,
        ssx3_game_base::difftest::fakes::deleted_body,
        ov_screen_peak_challenge_results_handle_input_a,
        8
    );
    boundary_test!(
        t_001dfaa0_c_fe_state_reward_gallery_v26,
        0x001d_faa0,
        ssx3_game_base::difftest::fakes::deleted_body,
        c_fe_state_reward_gallery_v26_a,
        8
    );
    boundary_test!(
        t_001e0ab8_c_fe_state_challenge_received_popup_transition_out,
        0x001e_0ab8,
        ssx3_game_base::difftest::fakes::deleted_body,
        c_fe_state_challenge_received_popup_transition_out_a,
        8
    );
    boundary_test!(
        t_001dfac0_c_fe_state_reward_gallery_init_buttons,
        0x001d_fac0,
        ssx3_game_base::difftest::fakes::deleted_body,
        c_fe_state_reward_gallery_init_buttons_a,
        8
    );
    boundary_test!(
        t_001dfac8_c_fe_state_reward_gallery_v29,
        0x001d_fac8,
        ssx3_game_base::difftest::fakes::deleted_body,
        c_fe_state_reward_gallery_v29_a,
        8
    );
    boundary_test!(
        t_001e0770_feui_sound_v03,
        0x001e_0770,
        ssx3_game_base::difftest::fakes::deleted_body,
        feui_sound_v03_a,
        8
    );
    boundary_test!(
        t_001e0778_feui_sound_v04,
        0x001e_0778,
        ssx3_game_base::difftest::fakes::deleted_body,
        feui_sound_v04_a,
        8
    );
    boundary_test!(
        t_001e0948_c_fe_state_select_persona_v32,
        0x001e_0948,
        ssx3_game_base::difftest::fakes::deleted_body,
        c_fe_state_select_persona_v32_a,
        8
    );
    boundary_test!(
        t_001e12a8_ui_input_base_poll_usb_keyboard,
        0x001e_12a8,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_poll_usb_keyboard_a,
        8
    );
    boundary_test!(
        t_001e1248_ui_input_base_get_cam_zoom,
        0x001e_1248,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_get_cam_zoom_a,
        8,
        float
    );
    boundary_test!(
        t_001e1258_ui_input_base_get_cam_pan,
        0x001e_1258,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_get_cam_pan_a,
        8,
        float
    );
    boundary_test!(
        t_001e1268_ui_input_base_get_cam_rotate,
        0x001e_1268,
        ssx3_game_base::difftest::fakes::deleted_body,
        ui_input_base_get_cam_rotate_a,
        8,
        float
    );
}
