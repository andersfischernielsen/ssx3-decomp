//! n17 writer 8: the `cFEStateOptionsSound` family (options, sound page), the reward gallery
//! toys state, `BoltFileIndexManager` (the character-part file index), the pause-menu
//! overlay screens (`OVScreenBEOptions`, `OVScreenInGameError`, `OVScreenRivalPre`,
//! `OVScreenSaveReplay`), `OVScreenHiscoreList` and `Replay_EndPlayback`.
//!
//! Guest layouts that register-level code still reads (state objects, the index manager's
//! node table, bucket table and free list, the widget tree behind each screen, gp-relative
//! flags) keep their address and layout and are reached through named offsets; every
//! temporary, loop counter and flag is a Rust local. Calls into code that is not rewritten
//! here stay address bridges that set every register the old body had defined (a0..a3, then
//! t0..t3); lanes an old body merely passed on from its caller to a callee that does not
//! read them are not forwarded. Same-unit callees stay by address too (so the call logs match
//! until the old bodies are deleted), except the index manager's private node helpers, which
//! are plain Rust calls here. No cycle charges, no guest stack frames, no kernel services.
//!
//! `TYPED` lists the qualified adapters; the test-only `CANDIDATES` also lists the held ones
//! (`OVScreenBEOptions_Init` and `_OnWidgetAction` wait for an owned `cVoipMan_GetStatus` core).

use crate::abi;
use crate::call::Unwound;
use crate::ps2f::FpuF32;
use ssx3_core::speakers::{Surround, store as store_surround, surround};
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::RA;
use ssx3_ee_rt::cpu::reg::{GP, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{SsxAudio, read_audio};
use ssx3_game_base::gamemode::read_game_mode_man;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::{GameCamera, GameModule};
use ssx3_game_base::replay::{read_replay, replay_state, with_replay};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::view_man::{view_camera, view_count};
use ssx3_game_sys::wprintf::{WArg, ustr_sprintf_checked, ustr_sprintf_guest_format};
use ssx3_game_util::locale::host_text;

type R<T> = Result<T, Unwound>;

// ---------------------------------------------------------------------------------------------
// Shared helpers (this file only).

/// `base + field` as a guest address.
fn at(base: u64, field: u32) -> u32 {
    (base as u32).wrapping_add(field)
}

/// `addiu`: `base + imm`, sign-extended into a whole register (an interior pointer).
fn addi(base: u64, imm: i32) -> u64 {
    sx((base as u32).wrapping_add(imm as u32))
}

/// `addu`: the low words added, sign-extended.
fn addu(a: u64, b: u64) -> u64 {
    sx((a as u32).wrapping_add(b as u32))
}

/// `lw base+field`, sign-extended.
fn rd(c: &mut Cpu, base: u64, field: u32) -> u64 {
    c.lw(at(base, field))
}

/// A word field of the audio system at `audio`, sign-extended like the `lw` it replaces.
fn audio_word(c: &mut Cpu, audio: u64, f: impl FnOnce(&SsxAudio) -> i32) -> u64 {
    sx(read_audio(c, audio as u32, f) as u32)
}

/// `sw base+field` of the low word.
fn wr(c: &mut Cpu, base: u64, field: u32, value: u64) {
    c.sw(at(base, field), value);
}

/// `gp + offset` (a global's address).
fn gp_addr(c: &Cpu, offset: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(offset as u32)
}

/// `lw gp+offset`, sign-extended: the value of a gp-relative global.
fn gp_word(c: &mut Cpu, offset: i32) -> u64 {
    let address = gp_addr(c, offset);
    c.lw(address)
}

/// A guest call with whole-register arguments (a0..a3, then t0..t3); unlisted a0..a3 are zero,
/// unlisted t0..t3 stay as they are. Returns the whole `v0`.
fn call(c: &mut Cpu, target: u32, args: &[u64]) -> R<u64> {
    Ok(icall(c, target, &Args::whole_zeroed(args, 4))?.v0)
}

/// [`call`] that sets only the argument registers it is given and leaves a1..a3 (and t0..t3) it is
/// not given as the machine has them: the lanes the old body leaves untouched, either the caller's
/// own or whatever the previous callee left in them (audit decisions FIXED). Used for a call whose
/// callee may read such a lane and for the calls before it in the same function, so the leftover
/// chain stays the old one; an argument the old body sets explicitly (also to zero) is listed.
fn call_keep(c: &mut Cpu, target: u32, args: &[u64]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(args))?.v0)
}

/// [`vcall`] on top of [`call_keep`]: `this` and `rest` are set, the other lanes stay.
fn vcall_keep(c: &mut Cpu, obj: u64, vtable_field: u32, slot: u32, rest: &[u64]) -> R<u64> {
    let table = rd(c, obj, vtable_field);
    let delta = c.lh(at(table, slot));
    let target = c.lw(at(table, slot + 4)) as u32;
    let mut args = vec![addu(obj, delta)];
    args.extend_from_slice(rest);
    call_keep(c, target, &args)
}

/// A gcc 2.9x virtual call: `obj`'s vtable pointer is at `obj + vtable_field`; the slot
/// `{ i16 delta; i16; u32 fn }` at byte offset `slot` of the table gives `this = obj + delta` (a0)
/// and the function; `rest` are a1.. (a1..a3, then t0..t3). The table, delta and function are
/// read before the call, in the old body's order.
fn vcall(c: &mut Cpu, obj: u64, vtable_field: u32, slot: u32, rest: &[u64]) -> R<u64> {
    vcall_lane(c, obj, vtable_field, slot, rest, None)
}

/// [`vcall`] where the old body also left the function pointer in an argument lane
/// (`target_lane` 1..=3: a1..a3), as gcc's scheduler does when it keeps the pointer in a
/// register it has to fill anyway.
fn vcall_lane(
    c: &mut Cpu,
    obj: u64,
    vtable_field: u32,
    slot: u32,
    rest: &[u64],
    target_lane: Option<usize>,
) -> R<u64> {
    let table = rd(c, obj, vtable_field);
    let delta = c.lh(at(table, slot));
    let target = c.lw(at(table, slot + 4)) as u32;
    let mut args = vec![addu(obj, delta)];
    args.extend_from_slice(rest);
    if let Some(lane) = target_lane {
        while args.len() <= lane {
            args.push(0);
        }
        args[lane] = sx(target);
    }
    call(c, target, &args)
}

/// `UIScreen_FindObject(this->screen, StrHash(name))`: the widget of the screen with that name
/// (0 when there is none).
fn find_widget(c: &mut Cpu, this: u64, name: u32) -> R<u64> {
    let hash = call(c, STR_HASH, &[sx(name)])?;
    let screen = rd(c, this, STATE_SCREEN);
    call(c, UI_FIND_OBJECT, &[screen, hash])
}

/// `UIText_SetTextId(widget, StrHash(name))`: the widget shows the string with that id.
fn set_text_id(c: &mut Cpu, widget: u64, name: u32) -> R<u64> {
    let hash = call(c, STR_HASH, &[sx(name)])?;
    call(c, UI_TEXT_SET_TEXT_ID, &[widget, hash])
}

// A function whose result register is only set on some paths (`None`: `v0` keeps the caller's
// value).

// A virtual stub: nothing to compute, nothing to answer (`v0` keeps the caller's value).
macro_rules! unit_adapter {
    ($adapter:ident, $native:ident) => {
        pub fn $adapter(c: &mut Cpu) {
            $native();
            abi::ret(c);
        }
    };
}

// A leaf that needs no machine.
macro_rules! pure_adapter {
    ($adapter:ident, $native:ident $(, $arg:ident = $index:literal)*) => {
        pub fn $adapter(c: &mut Cpu) {
            $(let $arg = abi::arg64(c, $index);)*
            c.g[V0][0] = $native($($arg),*);
            abi::ret(c);
        }
    };
}

macro_rules! leaf_option_adapter {
    ($adapter:ident, $native:ident $(, $arg:ident = $index:literal)*) => {
        pub fn $adapter(c: &mut Cpu) {
            $(let $arg = abi::arg64(c, $index);)*
            if let Some(value) = $native(c $(, $arg)*) {
                c.g[V0][0] = value;
            }
            abi::ret(c);
        }
    };
}

// ---------------------------------------------------------------------------------------------
// Guest callees (register-level code this unit still calls) and shared layouts.

const UI_STATE_CTOR: u32 = 0x0039_e2a0;
const UI_STATE_DTOR: u32 = 0x0039_e390;
const STR_HASH: u32 = 0x0031_7670;
const BE_GET: u32 = 0x0014_dc80;
const BE_INTERFACE: u32 = 0x0014_dd58;
const UI_FIND_OBJECT: u32 = 0x0039_d860;
const UI_CREATE_SCREEN: u32 = 0x0039_7cc0;
const UI_START_THREAD: u32 = 0x0039_c870;
const UI_TEXT_SET_TEXT_ID: u32 = 0x003a_1000;

/// `cUIState` field every state shares: the vtable pointer.
const STATE_VTABLE: u32 = 0x08;
/// `cOVState` fields: the engine (`+0x10`), the screen (`+0x40`).
const STATE_ENGINE: u32 = 0x10;
const STATE_SCREEN: u32 = 0x40;

/// `0x470000 - n`: an address in the game's `.data`/`.rodata` below the 0x470000 anchor.
const fn below_470000(n: u32) -> u32 {
    0x0047_0000 - n
}

// ---------------------------------------------------------------------------------------------
// `BoltFileIndexManager`: a hash index of character-part files. The manager keeps 400 nodes of
// 16 bytes (a key, the texture and model masks, the texture and model file slots, the previous
// and next node indexes in its bucket chain or in the free list), then 400 bucket heads, then
// the free-list head. Register-level readers still use the guest layout.

pub mod bolt {
    /// Number of nodes and of buckets.
    pub const NODES: u32 = 400;
    /// Bytes of the node table; the bucket table follows it.
    pub const NODE_TABLE_BYTES: u32 = 0x1900;
    pub const BUCKETS: u32 = 0x1900;
    pub const BUCKET_TABLE_BYTES: u32 = 0x640;
    /// The free-list head (a node pointer).
    pub const FREE_HEAD: u32 = 0x1f40;
    pub const NODE_STRIDE: u32 = 0x10;
    // Node fields.
    pub const KEY: u32 = 0x0;
    pub const TEXTURE_MASK: u32 = 0x4;
    pub const MODEL_MASK: u32 = 0x6;
    pub const TEXTURE_SLOT: u32 = 0x8;
    pub const MODEL_SLOT: u32 = 0xa;
    pub const PREV: u32 = 0xc;
    pub const NEXT: u32 = 0xe;
}

/// `EA_MemSet(dst, value, count)`.
pub const EA_MEM_SET: u32 = 0x003e_6448;

/// `BoltFileIndexManager_NodeIndex(this, node)`: the node's index in the table (a signed
/// halfword distance in 16-byte steps), -1 (the whole register) for a null node.
pub fn bolt_node_index(this: u64, node: u64) -> u64 {
    if node != 0 {
        let distance = (node as u32).wrapping_sub(this as u32);
        sx(((distance as i32) >> 4) as u32)
    } else {
        u64::MAX
    }
}

/// `BoltFileIndexManager_GetPrevNode(this, node)`: the previous node of `node` in its chain, 0
/// for a null node or the head.
pub fn bolt_get_prev_node(c: &mut Cpu, this: u64, node: u64) -> u64 {
    if node == 0 {
        return 0;
    }
    let link = c.lh(at(node, bolt::PREV));
    if (link as i64) < 0 {
        return 0;
    }
    sx((this as u32).wrapping_add((link as u32) << 4))
}

/// `BoltFileIndexManager_GetNextNode(this, node)`: the next node of `node` in its chain, 0 for a
/// null node or the tail.
pub fn bolt_get_next_node(c: &mut Cpu, this: u64, node: u64) -> u64 {
    if node == 0 {
        return 0;
    }
    let link = c.lh(at(node, bolt::NEXT));
    if (link as i64) < 0 {
        return 0;
    }
    sx((this as u32).wrapping_add((link as u32) << 4))
}

/// `BoltFileIndexManager_AllocNode(this)`: pops the free-list head (the whole register the head
/// held is the result).
pub fn bolt_alloc_node(c: &mut Cpu, this: u64) -> u64 {
    let first = rd(c, this, bolt::FREE_HEAD);
    let next = bolt_get_next_node(c, this, first);
    wr(c, this, bolt::FREE_HEAD, next);
    c.sh(at(first, bolt::NEXT), u64::MAX);
    let head = rd(c, this, bolt::FREE_HEAD);
    if head != 0 {
        c.sh(at(head, bolt::PREV), u64::MAX);
    }
    first
}

/// `BoltFileIndexManager_FindNode(this, part, low, create)`: the node of the key
/// `part << 16 | low` in its bucket (`key % 400`, a signed remainder), appended to the chain
/// when it is missing and `create` is nonzero (the key is stored into the new node). 0 when the
/// chain ends without a match and nothing is created (also when no free node is left).
pub fn bolt_find_node(c: &mut Cpu, this: u64, part: u64, low: u64, create: u64) -> u64 {
    let key = sx((part as u32) << 16) | low;
    let remainder = (key as u32 as i32).wrapping_rem(bolt::NODES as i32);
    let slot = (this as u32)
        .wrapping_add((remainder as u32).wrapping_shl(2))
        .wrapping_add(bolt::BUCKETS);
    let free_head = rd(c, this, bolt::FREE_HEAD);
    let mut node = c.lw(slot);
    if free_head == 0 && node == 0 {
        return node;
    }
    let mut last = 0u64;
    'chains: loop {
        let mut here;
        if node != 0 {
            here = c.lw(node as u32);
        } else {
            if create == 0 {
                break 'chains;
            }
            node = bolt_alloc_node(c, this);
            let index = bolt_node_index(this, last);
            c.sh(at(node, bolt::PREV), index);
            if last == 0 {
                c.sh(at(node, bolt::PREV), u64::MAX);
                c.sw(slot, node);
            } else {
                let index = bolt_node_index(this, last);
                c.sh(at(node, bolt::PREV), index);
                let index = bolt_node_index(this, node);
                c.sh(at(last, bolt::NEXT), index);
            }
            c.sh(at(node, bolt::NEXT), u64::MAX);
            break 'chains;
        }
        loop {
            last = node;
            if here == key {
                break 'chains;
            }
            node = bolt_get_next_node(c, this, last);
            if rd(c, this, bolt::FREE_HEAD) != 0 {
                continue 'chains;
            }
            if node == 0 {
                break 'chains;
            }
            here = c.lw(node as u32);
        }
    }
    if node != 0 {
        c.sw(node as u32, key);
    }
    node
}

/// `BoltFileIndexManager_FreeNode(this, node)`: unlinks `node` from its chain (or bucket head)
/// and pushes it on the free list with its slots and masks cleared. `None`: a null node, `v0`
/// is not touched. Otherwise the node index of the old free-list head (the result register).
pub fn bolt_free_node(c: &mut Cpu, this: u64, node: u64) -> Option<u64> {
    if node == 0 {
        return None;
    }
    let key = c.lw(node as u32);
    let remainder = (key as u32 as i32).wrapping_rem(bolt::NODES as i32);
    let prev_link = c.lh(at(node, bolt::PREV));
    if (prev_link as i64) < 0 {
        let next = bolt_get_next_node(c, this, node);
        let slot = (this as u32)
            .wrapping_add((remainder as u32).wrapping_shl(2))
            .wrapping_add(bolt::BUCKETS);
        c.sw(slot, next);
    } else {
        let prev = bolt_get_prev_node(c, this, node);
        let next_link = c.lhu(at(node, bolt::NEXT));
        c.sh(at(prev, bolt::NEXT), next_link);
    }
    let next_link = c.lh(at(node, bolt::NEXT));
    if (next_link as i64) >= 0 {
        let next = bolt_get_next_node(c, this, node);
        let prev_link = c.lhu(at(node, bolt::PREV));
        c.sh(at(next, bolt::PREV), prev_link);
    }
    c.sh(at(node, bolt::PREV), u64::MAX);
    c.sw(node as u32, u64::MAX);
    c.sh(at(node, bolt::MODEL_SLOT), u64::MAX);
    c.sh(at(node, bolt::TEXTURE_SLOT), u64::MAX);
    let head = rd(c, this, bolt::FREE_HEAD);
    let index = bolt_node_index(this, head);
    c.sh(at(node, bolt::NEXT), index);
    wr(c, this, bolt::FREE_HEAD, node);
    Some(index)
}

/// `BoltFileIndexManager_Reset(this)`: every node unlinked into the free list (-1 keys, slots
/// and masks cleared), the buckets emptied. Leaves -1 (the whole register) in `v0`.
pub fn bolt_reset(c: &mut Cpu, this: u64) -> R<u64> {
    call(
        c,
        EA_MEM_SET,
        &[this, u64::MAX, bolt::NODE_TABLE_BYTES as u64],
    )?;
    call(
        c,
        EA_MEM_SET,
        &[
            addi(this, bolt::BUCKETS as i32),
            0,
            bolt::BUCKET_TABLE_BYTES as u64,
        ],
    )?;
    wr(c, this, bolt::FREE_HEAD, this);
    for index in 0..bolt::NODES {
        let node = at(this, index * bolt::NODE_STRIDE);
        c.sh(node + bolt::PREV, sx(index.wrapping_sub(1)));
        c.sh(node + bolt::NEXT, sx(index + 1));
        c.sh(node + bolt::TEXTURE_MASK, 0);
        c.sh(node + bolt::MODEL_MASK, 0);
    }
    c.sh(
        at(this, (bolt::NODES - 1) * bolt::NODE_STRIDE + bolt::NEXT),
        u64::MAX,
    );
    Ok(u64::MAX)
}

/// `BoltFileIndexManager_ctor(this)`: `Reset`, answering `this`.
pub fn bolt_ctor(c: &mut Cpu, this: u64) -> R<u64> {
    call(c, 0x0019_cb60, &[this])?;
    Ok(this)
}

/// The file slot of `part` (`low`) in the node's mask/slot pair: -1 (the whole register) when the
/// node is missing or the part's bit is clear.
fn bolt_get_slot(c: &mut Cpu, this: u64, part: u64, low: u64, mask: u32, slot: u32) -> u64 {
    let node = bolt_find_node(c, this, part, low, 0);
    if node == 0 {
        return u64::MAX;
    }
    let bits = c.lh(at(node, mask));
    let set = sx(((bits as u32 as i32) >> (part as u32 & 31)) as u32) & 1;
    if set == 0 {
        return u64::MAX;
    }
    c.lh(at(node, slot))
}

/// Sets (`value >= 0`) or clears (negative) the part's bit and file slot; a node left with an
/// empty mask and no slot in the other half is freed. Returns what the old body left in `v0`.
fn bolt_set_slot(
    c: &mut Cpu,
    this: u64,
    part: u64,
    low: u64,
    value: u64,
    mask: u32,
    slot: u32,
    other_slot: u32,
) -> u64 {
    let create = u64::from(!value != 0);
    let node = bolt_find_node(c, this, part, low, create);
    if node == 0 {
        return node;
    }
    let old_mask = c.lhu(at(node, mask));
    let shift = part as u32 & 31;
    if (value as i64) >= 0 {
        let bit = sx(1u32 << shift);
        c.sh(at(node, slot), value);
        c.sh(at(node, mask), old_mask | bit);
        return bit;
    }
    let bits = c.lh(at(node, mask));
    let set = sx(((bits as u32 as i32) >> shift) as u32) & 1;
    if set == 0 {
        return 1;
    }
    let bit = sx(1u32 << shift);
    let new_mask = old_mask & !bit;
    c.sh(at(node, mask), new_mask);
    if (new_mask as u32) << 16 != 0 {
        return new_mask;
    }
    let other = c.lh(at(node, other_slot));
    if (other as i64) >= 0 {
        return other;
    }
    bolt_free_node(c, this, node).unwrap_or(0)
}

/// `BoltFileIndexManager_GetModelSlot(this, part, low)`.
pub fn bolt_get_model_slot(c: &mut Cpu, this: u64, part: u64, low: u64) -> u64 {
    bolt_get_slot(c, this, part, low, bolt::MODEL_MASK, bolt::MODEL_SLOT)
}

/// `BoltFileIndexManager_SetModelSlot(this, part, low, value)`.
pub fn bolt_set_model_slot(c: &mut Cpu, this: u64, part: u64, low: u64, value: u64) -> u64 {
    bolt_set_slot(
        c,
        this,
        part,
        low,
        value,
        bolt::MODEL_MASK,
        bolt::MODEL_SLOT,
        bolt::TEXTURE_SLOT,
    )
}

/// `BoltFileIndexManager_GetTextureSlot(this, part, low)`.
pub fn bolt_get_texture_slot(c: &mut Cpu, this: u64, part: u64, low: u64) -> u64 {
    bolt_get_slot(c, this, part, low, bolt::TEXTURE_MASK, bolt::TEXTURE_SLOT)
}

/// `BoltFileIndexManager_SetTextureSlot(this, part, low, value)`.
pub fn bolt_set_texture_slot(c: &mut Cpu, this: u64, part: u64, low: u64, value: u64) -> u64 {
    bolt_set_slot(
        c,
        this,
        part,
        low,
        value,
        bolt::TEXTURE_MASK,
        bolt::TEXTURE_SLOT,
        bolt::MODEL_SLOT,
    )
}

// ---------------------------------------------------------------------------------------------
// Constructors, destructors and the small virtual stubs of the overlay screens and the sound
// options state.

/// `cOVState` fields the screen constructors set (a state object, `UIState` base first).
pub mod ov {
    /// The owner/parameter word (`ctor(this, a1, owner)`).
    pub const OWNER: u32 = 0x98;
    pub const F48: u32 = 0x48;
    pub const F4C: u32 = 0x4c;
    pub const F54: u32 = 0x54;
    /// A halfword copied from the game global `SCREEN_ID_SOURCE`.
    pub const SCREEN_ID: u32 = 0x58;
    pub const F9C: u32 = 0x9c;
    pub const FA0: u32 = 0xa0;
}

/// The game global (`0x4a0000 + 0x2088`, a halfword) the constructors copy into `ov::SCREEN_ID`.
pub const SCREEN_ID_SOURCE: u32 = 0x004a_2088;

/// The vtable the overlay base class stores (the destructors, and the constructors' first store).
pub const OVERLAY_BASE_VTABLE: u32 = 0x0047_0000 + 0x4e08;
pub const HISCORE_VTABLE: u32 = 0x0047_0000 + 0x3b78;
pub const BE_OPTIONS_VTABLE: u32 = 0x0047_0000 + 0x2b88;
pub const IN_GAME_ERROR_VTABLE: u32 = 0x0047_0000 + 0x2ab0;
pub const RIVAL_PRE_VTABLE: u32 = 0x0047_0000 + 0x25c8;
pub const SAVE_REPLAY_VTABLE: u32 = 0x0047_0000 + 0x2440;
/// `cFEStateOptionsSound`'s vtable (the constructors) and the `UIState` base vtable (the
/// destructor).
pub const OPTIONS_SOUND_VTABLE: u32 = 0x0047_0000 - 0x39e0;
pub const UI_STATE_BASE_VTABLE: u32 = 0x0047_0000 - 0x2f30;

pub const MEM_CARD_STATE_CTOR_2: u32 = 0x001d_5330;
pub const MEM_CARD_STATE_CTOR: u32 = 0x001d_53b0;
pub const MEM_CARD_STATE_DTOR: u32 = 0x001d_5428;
pub const UI_STATE_ON_ACTIVATE: u32 = 0x0039_e4c0;

/// `cOVState` fields every overlay screen constructor sets after the `UIState` constructor:
/// the owner word, three cleared words, the screen's vtable and the screen-id halfword.
fn ov_init_fields(c: &mut Cpu, this: u64, owner: u64, vtable: u32) {
    wr(c, this, ov::OWNER, owner);
    wr(c, this, ov::F48, 0);
    wr(c, this, ov::F4C, 0);
    wr(c, this, ov::F54, 0);
    let screen_id = c.lhu(SCREEN_ID_SOURCE);
    wr(c, this, STATE_VTABLE, u64::from(vtable));
    c.sh(at(this, ov::SCREEN_ID), screen_id);
}

/// An overlay destructor: the base class vtable, then the `UIState` destructor with the
/// caller's lanes (its list clears delete nodes through virtual destructors).
fn ov_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> R<()> {
    wr(c, this, STATE_VTABLE, u64::from(OVERLAY_BASE_VTABLE));
    call(c, UI_STATE_DTOR, &[this, flags, a2, a3])?;
    Ok(())
}

/// `OVScreenHiscoreList_ctor(this)`.
pub fn hiscore_ctor(c: &mut Cpu, this: u64) -> R<u64> {
    call(c, UI_STATE_CTOR, &[this, 0])?;
    ov_init_fields(c, this, 0, HISCORE_VTABLE);
    Ok(this)
}

/// `OVScreenHiscoreList_ctor_2(this, a1, owner)`.
pub fn hiscore_ctor_2(c: &mut Cpu, this: u64, a1: u64, owner: u64) -> R<u64> {
    call(c, UI_STATE_CTOR, &[this, a1])?;
    ov_init_fields(c, this, owner, HISCORE_VTABLE);
    Ok(this)
}

/// `OVScreenHiscoreList_dtor(this, flags)`.
pub fn hiscore_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> R<()> {
    ov_dtor(c, this, flags, a2, a3)
}

/// `OVScreenBEOptions_ctor(this, a1, owner)`.
pub fn be_options_ctor(c: &mut Cpu, this: u64, a1: u64, owner: u64) -> R<u64> {
    call(c, UI_STATE_CTOR, &[this, a1])?;
    ov_init_fields(c, this, owner, BE_OPTIONS_VTABLE);
    Ok(this)
}

/// `OVScreenBEOptions_dtor(this, flags)`.
pub fn be_options_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> R<()> {
    ov_dtor(c, this, flags, a2, a3)
}

/// `OVScreenInGameError_ctor(this)`.
pub fn in_game_error_ctor(c: &mut Cpu, this: u64) -> R<u64> {
    call(c, UI_STATE_CTOR, &[this, 0])?;
    ov_init_fields(c, this, 0, IN_GAME_ERROR_VTABLE);
    Ok(this)
}

/// `OVScreenInGameError_ctor_2(this, a1, owner)`: also the continue flag (`+0xa0`) set and the
/// `+0x9c` word cleared.
pub fn in_game_error_ctor_2(c: &mut Cpu, this: u64, a1: u64, owner: u64) -> R<u64> {
    call(c, UI_STATE_CTOR, &[this, a1])?;
    ov_init_fields(c, this, owner, IN_GAME_ERROR_VTABLE);
    wr(c, this, ov::FA0, 1);
    wr(c, this, ov::F9C, 0);
    Ok(this)
}

/// `OVScreenInGameError_dtor(this, flags)`.
pub fn in_game_error_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> R<()> {
    ov_dtor(c, this, flags, a2, a3)
}

/// `OVScreenInGameError_v13`: an empty virtual.
pub fn in_game_error_v13() {}

/// `OVScreenInGameError_TransitionIn`: answers 1 (the transition is accepted).
pub fn in_game_error_transition_in() -> u64 {
    1
}

/// `OVScreenRivalPre_ctor(this, a1, owner)`.
pub fn rival_pre_ctor(c: &mut Cpu, this: u64, a1: u64, owner: u64) -> R<u64> {
    call(c, UI_STATE_CTOR, &[this, a1])?;
    ov_init_fields(c, this, owner, RIVAL_PRE_VTABLE);
    Ok(this)
}

/// `OVScreenRivalPre_dtor(this, flags)`.
pub fn rival_pre_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> R<()> {
    ov_dtor(c, this, flags, a2, a3)
}

/// `OVScreenSaveReplay_ctor(this, a1, a2)`: the memory-card state base (`a2` goes on as its
/// fourth argument), the save-replay vtable and `+0x22c` cleared.
pub fn save_replay_ctor(c: &mut Cpu, this: u64, a1: u64, a2: u64) -> R<u64> {
    call(c, MEM_CARD_STATE_CTOR_2, &[this, a1, 1, a2])?;
    wr(c, this, 0x22c, 0);
    wr(c, this, STATE_VTABLE, u64::from(SAVE_REPLAY_VTABLE));
    Ok(this)
}

/// `OVScreenSaveReplay_ctor_2(this)`.
pub fn save_replay_ctor_2(c: &mut Cpu, this: u64) -> R<u64> {
    call(c, MEM_CARD_STATE_CTOR, &[this, 0, 0])?;
    wr(c, this, STATE_VTABLE, u64::from(SAVE_REPLAY_VTABLE));
    Ok(this)
}

/// `OVScreenSaveReplay_dtor(this, flags)`: the save-replay vtable, then the memory-card state
/// base destructor with the caller's lanes.
pub fn save_replay_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> R<()> {
    wr(c, this, STATE_VTABLE, u64::from(SAVE_REPLAY_VTABLE));
    call(c, MEM_CARD_STATE_DTOR, &[this, flags, a2, a3])?;
    Ok(())
}

/// `cFEStateOptionsSound_ctor(this, owner)`: the `UIState` base (the caller's lanes), kind
/// `0x1d`, the vtable and the options-sound pending flag (`gp - 0x1c1c`) cleared.
pub fn options_sound_ctor(c: &mut Cpu, this: u64, owner: u64) -> R<u64> {
    call(c, UI_STATE_CTOR, &[this, owner])?;
    wr(c, this, 0xc, 0x1d);
    wr(c, this, STATE_VTABLE, u64::from(OPTIONS_SOUND_VTABLE));
    let flag = gp_addr(c, -0x1c1c);
    c.sw(flag, 0);
    Ok(this)
}

/// `cFEStateOptionsSound_ctor_2(this)`.
pub fn options_sound_ctor_2(c: &mut Cpu, this: u64) -> R<u64> {
    call(c, UI_STATE_CTOR, &[this, 0])?;
    wr(c, this, STATE_VTABLE, u64::from(OPTIONS_SOUND_VTABLE));
    Ok(this)
}

/// `cFEStateOptionsSound_dtor(this, flags)`: the `UIState` base vtable, then its destructor
/// with the caller's lanes.
pub fn options_sound_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> R<()> {
    wr(c, this, STATE_VTABLE, u64::from(UI_STATE_BASE_VTABLE));
    call(c, UI_STATE_DTOR, &[this, flags, a2, a3])?;
    Ok(())
}

/// `cFEStateOptionsSound_OnDeactivate`: an empty virtual.
pub fn options_sound_on_deactivate() {}

/// `cFEStateOptionsSound_OnActivate(this, ...)`: `UIState_OnActivate` with the caller's lanes.
pub fn options_sound_on_activate(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<()> {
    call(c, UI_STATE_ON_ACTIVATE, &[this, a1, a2, a3])?;
    Ok(())
}

/// `cFEStateOptionsSound_OnWidgetNotify(this, widget, event)`: 0 for event 6, 0x100 for event 9,
/// 0x101 otherwise.
pub fn options_sound_on_widget_notify(event: u64) -> u64 {
    match event {
        6 => 0,
        9 => 0x100,
        _ => 0x101,
    }
}

/// `cFEStateOptionsSound_v21(this, widget, event)`: 0 for event 0, else 0x100.
pub fn options_sound_v21(event: u64) -> u64 {
    if event == 0 { 0 } else { 0x100 }
}

/// `OVScreenBEOptions_v21(this, widget, event)`: 0x100 for event 0, else 0x101.
pub fn be_options_v21(event: u64) -> u64 {
    if event == 0 { 0x100 } else { 0x101 }
}

/// `OVScreenBEOptions_v22(this, widget, event)`: 0x100 for event 4, else 0x101.
pub fn be_options_v22(event: u64) -> u64 {
    if event == 4 { 0x100 } else { 0x101 }
}

// ---------------------------------------------------------------------------------------------
// `cFEStateRewardGalleryToys`: the toys page of the reward gallery. The state keeps the item
// count, the icon base pointer and the table of up to 28 item pointers (`+0xa28`).

pub mod toys {
    /// Number of items collected so far (the next free slot of the table).
    pub const ITEM_COUNT: u32 = 0x68;
    /// The rewards file's item records (`file + 0x20`), 16 bytes each.
    pub const RECORDS: u32 = 0xa24;
    /// The table of item pointers.
    pub const ITEMS: u32 = 0xa28;
    pub const ITEM_SLOTS: u32 = 28;
    /// Field of an item record: the name of the icon texture (a pointer to its text).
    pub const RECORD_NAME: u32 = 0x8;
}

pub const GALLERY_CTOR: u32 = 0x001c_eea0;
pub const GALLERY_FIND_TEXTURE_BY_NAME: u32 = 0x001c_fdd0;
pub const BE_TOY_COUNT: u32 = 0x0015_7310;
pub const BE_REWARDS_FILE: u32 = 0x0015_a478;
/// The `cFEStateRewardGalleryToys` vtable.
pub const TOYS_VTABLE: u32 = 0x0047_0000 - 0x63b8;
/// The icon file name (`"…"` in `.rodata`).
pub const TOYS_ICON_PATH: u32 = 0x0046_0000 + 0x7118;

/// Zeroes the item table (the first slot is `+0xa28`, the last `+0xa94`).
fn toys_clear_table(c: &mut Cpu, this: u64) {
    for slot in 0..toys::ITEM_SLOTS {
        wr(c, this, toys::ITEMS + 4 * slot, 0);
    }
}

/// `cFEStateRewardGalleryToys_ctor(this, a1, a2, a3)`: the gallery base (`a2` as a signed byte,
/// `7` in the fifth lane), the toys vtable, an empty item table.
pub fn toys_ctor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let a2 = sx(a2 as u8 as i8 as i32 as u32);
    call(c, GALLERY_CTOR, &[this, a1, a2, a3, 7])?;
    wr(c, this, toys::RECORDS, 0);
    wr(c, this, STATE_VTABLE, u64::from(TOYS_VTABLE));
    toys_clear_table(c, this);
    Ok(this)
}

/// `cFEStateRewardGalleryToys_GetIconPath`: the constant icon file name.
pub fn toys_get_icon_path() -> u64 {
    sx(TOYS_ICON_PATH)
}

/// `cFEStateRewardGalleryToys_v26(this, index)` (`getIconID`): the texture named by the first
/// four characters of the item's icon name (`strncpy` into a five-byte buffer, terminated),
/// looked up by the gallery. The text is built here and lent to the lookup for that one call.
pub fn toys_get_icon_id(c: &mut Cpu, this: u64, index: u64) -> R<u64> {
    let slot = addu(this, sx((index as u32) << 2));
    let record = c.lw(at(slot, toys::ITEMS));
    let name = rd(c, record, toys::RECORD_NAME);
    let mut text = [0u8; 5];
    for (i, character) in text.iter_mut().take(4).enumerate() {
        let byte = c.lbu(at(name, i as u32)) as u8;
        if byte == 0 {
            break;
        }
        *character = byte;
    }
    lend(c, 0x10, |c, buffer| {
        for (i, &byte) in text.iter().enumerate() {
            c.sb(buffer + i as u32, u64::from(byte));
        }
        call(c, GALLERY_FIND_TEXTURE_BY_NAME, &[this, sx(buffer)])
    })
}

/// `cFEStateRewardGalleryToys_InitButtons(this)`: the item pointers of every toy the rewards file
/// knows, in the table (the count and the record base are kept in the state). Leaves the last
/// table slot's address (or the rewards file, with no toys) in the result register.
pub fn toys_init_buttons(c: &mut Cpu, this: u64) -> R<u64> {
    let library = call(c, BE_GET, &[])?;
    let interface = call(c, BE_INTERFACE, &[library, 0xd])?;
    let count = call(c, BE_TOY_COUNT, &[interface])?;
    wr(c, this, toys::ITEM_COUNT, 0);
    let file = call(c, BE_REWARDS_FILE, &[])?;
    let records = rd(c, file, 0x20);
    wr(c, this, toys::RECORDS, records);
    if (count as i64) <= 0 {
        return Ok(file);
    }
    let table = addi(this, toys::ITEMS as i32);
    let mut index = 0u32;
    loop {
        let filled = rd(c, this, toys::ITEM_COUNT);
        let record_base = rd(c, this, toys::RECORDS);
        let record = addu(record_base, sx(index << 4));
        index = index.wrapping_add(1);
        let slot = addu(table, sx((filled as u32) << 2));
        c.sw(slot as u32, record);
        wr(c, this, toys::ITEM_COUNT, addu(filled, 1));
        if (sx(index) as i64) >= (count as i64) {
            return Ok(slot);
        }
    }
}

/// `cFEStateRewardGalleryToys_ClearItemFlags(this)`: the count and the record base cleared, the
/// item table zeroed. Leaves `this + 0xa24` in the result register.
pub fn toys_clear_item_flags(c: &mut Cpu, this: u64) -> u64 {
    wr(c, this, toys::ITEM_COUNT, 0);
    wr(c, this, toys::RECORDS, 0);
    toys_clear_table(c, this);
    addi(this, toys::RECORDS as i32)
}

// ---------------------------------------------------------------------------------------------
// `OVScreenHiscoreList`: the high-score list overlay screen.

pub const OVERLAY_INIT: u32 = 0x0020_a380;
pub const UI_SHOW_OBJECT: u32 = 0x0039_e948;
pub const UI_HIDE_OBJECT: u32 = 0x0039_e8b8;
pub const UI_SWITCH_STATE: u32 = 0x0039_f400;
pub const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
pub const PLAY_FE_SOUND: u32 = 0x0029_4f78;
/// Names in `.rodata`: the screen ("hiscorelist") and its help text widgets.
pub const HISCORE_SCREEN_NAME: u32 = below_470000(0x1628);
pub const HELPTEXT_02: u32 = below_470000(0x1618);
pub const HELPTEXT_01: u32 = below_470000(0x1608);
pub const HELPTXT_01: u32 = below_470000(0x15f8);
pub const HELPTXT_02: u32 = below_470000(0x15e8);
/// The byte at `0x535c10`: the game mode that picks which help text shows.
pub const HISCORE_MODE: u32 = 0x0053_5c10;
/// `BE` interface 8 fields: two limits whose sign says "nothing to show".
pub const BE_LIMIT_A: u32 = 0x18;
pub const BE_LIMIT_B: u32 = 0x1c;
/// The sound the screen plays when it opens.
pub const HISCORE_OPEN_SOUND: u64 = 0xe;

/// `OVScreenHiscoreList_Init(this)`: creates and starts the screen, shows the help text the
/// game mode wants (mode 0 or 5: the second text of the pair, otherwise the first one is hidden),
/// hides both text lines when neither limit of the interface is set, and plays the open sound.
pub fn hiscore_init(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = rd(c, this, STATE_ENGINE);
    let hash = call(c, STR_HASH, &[sx(HISCORE_SCREEN_NAME)])?;
    let screen = call(c, UI_CREATE_SCREEN, &[engine, this, hash, 0])?;
    wr(c, this, STATE_SCREEN, screen);
    if screen != 0 {
        call(c, UI_START_THREAD, &[screen, 0, 0])?;
    }
    call(c, OVERLAY_INIT, &[this])?;
    let library = call(c, BE_GET, &[])?;
    call(c, BE_INTERFACE, &[library, 0])?;
    let mode = c.lb(HISCORE_MODE);
    if mode == 0 || mode == 5 {
        call(c, UI_SHOW_OBJECT, &[this, sx(HELPTEXT_02)])?;
    } else {
        call(c, UI_HIDE_OBJECT, &[this, sx(HELPTEXT_01)])?;
    }
    let library = call(c, BE_GET, &[])?;
    let interface = call(c, BE_INTERFACE, &[library, 8])?;
    let visible =
        (rd(c, interface, BE_LIMIT_A) as i64) >= 0 || (rd(c, interface, BE_LIMIT_B) as i64) >= 0;
    if !visible {
        call(c, UI_HIDE_OBJECT, &[this, sx(HELPTXT_01)])?;
        call(c, UI_HIDE_OBJECT, &[this, sx(HELPTXT_02)])?;
    }
    let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
    call(c, PLAY_FE_SOUND, &[audio, HISCORE_OPEN_SOUND])
}

/// `OVScreenHiscoreList_OnWidgetAction(this, widget, action)`: action 5 on a widget switches to
/// the state the widget's engine answers (a widget whose `+0x18` is 1 asks the engine's owner,
/// through its virtual at `+0x20`, which state; any other widget switches to none). `None`: a null
/// widget, `v0` is not touched.
pub fn hiscore_on_widget_action(
    c: &mut Cpu,
    this: u64,
    widget: u64,
    action: u64,
) -> R<Option<u64>> {
    if widget == 0 {
        return Ok(None);
    }
    if action != 5 {
        return Ok(Some(5));
    }
    let state = if rd(c, widget, 0x18) == 1 {
        let engine = rd(c, this, STATE_ENGINE);
        let owner = rd(c, engine, 0);
        vcall(c, owner, 4, 0x20, &[this, 1, owner])?
    } else {
        0
    };
    let engine = rd(c, this, STATE_ENGINE);
    let result = call(c, UI_SWITCH_STATE, &[addi(engine, 0x18), state])?;
    Ok(Some(result))
}

// ---------------------------------------------------------------------------------------------
// `OVScreenBEOptions`: the options page of the pause menu overlay.

pub const OVERLAY_UPDATE: u32 = 0x0020_e900;
pub const UI_SCREEN_LOOKUP: u32 = 0x0039_c778;
pub const UI_CLOSE_TOP_STATES: u32 = 0x0039_f190;
pub const UI_LIST_GET_AT: u32 = 0x0039_7870;
pub const UI_SHOW_CLAMP_ALPHA_HALF: u32 = 0x0019_4498;
/// The name the options screen looks up in its update (`"TransitionOut"`).
pub const BE_OPTIONS_TRANSITION_OUT: u32 = below_470000(0x1fb0);
/// `"save"`: the item whose list tag `OnWidgetNotify` compares.
pub const BE_OPTIONS_SAVE_TAG: u32 = 0x004a_24e8;
/// Widget names `OnRender` brightens (`0x4a0000 + ..`, `0x470000 - ..`).
pub const BE_OPTIONS_NAME_A: u32 = 0x004a_24e0;
pub const BE_OPTIONS_NAME_B: u32 = below_470000(0x690);
pub const BE_OPTIONS_NAME_C: u32 = 0x004a_24a8;
/// The game-wide byte block `OnRender` reads (`+0x48`, `+0x49`) and the word before it.
pub const OPTIONS_BYTES: u32 = 0x0053_5bc8;
pub const OPTIONS_BYTE_MODE: u32 = 0x48;
pub const OPTIONS_BYTE_LOCK: u32 = 0x49;
pub const OPTIONS_WORD: u32 = 0x0053_4b30;
/// `gp - 0x204`: the current pause-menu description (`+0x64`, `+0x68` hold two flags).
pub const GP_PAUSE_MENU: i32 = -0x204;
/// `gp - 0x848`: the application; `+0x78` is its game object.
pub const GP_APP: i32 = -0x848;
pub const APP_GAME: u32 = 0x78;

/// Finds the widget `name` of the screen and, when it exists, brightens it
/// (`UIObject_ShowClampAlphaHalf`). Leaves what the old body leaves in `v0`: 0 for a missing
/// widget, the brighten call's answer otherwise.
fn be_options_brighten(c: &mut Cpu, this: u64, name: u32) -> R<u64> {
    let hash = call(c, STR_HASH, &[sx(name)])?;
    let screen = rd(c, this, STATE_SCREEN);
    let widget = call(c, UI_FIND_OBJECT, &[screen, hash])?;
    if widget == 0 {
        return Ok(0);
    }
    call(c, UI_SHOW_CLAMP_ALPHA_HALF, &[widget])
}

/// `OVScreenBEOptions_OnRender(this)`: while the options are not locked (or the word at
/// `0x534b30` is set) the transition item, the two named widgets and the `save` item are
/// brightened; with the lock byte at 2 and the mode byte at 4 only the first part is skipped.
/// Leaves `0` or the last brighten call's answer in the result register.
pub fn be_options_on_render(c: &mut Cpu, this: u64) -> R<u64> {
    let library = call(c, BE_GET, &[])?;
    call(c, BE_INTERFACE, &[library, 0])?;
    let app = gp_word(c, GP_APP);
    let game = rd(c, app, APP_GAME);
    call(c, BE_INTERFACE, &[game, 7])?;

    let mode_byte = if c.lw(OPTIONS_WORD) == 0 && (c.lb(OPTIONS_BYTES + OPTIONS_BYTE_LOCK) ^ 2) == 0
    {
        c.lb(OPTIONS_BYTES + OPTIONS_BYTE_MODE)
    } else {
        let hash = call(c, STR_HASH, &[sx(BE_OPTIONS_NAME_A)])?;
        let screen = rd(c, this, STATE_SCREEN);
        let widget = call(c, UI_FIND_OBJECT, &[screen, hash])?;
        if widget != 0 {
            vcall(c, widget, 8, 0x40, &[1, widget])?;
        }
        be_options_brighten(c, this, BE_OPTIONS_NAME_B)?;
        be_options_brighten(c, this, BE_OPTIONS_NAME_C)?;
        c.lb(OPTIONS_BYTES + OPTIONS_BYTE_MODE)
    };
    if (mode_byte ^ 4) == 0 {
        return Ok(0);
    }
    be_options_brighten(c, this, BE_OPTIONS_SAVE_TAG)
}

/// `OVScreenBEOptions_Update(this)`: the overlay update, then (while the current pause-menu
/// description has one of its two flags clear) the screen's "transition out" thread started with
/// the looked-up value and the engine's top states closed. The result register holds the last
/// call's answer or the last flag read.
pub fn be_options_update(c: &mut Cpu, this: u64) -> R<u64> {
    // The old body is `jal 0x20e900` with nothing set: a1..a3 and t0..t3 are the caller's whole
    // (audit decision 0020e900 `a3`, FIXED).
    let mut result = call_keep(c, OVERLAY_UPDATE, &[this])?;
    let menu = gp_word(c, GP_PAUSE_MENU);
    if menu == 0 {
        return Ok(result);
    }
    result = rd(c, menu, 0x68);
    let mut closing = result == 0;
    if !closing {
        result = rd(c, menu, 0x64);
        closing = result == 0;
    }
    if !closing {
        return Ok(result);
    }
    let hash = call(c, STR_HASH, &[sx(BE_OPTIONS_TRANSITION_OUT)])?;
    let screen = rd(c, this, STATE_SCREEN);
    let value = call(c, UI_SCREEN_LOOKUP, &[screen, hash])?;
    if value != 0xffff {
        let screen = rd(c, this, STATE_SCREEN);
        call(c, UI_START_THREAD, &[screen, value & 0xffff, 1])?;
    }
    let engine = rd(c, this, STATE_ENGINE);
    call(c, UI_CLOSE_TOP_STATES, &[addi(engine, 0x18), 1])
}

/// `OVScreenBEOptions_OnWidgetNotify(this, widget, event, index)`: event 6 (a list item chosen)
/// answers 0x100 when the item's tag (`+0x38`) differs from the hash of `"save"`, else 0x101;
/// events 8 and 9 answer 0x100, every other event 0x101.
pub fn be_options_on_widget_notify(c: &mut Cpu, widget: u64, event: u64, index: u64) -> R<u64> {
    match event {
        6 => {
            let item = call(c, UI_LIST_GET_AT, &[addi(widget, 0x74), index])?;
            let tag = rd(c, item, 0x38);
            let hash = call(c, STR_HASH, &[sx(BE_OPTIONS_SAVE_TAG)])?;
            Ok(if tag != hash { 0x100 } else { 0x101 })
        }
        8 | 9 => Ok(0x100),
        _ => Ok(0x101),
    }
}

// ---------------------------------------------------------------------------------------------
// `OVScreenBEOptions_Init` and `OVScreenBEOptions_OnWidgetAction`: the pause menu's options page.
// The saved options word (`0x535610`: HUD in bits 30..31, music volume 0..3, speech volume 4..7,
// sfx volume 8..11, sfx sub-channels bit 16, music channel bit 17) is read in place where the old
// bodies copied the 0x288-byte options record onto their stack before each read.

/// Names (`.rodata`/`.sdata`) of the page's screen and widgets.
const BEO_SCREEN_NAME: u32 = below_470000(0x728); // "37beoptions"
const BEO_HUD_LIST: u32 = 0x004a_2498;
const BEO_CAMERA_1_LIST: u32 = 0x004a_24a0;
const BEO_CAMERA_2_LIST: u32 = 0x004a_24a8;
const BEO_MUSIC_SLIDER: u32 = 0x004a_24b0;
const BEO_SFX_SLIDER: u32 = 0x004a_24b8;
const BEO_SPEECH_SLIDER: u32 = 0x004a_24c0;
const BEO_DJ_SPEECH_LIST: u32 = 0x004a_24c8;
const BEO_ARCADE_SFX_LIST: u32 = 0x004a_24d0;
const BEO_TALK_ITEM: u32 = 0x004a_24d8;
const BEO_TALK_PAIR: u32 = below_470000(0x660);
const BEO_TALK_SLIDER: u32 = below_470000(0x650);
const BEO_CAMERA_1_LABEL: u32 = below_470000(0x6b0);
const BEO_CAMERA_2_LABEL: u32 = below_470000(0x690);
/// The localisation key of the "camera %d" label text.
const BEO_CAMERA_KEY: u32 = below_470000(0x6a0);
/// The texts of the HUD entries (ids 0..2), the camera entries (ids 0x3c..0x3e) and the off/on
/// entries (ids 0 and 1).
const BEO_HUD_TEXTS: [u32; 3] = [
    below_470000(0x718),
    below_470000(0x708),
    below_470000(0x6f0),
];
const BEO_CAMERA_TEXTS: [u32; 3] = [
    below_470000(0x6e0),
    below_470000(0x6d0),
    below_470000(0x6c0),
];
const BEO_OFF_ON_TEXTS: [u32; 2] = [below_470000(0x680), below_470000(0x670)];
/// The static colour the talk item gets when this is not a network game (16 bytes, copied to
/// `+0x88` of the widget).
const BEO_STATIC_COLOUR: u32 = 0x004c_66c8;
const BEO_COLOUR_FIELD: u32 = 0x88;

/// Widget vtable slots (byte offsets of `{ delta, fn }`): `setStatic`, `setVisible` and the
/// alpha-state setter the pause screens call (`v25`).
const WIDGET_SET_STATIC: u32 = 0x40;
const WIDGET_SET_VISIBLE: u32 = 0x48;
const WIDGET_SET_STATE_V25: u32 = 0xc8;

/// `gp + 0x304`: the voice-chat manager (`cVoipMan`).
const GP_VOIP: i32 = 0x304;
const VOIP_SET_VOLUME: u32 = 0x0026_6f58;
const VOIP_ACTIVATE: u32 = 0x0026_6e30;
const VOIP_DEACTIVATE: u32 = 0x0026_6e88;
/// The talk slider's range; the voice level is shown in tenths.
const BEO_TALK_RANGE: u64 = 10;

/// Open sub-screen and event constants of `OnWidgetAction`.
const BEO_POPUP_TAG: u32 = below_470000(0x640);
/// `app->game_module` (`+0x84`), the object the view manager and the UI engine hang off.
const APP_GAME_MODULE: u32 = 0x84;
const BEO_POPUP_SIZE: u64 = 0x27c;
const BEO_POPUP_ALLOC_FLAGS: u64 = 0x100;
const BEO_POPUP_KIND: u64 = 0x2a;
const OVERLAY_POPUP_CTOR: u32 = 0x0021_1088;
/// `CameraChaseController_SetAlgorithm(controller, algorithm)`.
const CAMERA_SET_ALGORITHM: u32 = 0x0016_1ef0;
const UI_PUSH_SPECIAL: u32 = 0x0039_f320;
/// The popup's flag word (`+0x1c`): bits 8..13 become 1.
const POPUP_FLAGS: u32 = 0x1c;

/// `cVoipMan_GetStatus(voip)` as the owned pair `(level, max)`; a disconnected manager gives
/// zeros (the old body left its zeroed locals).
fn voip_status(c: &mut Cpu, voip: u64) -> R<(u32, u32)> {
    Ok(
        ssx3_game_dirtysock::tagsunk_5::c_voip_man_get_status_value(c, voip as u32)?
            .unwrap_or((0, 0)),
    )
}

/// `UIListBox_AddEntryByStringID(list, StrHash(text), id)` for each `(text, id)`.
fn be_options_add_entries(c: &mut Cpu, list: u64, entries: &[(u32, u64)]) -> R<()> {
    for &(text, id) in entries {
        let hash = call(c, STR_HASH, &[sx(text)])?;
        call(c, UI_LIST_ADD_ENTRY, &[list, hash, id])?;
    }
    Ok(())
}

/// The game's view manager (`App->game->view_man`, a `GameViewMan`).
fn be_options_view_manager(c: &mut Cpu) -> u32 {
    let app = gp_word(c, GP_APP);
    let game = rd(c, app, APP_GAME_MODULE);
    module_word(c, game, |g| g.view_man) as u32
}

/// The chase camera's controller of player `player`'s camera (`PlayerCamera[player]`, 0 or 1).
fn be_options_camera_controller(c: &mut Cpu, view_man: u32, player: u32) -> u64 {
    let camera = view_camera(c, view_man, player);
    sx(c.read_object::<GameCamera, _>(camera, |g| g.chase_controller))
}

/// The camera algorithm a camera's chase controller is set to (`controller + 0x18`).
fn be_options_camera_algorithm(c: &mut Cpu, view_man: u32, player: u32) -> u64 {
    let controller = be_options_camera_controller(c, view_man, player);
    rd(c, controller, 0x18)
}

/// The "camera N" caption below a camera list: the localised format with the player number.
fn be_options_camera_label(c: &mut Cpu, this: u64, name: u32, player: u32) -> R<()> {
    let label = find_widget(c, this, name)?;
    if label == 0 {
        return Ok(());
    }
    let format = lookup_string(c, BEO_CAMERA_KEY)?;
    let Some(format) = guest_wide(c, format) else {
        return Ok(());
    };
    let text = wide_format(c, &format, &[WArg::Int(player)]);
    lend_wide(c, &text, |c, buffer| {
        call(c, UI_TEXT_SET_WIDE, &[label, sx(buffer)])
    })
    .map(|_| ())
}

/// An off/on list box of the options page: the two entries, the saved flag selected and applied
/// to the audio system (the word is read again for the call, as the old body copied the options
/// record again).
fn be_options_switch_list(
    c: &mut Cpu,
    this: u64,
    tag: u32,
    setter: u32,
    flag: fn(&mut Cpu) -> u64,
) -> R<()> {
    let list = find_widget(c, this, tag)?;
    if list == 0 {
        return Ok(());
    }
    let entries = [(BEO_OFF_ON_TEXTS[0], 0), (BEO_OFF_ON_TEXTS[1], 1)];
    be_options_add_entries(c, list, &entries)?;
    let key = flag(c);
    options_sound_select(c, list, key);
    let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
    let applied = flag(c);
    call(c, setter, &[audio, applied]).map(|_| ())
}

fn be_options_dj_speech_flag(c: &mut Cpu) -> u64 {
    u64::from(((c.lw(OPTIONS_WORD_0) as u32) >> 17) & 1)
}

fn be_options_arcade_sfx_flag(c: &mut Cpu) -> u64 {
    c.lhu(OPTIONS_WORD_0 + 2) & 1
}

/// `OVScreenBEOptions_Init(this)` (0x1f9188): creates and starts the "37beoptions" screen and
/// fills its widgets from the saved options: the HUD list (selected by bits 30..31), the two
/// camera lists (selected by the chase camera algorithm of each player, with their "camera N"
/// captions), the music, sfx and speech volume sliders and the DJ speech and arcade sfx lists
/// (each also applied to the audio system), the voice-chat widgets of a network game (the talk
/// slider shows the voice level in tenths and (de)activates the voice manager) or else the talk
/// item greyed out.
pub fn be_options_init(c: &mut Cpu, this: u64) -> R<()> {
    let engine = rd(c, this, STATE_ENGINE);
    let hash = call(c, STR_HASH, &[sx(BEO_SCREEN_NAME)])?;
    let screen = call(c, UI_CREATE_SCREEN, &[engine, this, hash, 0])?;
    wr(c, this, STATE_SCREEN, screen);
    if screen != 0 {
        call(c, UI_START_THREAD, &[screen, 0, 0])?;
    }
    call_keep(c, OVERLAY_INIT, &[this])?;
    let library = call(c, BE_GET, &[])?;
    call(c, BE_INTERFACE, &[library, 4])?;

    let list = find_widget(c, this, BEO_HUD_LIST)?;
    if list != 0 {
        let entries = [
            (BEO_HUD_TEXTS[0], 0),
            (BEO_HUD_TEXTS[1], 1),
            (BEO_HUD_TEXTS[2], 2),
        ];
        be_options_add_entries(c, list, &entries)?;
        let key = u64::from((c.lw(OPTIONS_WORD_0) as u32) >> 30);
        options_sound_select(c, list, key);
    }

    let camera_entries = [
        (BEO_CAMERA_TEXTS[0], 0x3c),
        (BEO_CAMERA_TEXTS[1], 0x3d),
        (BEO_CAMERA_TEXTS[2], 0x3e),
    ];
    let list = find_widget(c, this, BEO_CAMERA_1_LIST)?;
    if list != 0 {
        be_options_add_entries(c, list, &camera_entries)?;
        let views = be_options_view_manager(c);
        let algorithm = be_options_camera_algorithm(c, views, 0);
        options_sound_select(c, list, algorithm);
        be_options_camera_label(c, this, BEO_CAMERA_1_LABEL, 1)?;
    }
    let list = find_widget(c, this, BEO_CAMERA_2_LIST)?;
    if list != 0 {
        be_options_add_entries(c, list, &camera_entries)?;
        let views = be_options_view_manager(c);
        if view_count(c, views) >= 2 {
            let algorithm = be_options_camera_algorithm(c, views, 1);
            options_sound_select(c, list, algorithm);
        }
        be_options_camera_label(c, this, BEO_CAMERA_2_LABEL, 2)?;
    }

    options_sound_slider(c, this, BEO_MUSIC_SLIDER, AUDIO_SET_MUSIC_VOLUME, |c| {
        u64::from((c.lw(OPTIONS_WORD_0) as u32) & 0xf)
    })?;
    options_sound_slider(c, this, BEO_SFX_SLIDER, AUDIO_SET_SFX_VOLUME, |c| {
        u64::from(((c.lw(OPTIONS_WORD_0) as u32) >> 8) & 0xf)
    })?;
    options_sound_slider(c, this, BEO_SPEECH_SLIDER, AUDIO_SET_SPEECH_VOLUME, |c| {
        u64::from((c.lbu(OPTIONS_WORD_0) as u32) >> 4)
    })?;
    be_options_switch_list(
        c,
        this,
        BEO_DJ_SPEECH_LIST,
        AUDIO_SET_MUSIC_CHANNEL_ENABLED,
        be_options_dj_speech_flag,
    )?;
    be_options_switch_list(
        c,
        this,
        BEO_ARCADE_SFX_LIST,
        AUDIO_SET_SFX_SUB_CHANNELS_ENABLED,
        be_options_arcade_sfx_flag,
    )?;

    // The talk pair is hidden and static; a network game shows it again below.
    let pair = find_widget(c, this, BEO_TALK_PAIR)?;
    if pair != 0 {
        vcall(c, pair, 8, WIDGET_SET_VISIBLE, &[0])?;
        vcall(c, pair, 8, WIDGET_SET_STATIC, &[1])?;
    }
    let app = gp_word(c, GP_APP);
    let game = rd(c, app, APP_GAME);
    call(c, BE_INTERFACE, &[game, 7])?;
    if c.lw(OPTIONS_WORD) == 0 {
        // Not a network game: the talk item is greyed out and hidden.
        let talk = find_widget(c, this, BEO_TALK_ITEM)?;
        if talk == 0 {
            return Ok(());
        }
        vcall(c, talk, 8, WIDGET_SET_STATE_V25, &[1])?;
        for i in 0..16 {
            let byte = c.lbu(BEO_STATIC_COLOUR + i);
            c.sb(at(talk, BEO_COLOUR_FIELD) + i, byte);
        }
        vcall(c, talk, 8, WIDGET_SET_STATIC, &[1])?;
        vcall(c, talk, 8, WIDGET_SET_VISIBLE, &[0])?;
        return Ok(());
    }
    let pair = find_widget(c, this, BEO_TALK_PAIR)?;
    let talk = find_widget(c, this, BEO_TALK_ITEM)?;
    let slider = find_widget(c, this, BEO_TALK_SLIDER)?;
    if pair == 0 || talk == 0 || slider == 0 {
        return Ok(());
    }
    for widget in [pair, talk, slider] {
        vcall(c, widget, 8, WIDGET_SET_VISIBLE, &[1])?;
        vcall(c, widget, 8, WIDGET_SET_STATIC, &[0])?;
    }
    wr(c, slider, 0x78, BEO_TALK_RANGE);
    let voip = gp_word(c, GP_VOIP);
    let (level, _max) = voip_status(c, voip)?;
    wr(
        c,
        slider,
        SLIDER_VALUE,
        sx((level as i32).wrapping_div(10) as u32),
    );
    let voip = gp_word(c, GP_VOIP);
    if (level as i32) < 10 {
        call(c, VOIP_DEACTIVATE, &[voip])?;
    } else {
        call(c, VOIP_ACTIVATE, &[voip])?;
    }
    Ok(())
}
pub fn be_options_init_a(c: &mut Cpu) {
    adapt(c, be_options_init_a_entry)
}

fn be_options_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    be_options_init(c, this)?;
    Ok(Out::VOID)
}

/// `Is_FA238`: whether the widget's tag (`+0x38`) is the hash of the name at `name`.
fn be_options_is_widget(c: &mut Cpu, widget: u64, name: u32) -> R<bool> {
    let tag = rd(c, widget, WIDGET_TAG);
    let hash = call(c, STR_HASH, &[sx(name)])?;
    Ok(tag == hash)
}

/// The chase controller of one player's camera (0 or 1) gets the list box's selected value.
fn be_options_set_camera_algorithm(c: &mut Cpu, widget: u64, player: u32) -> R<()> {
    let selected = call(c, UI_LISTBOX_GET_SELECTED_VALUE, &[widget])?;
    let views = be_options_view_manager(c);
    let controller = be_options_camera_controller(c, views, player);
    call(c, CAMERA_SET_ALGORITHM, &[controller, selected]).map(|_| ())
}

/// Stores `value` into the bits of the options word that `mask` covers.
fn be_options_store_bits(c: &mut Cpu, mask: u32, value: u32) {
    let word = c.lw(OPTIONS_WORD_0) as u32;
    c.sw(OPTIONS_WORD_0, u64::from((word & !mask) | (value & mask)));
}

/// `OVScreenBEOptions_OnWidgetAction(this, widget, event)` (0x1fa238): event 5 on the save item
/// opens the save popup, event 6 closes the top state, event 9 stores the changed control into
/// the options word (HUD, the two camera algorithms, the volumes, the DJ speech and arcade sfx
/// switches; each volume and switch is also applied to the audio system) and, for the talk
/// slider of a network game, sets the voice level; every event 9 ends with the options
/// interface's slot-1 call. The interface is looked up for every event of a widget.
pub fn be_options_on_widget_action(c: &mut Cpu, this: u64, widget: u64, event: u64) -> R<()> {
    if widget == 0 {
        return Ok(());
    }
    let library = call(c, BE_GET, &[])?;
    let interface = call(c, BE_INTERFACE, &[library, 4])?;
    match event {
        5 => {
            if be_options_is_widget(c, widget, BE_OPTIONS_SAVE_TAG)? {
                let app = gp_word(c, GP_APP);
                let game = rd(c, app, APP_GAME_MODULE);
                let stack = module_word(c, game, |g| g.ui_engine);
                let memory = call(
                    c,
                    EA_MEM_ALLOC_NAMED,
                    &[BEO_POPUP_SIZE, sx(BEO_POPUP_TAG), BEO_POPUP_ALLOC_FLAGS, 0],
                )?;
                let engine = rd(c, this, STATE_ENGINE);
                let owner_flag = c.lbu(at(this, 0x14));
                let popup = call(
                    c,
                    OVERLAY_POPUP_CTOR,
                    &[memory, engine, owner_flag, BEO_POPUP_KIND],
                )?;
                let flags = c.lw(at(popup, POPUP_FLAGS)) as u32;
                c.sw(
                    at(popup, POPUP_FLAGS),
                    u64::from((flags & 0xffff_c0ff) | 0x100),
                );
                call(c, UI_PUSH_SPECIAL, &[addi(stack, 0x18), popup, 0, 0])?;
            }
        }
        6 => {
            let engine = rd(c, this, STATE_ENGINE);
            call(c, UI_CLOSE_TOP_STATES, &[addi(engine, 0x18), 1])?;
        }
        9 => {
            be_options_widget_changed(c, widget)?;
            let app = gp_word(c, GP_APP);
            let game = rd(c, app, APP_GAME);
            call(c, BE_INTERFACE, &[game, 7])?;
            if c.lw(OPTIONS_WORD) != 0 && be_options_is_widget(c, widget, BEO_TALK_SLIDER)? {
                let voip = gp_word(c, GP_VOIP);
                let (_level, max) = voip_status(c, voip)?;
                let level = (c.lw(at(widget, SLIDER_VALUE)) as i32).wrapping_mul(10);
                let voip = gp_word(c, GP_VOIP);
                call(c, VOIP_SET_VOLUME, &[voip, sx(level as u32), sx(max)])?;
                let voip = gp_word(c, GP_VOIP);
                if level < 10 {
                    call(c, VOIP_DEACTIVATE, &[voip])?;
                } else {
                    call(c, VOIP_ACTIVATE, &[voip])?;
                }
            }
            vcall(c, interface, 0xc, 8, &[])?;
        }
        _ => {}
    }
    Ok(())
}
pub fn be_options_on_widget_action_a(c: &mut Cpu) {
    adapt(c, be_options_on_widget_action_a_entry)
}

fn be_options_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let event = a.d(2);
    be_options_on_widget_action(c, this, widget, event)?;
    Ok(Out::VOID)
}

/// The widget tests of event 9, in the old body's order: the first control whose name matches
/// stores its value (and applies it); none matching changes nothing.
fn be_options_widget_changed(c: &mut Cpu, widget: u64) -> R<()> {
    if be_options_is_widget(c, widget, BEO_HUD_LIST)? {
        let selected = c.lbu(at(widget, crate::festates_4::list_box::SELECTED)) as u32;
        be_options_store_bits(c, 0xc000_0000, selected << 30);
    } else if be_options_is_widget(c, widget, BEO_CAMERA_1_LIST)? {
        be_options_set_camera_algorithm(c, widget, 0)?;
    } else if be_options_is_widget(c, widget, BEO_CAMERA_2_LIST)? {
        be_options_set_camera_algorithm(c, widget, 1)?;
    } else if be_options_is_widget(c, widget, BEO_MUSIC_SLIDER)? {
        let volume = (c.lbu(at(widget, SLIDER_VALUE)) as u32) & 0xf;
        be_options_store_bits(c, 0xf, volume);
        let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
        let applied = u64::from((c.lw(OPTIONS_WORD_0) as u32) & 0xf);
        call(c, AUDIO_SET_MUSIC_VOLUME, &[audio, applied])?;
    } else if be_options_is_widget(c, widget, BEO_SFX_SLIDER)? {
        let volume = (c.lbu(at(widget, SLIDER_VALUE)) as u32) & 0xf;
        be_options_store_bits(c, 0xf00, volume << 8);
        let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
        let applied = u64::from(((c.lw(OPTIONS_WORD_0) as u32) >> 8) & 0xf);
        call(c, AUDIO_SET_SFX_VOLUME, &[audio, applied])?;
    } else if be_options_is_widget(c, widget, BEO_SPEECH_SLIDER)? {
        let volume = (c.lbu(at(widget, SLIDER_VALUE)) as u32) & 0xf;
        be_options_store_bits(c, 0xf0, volume << 4);
        let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
        let applied = u64::from((c.lbu(OPTIONS_WORD_0) as u32) >> 4);
        call(c, AUDIO_SET_SPEECH_VOLUME, &[audio, applied])?;
    } else if be_options_is_widget(c, widget, BEO_DJ_SPEECH_LIST)? {
        let selected = call(c, UI_LISTBOX_GET_SELECTED_VALUE, &[widget])?;
        be_options_store_bits(c, 1 << 17, u32::from(selected != 0) << 17);
        let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
        let applied = be_options_dj_speech_flag(c);
        call(c, AUDIO_SET_MUSIC_CHANNEL_ENABLED, &[audio, applied])?;
    } else if be_options_is_widget(c, widget, BEO_ARCADE_SFX_LIST)? {
        let selected = call(c, UI_LISTBOX_GET_SELECTED_VALUE, &[widget])?;
        be_options_store_bits(c, 1 << 16, u32::from(selected != 0) << 16);
        let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
        let applied = c.lh(OPTIONS_WORD_0 + 2) & 1;
        call(c, AUDIO_SET_SFX_SUB_CHANNELS_ENABLED, &[audio, applied])?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// `OVScreenInGameError`: the online-error popup of the pause menu (server check, timeout,
// opponent left): a title, an info text, a "continue" and a "cancel" button.

pub const PING_SERVER: u32 = 0x0025_83a8;
pub const AI_FORCE_FINISH_RIDERS: u32 = 0x0012_b340;
pub const QUIT_TO_LOAD_SCREEN: u32 = 0x0023_0488;
pub const UI_MENU_SET_SELECTION: u32 = 0x0039_b960;
pub const IGERR_UPDATE_SERVER_TIMEOUT_TEXT: u32 = 0x001f_b180;
pub const IGERR_UPDATE_OPPONENT_TEXT: u32 = 0x001f_b218;
pub const IGERR_SHOW_CANCEL_GAME: u32 = 0x001f_aff8;
pub const IGERR_SHOW_CONTINUE_BUTTON: u32 = 0x001f_b378;
pub const IGERR_HANDLE_SELECT: u32 = 0x001f_b2b8;
pub const IGERR_HIGHLIGHT_CONTINUE: u32 = 0x001f_b458;
pub const IGERR_HIGHLIGHT_CANCEL: u32 = 0x001f_b588;

/// Names and text ids in `.rodata` (`0x470000 - n`).
pub const IGERR_SCREEN_NAME: u32 = below_470000(0x630); // "265InGameError"
pub const IGERR_SUBTITLE: u32 = below_470000(0x620); // "SubTitle"
pub const IGERR_ONLINE_ERROR_TEXT: u32 = below_470000(0x610); // "kT_OVROnlineError"
pub const IGERR_TEXT_ERROR: u32 = below_470000(0x5f8); // "TextError"
pub const IGERR_EXCESSIVE_DELAY_TEXT: u32 = below_470000(0x5e8);
pub const IGERR_CHEAT_DETECTED_TEXT: u32 = below_470000(0x5c8);
pub const IGERR_CONNECTION_LOST_TEXT: u32 = below_470000(0x5a8);
pub const IGERR_OPPONENT_QUIT_TEXT: u32 = below_470000(0x588);
pub const IGERR_CANCEL_GAME: u32 = below_470000(0x570); // "Text_CancelGame"
pub const IGERR_BUTTON_OK_TEXT: u32 = below_470000(0x560);
pub const IGERR_CANCEL_EVENT_TEXT: u32 = below_470000(0x550);
pub const IGERR_CANCEL_PS2X: u32 = below_470000(0x538);
pub const IGERR_CONTINUE_PS2X: u32 = below_470000(0x528);
pub const IGERR_CANCEL_BUTTON_BACK: u32 = below_470000(0x518);
pub const IGERR_CONTINUE_BUTTON_BACK: u32 = below_470000(0x500);
pub const IGERR_TEXT_INFO: u32 = below_470000(0x4e8); // "TextInfo"
pub const IGERR_CHECKING_SERVER_TEXT: u32 = below_470000(0x4d8);
pub const IGERR_CONTINUE_GAME: u32 = below_470000(0x4b8); // "Text_ContinueGame"
pub const IGERR_TIMED_OUT_TEXT: u32 = below_470000(0x4a0);
pub const IGERR_OPPONENT_DISCONNECTED_TEXT: u32 = below_470000(0x478);
pub const IGERR_CONTINUE_RACING_TEXT: u32 = below_470000(0x450);
/// `"Menu"`: the menu widget with the two buttons.
pub const IGERR_MENU: u32 = 0x004a_2470;

/// `OVScreenInGameError` state fields.
pub mod igerr {
    /// The overlay flags `HandleSelect` rewrites.
    pub const FLAGS: u32 = 0x1c;
    /// The countdown value copied from the clock owner when the server check starts.
    pub const CHECK_STATE: u32 = 0x9c;
    /// Nonzero while the "continue" option is on offer.
    pub const CONTINUE: u32 = 0xa0;
}

/// Fields of a widget this screen sets.
pub mod widget {
    /// The widget's value (`4`: the continue button).
    pub const VALUE: u32 = 0x18;
    pub const FLAGS: u32 = 0x14;
    /// The widget's vtable slot offsets (delta at the offset, function at `+4`).
    pub const SLOT_SHOW: u32 = 0x40;
    pub const SLOT_ENABLE: u32 = 0x48;
}

/// The pause-menu description (`gp - 0x204`) fields the error screen reads.
pub mod pause_desc {
    pub const KIND: u32 = 0x24;
    pub const REASON: u32 = 0x28;
    pub const OPPONENT_QUIT: u32 = 0x8c;
    pub const KICKED: u32 = 0x14;
    pub const CONTINUE_ALLOWED: u32 = 0xa0;
    /// Cleared when a timed-out server check is reported.
    pub const CHECK_FLAG: u32 = 0x9c;
}

/// `OVScreenInGameError_Init(this)`: creates and starts the screen, sets the title and the info
/// text from the pause description (excessive delay, cheating, connection lost, opponent quit),
/// shows or hides the two buttons, and, with a description, pings the server and shows the
/// "checking server" text (otherwise it only shows the cancel button).
pub fn in_game_error_init(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = rd(c, this, STATE_ENGINE);
    let hash = call(c, STR_HASH, &[sx(IGERR_SCREEN_NAME)])?;
    let screen = call(c, UI_CREATE_SCREEN, &[engine, this, hash, 0])?;
    wr(c, this, STATE_SCREEN, screen);
    if screen != 0 {
        call(c, UI_START_THREAD, &[screen, 0, 0])?;
    }
    call(c, OVERLAY_INIT, &[this])?;
    let subtitle = find_widget(c, this, IGERR_SUBTITLE)?;
    if subtitle != 0 {
        set_text_id(c, subtitle, IGERR_ONLINE_ERROR_TEXT)?;
    }
    let info = find_widget(c, this, IGERR_TEXT_ERROR)?;
    if info != 0 {
        vcall(c, info, 8, widget::SLOT_ENABLE, &[1])?;
        let flags = rd(c, info, widget::FLAGS);
        let description = gp_word(c, GP_PAUSE_MENU);
        wr(c, info, widget::FLAGS, flags | 0x80);
        let kind = rd(c, description, pause_desc::KIND);
        if kind != 0 {
            let text = if (1..=3).contains(&kind) {
                IGERR_EXCESSIVE_DELAY_TEXT
            } else {
                IGERR_CHEAT_DETECTED_TEXT
            };
            set_text_id(c, info, text)?;
        } else if rd(c, description, pause_desc::REASON) != 0 {
            wr(c, this, igerr::CONTINUE, 0);
            set_text_id(c, info, IGERR_CONNECTION_LOST_TEXT)?;
        } else if rd(c, description, pause_desc::OPPONENT_QUIT) != 0 {
            set_text_id(c, info, IGERR_OPPONENT_QUIT_TEXT)?;
            wr(c, this, igerr::CONTINUE, 0);
        } else {
            let kicked = rd(c, description, pause_desc::KICKED);
            wr(c, this, igerr::CONTINUE, 0);
            let text = if kicked == 0 {
                IGERR_CONNECTION_LOST_TEXT
            } else {
                IGERR_OPPONENT_QUIT_TEXT
            };
            set_text_id(c, info, text)?;
        }
        let cancel = find_widget(c, this, IGERR_CANCEL_GAME)?;
        let description = gp_word(c, GP_PAUSE_MENU);
        if cancel != 0 {
            let text = if rd(c, description, pause_desc::CONTINUE_ALLOWED) != 0 {
                IGERR_BUTTON_OK_TEXT
            } else {
                IGERR_CANCEL_EVENT_TEXT
            };
            set_text_id(c, cancel, text)?;
            vcall(c, cancel, 8, widget::SLOT_ENABLE, &[0])?;
            wr(c, cancel, widget::VALUE, 0);
        }
        for name in [
            IGERR_CANCEL_PS2X,
            IGERR_CONTINUE_PS2X,
            IGERR_CANCEL_BUTTON_BACK,
            IGERR_CONTINUE_BUTTON_BACK,
        ] {
            let hidden = find_widget(c, this, name)?;
            if hidden != 0 {
                vcall(c, hidden, 8, widget::SLOT_ENABLE, &[0])?;
            }
        }
        call(c, IGERR_SHOW_CONTINUE_BUTTON, &[this, 0])?;
    }
    let description = gp_word(c, GP_PAUSE_MENU);
    if description == 0 {
        return call(c, IGERR_SHOW_CANCEL_GAME, &[this, 1]);
    }
    let comm = gp_word(c, -0xc8);
    let server = rd(c, comm, 4);
    call(c, PING_SERVER, &[description, server, 3])?;
    let clock = gp_word(c, 0x2a74);
    let value = rd(c, clock, 0x18);
    wr(c, this, igerr::CHECK_STATE, value);
    call(c, IGERR_SHOW_CANCEL_GAME, &[this, 0])?;
    let text_info = find_widget(c, this, IGERR_TEXT_INFO)?;
    if text_info == 0 {
        return Ok(text_info);
    }
    set_text_id(c, text_info, IGERR_CHECKING_SERVER_TEXT)
}

/// `OVScreenInGameError_Update(this)`: the overlay update; while a check is running
/// (`+0x9c` set) and a description exists: a timed-out check (no countdown left, no reason)
/// clears the description's flag and shows the timeout text, a missing opponent shows the
/// disconnected text, otherwise the info text is hidden; then the cancel button is shown and the
/// check state cleared. A finished check with an open reason leaves the screen alone.
pub fn in_game_error_update(c: &mut Cpu, this: u64) -> R<u64> {
    // The old body is `jal 0x20e900` with nothing set: a1..a3 and t0..t3 are the caller's whole
    // (audit decision 0020e900 `a3`, FIXED).
    let result = call_keep(c, OVERLAY_UPDATE, &[this])?;
    let description = gp_word(c, GP_PAUSE_MENU);
    if description == 0 {
        return Ok(result);
    }
    if rd(c, this, igerr::CHECK_STATE) == 0 {
        return Ok(0);
    }
    let countdown = rd(c, description, 0x138) as i64;
    let timed_out = !(countdown > 0) && rd(c, description, 0x13c) == 0;
    if timed_out {
        wr(c, description, pause_desc::CHECK_FLAG, 0);
        call(c, IGERR_UPDATE_SERVER_TIMEOUT_TEXT, &[this])?;
    } else {
        if rd(c, description, 0x13c) == 0 {
            return Ok(0);
        }
        let opponent_left = rd(c, description, 0x80) != 0
            && rd(c, description, 0xa0) == 0
            && rd(c, description, 0x24) == 0;
        if opponent_left {
            call(c, IGERR_UPDATE_OPPONENT_TEXT, &[this])?;
        } else {
            let text_info = find_widget(c, this, IGERR_TEXT_INFO)?;
            vcall_lane(c, text_info, 8, widget::SLOT_ENABLE, &[0], Some(2))?;
        }
    }
    let result = call(c, IGERR_SHOW_CANCEL_GAME, &[this, 1])?;
    wr(c, this, igerr::CHECK_STATE, 0);
    Ok(result)
}

/// `OVScreenInGameError_ShowCancelGame(this, shown)`: the cancel text shows or hides (the two
/// widget slots get `shown` and `shown ^ 1`); when shown, the menu's "Menu" item is selected.
pub fn in_game_error_show_cancel_game(c: &mut Cpu, this: u64, shown: u64) -> R<u64> {
    let cancel = find_widget(c, this, IGERR_CANCEL_GAME)?;
    vcall(c, cancel, 8, widget::SLOT_ENABLE, &[shown])?;
    let result = vcall(c, cancel, 8, widget::SLOT_SHOW, &[shown ^ 1])?;
    if shown == 0 {
        return Ok(result);
    }
    let menu = find_widget(c, this, IGERR_MENU)?;
    vcall(c, menu, 8, 0x38, &[1])?;
    call(c, UI_MENU_SET_SELECTION, &[menu, 1])
}

/// `OVScreenInGameError_UpdateServerTimeoutText(this)`: with a screen, the info text shows the
/// "server check timed out" text (when the continue option is on) and the widget's enable slot
/// gets the continue flag. A missing screen leaves 0.
pub fn in_game_error_update_server_timeout_text(c: &mut Cpu, this: u64) -> R<u64> {
    if rd(c, this, STATE_SCREEN) == 0 {
        return Ok(0);
    }
    let text_info = find_widget(c, this, IGERR_TEXT_INFO)?;
    if text_info != 0 && rd(c, this, igerr::CONTINUE) != 0 {
        set_text_id(c, text_info, IGERR_TIMED_OUT_TEXT)?;
    }
    let shown = rd(c, this, igerr::CONTINUE);
    vcall(c, text_info, 8, widget::SLOT_ENABLE, &[shown])
}

/// `OVScreenInGameError_UpdateOpponentDisconnectedText(this)`: as the timeout text, with the
/// "opponent disconnected" text, then the continue button shown.
pub fn in_game_error_update_opponent_disconnected_text(c: &mut Cpu, this: u64) -> R<u64> {
    if rd(c, this, STATE_SCREEN) == 0 {
        return Ok(0);
    }
    let text_info = find_widget(c, this, IGERR_TEXT_INFO)?;
    if text_info != 0 && rd(c, this, igerr::CONTINUE) != 0 {
        set_text_id(c, text_info, IGERR_OPPONENT_DISCONNECTED_TEXT)?;
    }
    let shown = rd(c, this, igerr::CONTINUE);
    vcall(c, text_info, 8, widget::SLOT_ENABLE, &[shown])?;
    call(c, IGERR_SHOW_CONTINUE_BUTTON, &[this, 1])
}

/// `OVScreenInGameError_ShowContinueButton(this, shown)`: the continue button gets its text and
/// state (its enable slot `shown`, its show slot `shown ^ 1`, value 4); when shown is clear the
/// menu item stays, otherwise the menu selection is reset.
pub fn in_game_error_show_continue_button(c: &mut Cpu, this: u64, shown: u64) -> R<u64> {
    let button = find_widget(c, this, IGERR_CONTINUE_GAME)?;
    if button != 0 {
        set_text_id(c, button, IGERR_CONTINUE_RACING_TEXT)?;
        vcall(c, button, 8, widget::SLOT_SHOW, &[shown ^ 1])?;
        vcall(c, button, 8, widget::SLOT_ENABLE, &[shown])?;
        wr(c, button, widget::VALUE, 4);
    }
    let menu = find_widget(c, this, IGERR_MENU)?;
    if menu == 0 || shown == 0 {
        return Ok(menu);
    }
    call(c, UI_MENU_SET_SELECTION, &[menu, 0])
}

/// A button highlight: the button's text widget gets the `highlight` colour (white, or white
/// with the other channels cleared) through its slot at `0x58`, and the two button decorations
/// show or hide with `highlighted`.
fn in_game_error_highlight(c: &mut Cpu, this: u64, highlighted: u64, names: [u32; 3]) -> R<u64> {
    let text = find_widget(c, this, names[0])?;
    let decoration_a = find_widget(c, this, names[1])?;
    let decoration_b = find_widget(c, this, names[2])?;
    let one = 0x3f80_0000u64;
    let colour = if highlighted != 0 {
        [one; 4]
    } else {
        [one, 0, 0, 0]
    };
    lend(c, 0x10, |c, buffer| {
        for (i, &word) in colour.iter().enumerate() {
            c.sw(buffer + 4 * i as u32, word);
        }
        vcall(c, text, 8, 0x58, &[sx(buffer)])
    })?;
    vcall(c, decoration_a, 8, widget::SLOT_ENABLE, &[highlighted])?;
    vcall(c, decoration_b, 8, widget::SLOT_ENABLE, &[highlighted])
}

/// `OVScreenInGameError_HighlightContinue(this, highlighted)`.
pub fn in_game_error_highlight_continue(c: &mut Cpu, this: u64, highlighted: u64) -> R<u64> {
    in_game_error_highlight(
        c,
        this,
        highlighted,
        [
            IGERR_CONTINUE_GAME,
            IGERR_CONTINUE_PS2X,
            IGERR_CONTINUE_BUTTON_BACK,
        ],
    )
}

/// `OVScreenInGameError_HighlightCancel(this, highlighted)`.
pub fn in_game_error_highlight_cancel(c: &mut Cpu, this: u64, highlighted: u64) -> R<u64> {
    in_game_error_highlight(
        c,
        this,
        highlighted,
        [
            IGERR_CANCEL_GAME,
            IGERR_CANCEL_PS2X,
            IGERR_CANCEL_BUTTON_BACK,
        ],
    )
}

/// `OVScreenInGameError_HandleSelect(this, widget)`: closes the engine's top states, sets the
/// overlay flags, then a widget with value 4 ends the race (the riders finish, the pending game
/// mode is popped off the mode stack), any other value quits to the load screen.
pub fn in_game_error_handle_select(c: &mut Cpu, this: u64, selected: u64) -> R<u64> {
    let engine = rd(c, this, STATE_ENGINE);
    // The old body hands its own a2/a3 on to the close call and the lanes that call leaves to the
    // rider call (a1..a3 of `AI_ForceFinishRiders`, audit decision FIXED).
    call_keep(c, UI_CLOSE_TOP_STATES, &[addi(engine, 0x18), 1])?;
    let flags = rd(c, this, igerr::FLAGS);
    wr(
        c,
        this,
        igerr::FLAGS,
        (flags & 0xffff_ffff_ffff_c0ff) | 0x780,
    );
    let value = rd(c, selected, widget::VALUE);
    let app = gp_word(c, GP_APP);
    if value == 4 {
        let game = rd(c, app, 0x84);
        let riders = module_word(c, game, |g| g.ai);
        call_keep(c, AI_FORCE_FINISH_RIDERS, &[riders])?;
        let depth_address = gp_addr(c, -0x69c);
        let depth = sx((c.lw(depth_address) as u32).wrapping_sub(1));
        c.sw(depth_address, depth);
        let stack_entry = addu(sx(MODE_STACK), sx((depth as u32) << 2));
        let index = c.lw(stack_entry as u32);
        let table_entry = addu(sx(MODE_TABLE), sx((index as u32) << 2));
        let mode = c.lw(table_entry as u32);
        let mode_address = gp_addr(c, -0x6a0);
        c.sw(mode_address, mode);
        return Ok(table_entry);
    }
    let game = rd(c, app, 0x84);
    call(c, QUIT_TO_LOAD_SCREEN, &[game, 0])
}

/// A pointer word of the typed `GameModule` at `game`, sign-extended.
fn module_word(c: &mut Cpu, game: u64, f: impl FnOnce(&GameModule) -> u32) -> u64 {
    sx(c.read_object::<GameModule, _>(game as u32, f))
}

/// The game-mode stack (`0x5366e8`, one word per entry; the depth is `gp - 0x69c`) and the table
/// of modes it indexes (`0x4428f0`).
pub const MODE_STACK: u32 = 0x0053_66e8;
pub const MODE_TABLE: u32 = 0x0044_28f0;

/// `OVScreenInGameError_OnWidgetAction(this, widget, event)`: event 5 selects (`HandleSelect`),
/// event 1 (focus) highlights the button whose text the widget carries (`+0x38`: the cancel or
/// the continue text). `None`: a null widget (`v0` is not touched).
pub fn in_game_error_on_widget_action(
    c: &mut Cpu,
    this: u64,
    selected: u64,
    event: u64,
) -> R<Option<u64>> {
    if selected == 0 {
        return Ok(None);
    }
    if event != 1 {
        if event != 5 {
            return Ok(Some(5));
        }
        // a3 is the caller's own (old `a3 = in_a3`; audit decision `HandleSelect` a3, FIXED).
        return Ok(Some(call_keep(
            c,
            IGERR_HANDLE_SELECT,
            &[this, selected, 5],
        )?));
    }
    let tag = rd(c, selected, 0x38);
    let hash = call(c, STR_HASH, &[sx(IGERR_CANCEL_GAME)])?;
    if tag == hash {
        call(c, IGERR_HIGHLIGHT_CANCEL, &[this, 1])?;
        return Ok(Some(call(c, IGERR_HIGHLIGHT_CONTINUE, &[this, 0])?));
    }
    let tag = rd(c, selected, 0x38);
    let hash = call(c, STR_HASH, &[sx(IGERR_CONTINUE_GAME)])?;
    if tag != hash {
        return Ok(Some(hash));
    }
    call(c, IGERR_HIGHLIGHT_CONTINUE, &[this, 1])?;
    Ok(Some(call(c, IGERR_HIGHLIGHT_CANCEL, &[this, 0])?))
}

// ---------------------------------------------------------------------------------------------
// `OVScreenRivalPre`: the rival pre-event overlay (`Init`, the widget notify and action; the
// transition-in that builds the rival and event texts stays legacy).

pub const AUDIO_START_PRE_RACE_MUSIC: u32 = 0x0028_72a8;
/// Names in `.rodata`: the screen ("68rival_pre") and the dark overlay ("OV_darkblue").
pub const RIVAL_PRE_SCREEN_NAME: u32 = below_470000(0xa8);
pub const DARK_BLUE_NAME: u32 = below_470000(0x1c88);

/// `OVScreenRivalPre_Init(this)`: creates and starts the rival-pre screen and the dark overlay
/// screen, runs the overlay initialisation and plays the open sound.
pub fn rival_pre_init(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = rd(c, this, STATE_ENGINE);
    let hash = call(c, STR_HASH, &[sx(RIVAL_PRE_SCREEN_NAME)])?;
    let screen = call(c, UI_CREATE_SCREEN, &[engine, this, hash, 0])?;
    wr(c, this, STATE_SCREEN, screen);
    if screen != 0 {
        call(c, UI_START_THREAD, &[screen, 0, 0])?;
    }
    let engine = rd(c, this, STATE_ENGINE);
    let hash = call(c, STR_HASH, &[sx(DARK_BLUE_NAME)])?;
    let overlay = call(c, UI_CREATE_SCREEN, &[engine, this, hash, 0])?;
    if overlay != 0 {
        call(c, UI_START_THREAD, &[overlay, 0, 0])?;
    }
    call(c, OVERLAY_INIT, &[this])?;
    let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
    call(c, PLAY_FE_SOUND, &[audio, HISCORE_OPEN_SOUND])
}

/// `OVScreenRivalPre_OnWidgetNotify(this, widget, event)`: 0x101 for event 6, else 0.
pub fn rival_pre_on_widget_notify(event: u64) -> u64 {
    if event == 6 { 0x101 } else { 0 }
}

/// `OVScreenRivalPre_OnWidgetAction(this, widget, event)`: event 5 (the button) arms the pending
/// game mode word (`gp - 0x9f4` = 3), flags the game's object at `+0x200`, starts the pre-race
/// music and closes the engine's top states. `None`: a null widget (`v0` is not touched).
pub fn rival_pre_on_widget_action(
    c: &mut Cpu,
    this: u64,
    widget: u64,
    event: u64,
) -> R<Option<u64>> {
    if widget == 0 {
        return Ok(None);
    }
    if event != 5 {
        return Ok(Some(5));
    }
    let app = gp_word(c, GP_APP);
    let pending = gp_addr(c, -0x9f4);
    c.sw(pending, 3);
    let game = rd(c, app, 0x84);
    let object = module_word(c, game, |g| g.current_state);
    wr(c, object, 8, 1);
    // The old body sets `a0 = 1`, `a1 = app` before the instance call and leaves a2/a3 as its
    // caller's; the music call gets whatever lanes that call leaves (`a3` of
    // `SSXAudioSystem_StartPreRaceMusic`, audit decision FIXED).
    let audio = call_keep(c, AUDIO_GET_INSTANCE, &[1, app])?;
    call_keep(c, AUDIO_START_PRE_RACE_MUSIC, &[audio])?;
    let engine = rd(c, this, STATE_ENGINE);
    let result = call(c, UI_CLOSE_TOP_STATES, &[addi(engine, 0x18), 1])?;
    Ok(Some(result))
}

// ---------------------------------------------------------------------------------------------
// `OVScreenRivalPre_TransitionIn`: the rival pre-event texts. Every wide text is an owned Rust
// value (`UStr_FromAscii_2`, `UStr_Sprintf` and the `StrHash`-keyed localisation strings run in
// Rust); the two text setters that stay register-level (`UIText_SetWideString`,
// `UIText_SetUnicodeStringWrap`) are lent the text in scratch below the stack pointer.

const RP_GET_TITLE: u32 = 0x0014_4bf0;
const RP_GET_KIND: u32 = 0x0014_4be0;
const RP_GET_NAME_ID: u32 = 0x0014_5750;
const RP_GET_CHALLENGE_ID: u32 = 0x0014_6e98;
const RP_GET_STRING: u32 = 0x0014_ee58;
const RP_GET_NAME: u32 = 0x0014_eec8;
const RP_CHARACTER_ID: u32 = 0x0014_a080;
const RP_IS_UNLOCKED: u32 = 0x0014_6a70;
const RP_GOAL_BEATEN: u32 = 0x0015_7b08;
const RP_MODE_TEXT: u32 = 0x001f_d190;
const RP_FLOAT_TO_UINT: u32 = 0x0041_39f8;
const RP_FORMAT_MIN_SEC: u32 = 0x0020_a1a8;
const UI_TEXT_SET_WIDE: u32 = 0x003a_0e90;
const UI_TEXT_SET_WIDE_WRAP: u32 = 0x003a_0d00;
/// The `gp` word of the per-tick step (`1/60` as a float, a `.lit4` entry).
const GP_TICK_STEP: i32 = -0x5540;

/// Names (`.rodata`): the line text, the two titles, the two status texts, the two bullets.
const RP_NAME_LINE: u32 = 0x004a_2520;
const RP_NAME_TITLE2: u32 = 0x004a_21b8;
const RP_NAME_TITLE1: u32 = 0x004a_21b0;
const RP_NAME_OBJ1: u32 = 0x004a_2528;
const RP_NAME_OBJ2: u32 = 0x004a_2530;
const RP_NAME_BULLET2: u32 = 0x004a_2538;
const RP_NAME_HEADER: u32 = below_470000(0x30);
/// The ASCII formats `"%s - %s"`, `"%s - Jam"`, `"%s %s"`, `"%s %d"`.
const RP_FORMAT_RACE: u32 = 0x004a_2140;
const RP_FORMAT_JAM: u32 = below_470000(0x1aa8);
const RP_FORMAT_TIME: u32 = 0x004a_2550;
const RP_FORMAT_SCORE: u32 = 0x004a_2558;
/// Localisation keys.
const RP_KEY_RACE: u32 = below_470000(0x1ab8);
const RP_KEY_RIVAL: u32 = below_470000(0x1a10);
const RP_KEY_CHALLENGE_BY: u32 = below_470000(0x98);
const RP_KEY_PEAK_RACE: u32 = below_470000(0x80);
const RP_KEY_PEAK_JAM: u32 = below_470000(0x68);
const RP_KEY_TIME_TO_BEAT: u32 = below_470000(0x16e8);
const RP_KEY_SCORE_TO_BEAT: u32 = below_470000(0x16b0);

/// `UStr_FromAscii_2` into an owned value: each byte of the C string at `at`, sign-extended.
fn wide_from_ascii(c: &mut Cpu, at: u32) -> Vec<u16> {
    let mut units = Vec::new();
    let mut address = at;
    loop {
        let byte = c.lbu(address) as u8;
        if byte == 0 {
            return units;
        }
        units.push(byte as i8 as i16 as u16);
        address = address.wrapping_add(1);
    }
}

/// The wide string a `%s` argument points at (`None`: a null pointer).
fn guest_wide(c: &mut Cpu, pointer: u64) -> Option<Vec<u16>> {
    let mut address = pointer as u32;
    if address == 0 {
        return None;
    }
    let mut units = Vec::new();
    loop {
        let unit = c.lhu(address) as u16;
        if unit == 0 {
            return Some(units);
        }
        units.push(unit);
        address = address.wrapping_add(2);
    }
}

/// `UStr_Sprintf` into an owned value; a format fault halts the machine with a message.
fn wide_format(c: &mut Cpu, format: &[u16], args: &[WArg]) -> Vec<u16> {
    match ustr_sprintf_checked(format, args) {
        Ok(units) => units,
        Err(fault) => {
            let pc = c.pc;
            c.fatal(pc, &format!("UStr_Sprintf: {fault:?}"));
            Vec::new()
        }
    }
}

/// Lends `units` (NUL-terminated) in scratch below the stack pointer to one register-level callee.
fn lend_wide<T>(c: &mut Cpu, units: &[u16], f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    lend(c, (units.len() as u32 + 1) * 2, |c, buffer| {
        for (i, unit) in units.iter().enumerate() {
            c.sh(buffer + 2 * i as u32, u64::from(*unit));
        }
        c.sh(buffer + 2 * units.len() as u32, 0);
        f(c, buffer)
    })
}

/// The localised string for `key` (the application's string manager, slot at `+0x24` of its
/// table, `this = manager + delta`): a guest pointer to wide text.
fn lookup_string(c: &mut Cpu, key: u32) -> R<u64> {
    let app = gp_word(c, GP_APP);
    let manager = rd(c, app, 0x8c);
    let table = rd(c, manager, 4);
    let delta = c.lh(at(table, 0x20));
    let receiver = addu(manager, delta);
    let hash = call(c, STR_HASH, &[sx(key)])?;
    let method = c.lw(at(table, 0x24)) as u32;
    call(c, method, &[receiver, hash])
}

/// Mode 4 and 5 hide the second objective and its bullet when the lock byte is 1 or when the
/// event kind (`0xe`, `0xf`, `0x10`) is not yet owned (`first`, `first + 1`, `first + 2`), then
/// always the header object.
fn rival_pre_hide_objectives(
    c: &mut Cpu,
    this: u64,
    iface0: u64,
    iface1: u64,
    first: u64,
) -> R<()> {
    let mut hide = c.lb(OPTIONS_BYTES + OPTIONS_BYTE_LOCK) == 1;
    if !hide {
        for (step, kind) in [(0u64, 0xe_u64), (1, 0xf), (2, 0x10)] {
            if call(c, RP_GET_KIND, &[iface0])? == kind {
                let character = call(c, RP_CHARACTER_ID, &[0])?;
                if call(c, RP_IS_UNLOCKED, &[iface1, 0, character, first + step])? == 0 {
                    hide = true;
                    break;
                }
            }
        }
    }
    if hide {
        call(c, UI_HIDE_OBJECT, &[this, sx(RP_NAME_OBJ2)])?;
        call(c, UI_HIDE_OBJECT, &[this, sx(RP_NAME_BULLET2)])?;
    }
    call(c, UI_HIDE_OBJECT, &[this, sx(RP_NAME_HEADER)])?;
    Ok(())
}

/// Modes 6..8 and 9..11 pick the unlocked goal text for the last mode of their range, and for the
/// two before it when the goal of that peak is not beaten yet (`last - 1`: kind 2, `last - 2`:
/// kind 1).
fn rival_pre_goal_open(c: &mut Cpu, iface13: u64, mode: u64, last: u64) -> R<bool> {
    if mode == last {
        return Ok(true);
    }
    if mode == last - 1 && call(c, RP_GOAL_BEATEN, &[iface13, 0, 2])? == 0 {
        return Ok(true);
    }
    if mode == last - 2 && call(c, RP_GOAL_BEATEN, &[iface13, 0, 1])? == 0 {
        return Ok(true);
    }
    Ok(false)
}

/// `OVScreenRivalPre_TransitionIn(this, msg)` (0x1fd320): for a non-zero `msg`, fills the rival
/// pre-event overlay from the event type byte (`0x535bc8 + 0x4a`): the rider line, the race title
/// ("race - peak" for mode 4, "race - Jam" for 5, the mode text for 6..11), the rival and
/// challenge lines, the two status texts, and the goal text (modes 6..8: time to beat through
/// `FE_FormatMinSec`; 9..11: score to beat). Answers 0.
pub fn rival_pre_transition_in(c: &mut Cpu, this: u64, msg: u64) -> R<u64> {
    if msg == 0 {
        return Ok(0);
    }
    let mut interfaces = [0u64; 4];
    for (slot, index) in [1u64, 0, 2, 0xd].into_iter().enumerate() {
        let be = call(c, BE_GET, &[])?;
        interfaces[slot] = call(c, BE_INTERFACE, &[be, index])?;
    }
    let [iface1, iface0, iface2, iface13] = interfaces;
    let app = gp_word(c, GP_APP);
    // The game-mode manager (`App + 0xc0`).
    let stats = rd(c, app, 0xc0) as u32;
    let mode = c.lb(OPTIONS_BYTES + 0x4a);
    let signed = mode as i64;

    let line = find_widget(c, this, RP_NAME_LINE)?;
    let challenge = call(c, RP_GET_CHALLENGE_ID, &[iface1, 0])?;
    let text = call(c, RP_GET_STRING, &[iface2, challenge])?;
    call(c, UI_TEXT_SET_STRING, &[line, text])?;

    let title = find_widget(c, this, RP_NAME_TITLE2)?;
    if signed == 4 || signed == 5 {
        let kind = call(c, RP_GET_TITLE, &[iface0])?;
        let race = wide_from_ascii(c, kind as u32);
        let text = if signed == 4 {
            let format = wide_from_ascii(c, RP_FORMAT_RACE);
            let key = lookup_string(c, RP_KEY_RACE)?;
            let key = guest_wide(c, key);
            wide_format(
                c,
                &format,
                &[WArg::Wide(Some(&race)), WArg::Wide(key.as_deref())],
            )
        } else {
            let format = wide_from_ascii(c, RP_FORMAT_JAM);
            wide_format(c, &format, &[WArg::Wide(Some(&race))])
        };
        lend_wide(c, &text, |c, buffer| {
            call(c, UI_TEXT_SET_WIDE, &[title, sx(buffer)])
        })?;
    } else if (6..12).contains(&signed) {
        let text = call(c, RP_MODE_TEXT, &[mode])?;
        call(c, UI_TEXT_SET_WIDE, &[title, text])?;
    }

    let status_a = find_widget(c, this, RP_NAME_OBJ1)?;
    let status_b = find_widget(c, this, RP_NAME_OBJ2)?;
    let heading = find_widget(c, this, RP_NAME_TITLE1)?;
    set_text_id(c, heading, RP_KEY_RIVAL)?;

    let name_id = call(c, RP_GET_NAME_ID, &[iface0])?;
    let name = call(c, RP_GET_NAME, &[iface2, name_id, 0])?;
    let name = wide_from_ascii(c, name as u32);
    let line_key = if (4..6).contains(&signed) {
        RP_KEY_CHALLENGE_BY
    } else if (6..9).contains(&signed) {
        RP_KEY_PEAK_RACE
    } else {
        RP_KEY_PEAK_JAM
    };
    let format = lookup_string(c, line_key)?;
    let text = ustr_sprintf_guest_format(c, format as u32, &[WArg::Wide(Some(&name))]);
    let line = find_widget(c, this, RP_NAME_LINE)?;
    lend_wide(c, &text, |c, buffer| {
        call(c, UI_TEXT_SET_WIDE_WRAP, &[line, sx(buffer)])
    })?;

    match signed {
        4 | 5 => {
            let (key_a, key_b, first) = if signed == 4 {
                (below_470000(0x1c8), below_470000(0x50), 6)
            } else {
                (below_470000(0x20), 0x0047_0000, 9)
            };
            set_text_id(c, status_a, key_a)?;
            set_text_id(c, status_b, key_b)?;
            rival_pre_hide_objectives(c, this, iface0, iface1, first)?;
        }
        6..=8 => {
            let header = find_widget(c, this, RP_NAME_HEADER)?;
            // The time to beat in seconds: the unsigned `uiTimeLimit` converted as the old
            // code did (`cvt.s.w`, halved with the sticky bit when it has the top bit), scaled by
            // the per-tick step, and turned into a count by `fptoui`.
            let ticks = sx(read_game_mode_man(c, stats, |m| m.time_limit));
            if (ticks as i64) < 0 {
                let low = ticks as u32;
                c.f[0] = (low >> 1) | (low & 1);
                c.cvt_s_w(0, 0);
                c.add_s(0, 0, 0);
            } else {
                c.f[0] = ticks as u32;
                c.cvt_s_w(0, 0);
            }
            let step = gp_addr(c, GP_TICK_STEP);
            c.lwc1(12, step);
            c.mul_s(12, 0, 12);
            let seconds = call(c, RP_FLOAT_TO_UINT, &[])?;
            let clock = call(c, RP_FORMAT_MIN_SEC, &[seconds])?;
            let clock = wide_from_ascii(c, clock as u32);
            let key = lookup_string(c, RP_KEY_TIME_TO_BEAT)?;
            let key = guest_wide(c, key);
            let format = wide_from_ascii(c, RP_FORMAT_TIME);
            let text = wide_format(
                c,
                &format,
                &[WArg::Wide(key.as_deref()), WArg::Wide(Some(&clock))],
            );
            lend_wide(c, &text, |c, buffer| {
                call(c, UI_TEXT_SET_WIDE_WRAP, &[header, sx(buffer)])
            })?;
            set_text_id(c, status_a, 0x0047_0000 + 0x18)?;
            let open = rival_pre_goal_open(c, iface13, mode, 8)?;
            let key = if open { 0x30 } else { 0x48 };
            set_text_id(c, status_b, 0x0047_0000 + key)?;
        }
        9..=11 => {
            let score = read_game_mode_man(c, stats, |m| m.point_target);
            let key = lookup_string(c, RP_KEY_SCORE_TO_BEAT)?;
            let key = guest_wide(c, key);
            let format = wide_from_ascii(c, RP_FORMAT_SCORE);
            let text = wide_format(c, &format, &[WArg::Wide(key.as_deref()), WArg::Int(score)]);
            let header = find_widget(c, this, RP_NAME_HEADER)?;
            lend_wide(c, &text, |c, buffer| {
                call(c, UI_TEXT_SET_WIDE_WRAP, &[header, sx(buffer)])
            })?;
            set_text_id(c, status_a, 0x0047_0000 + 0x68)?;
            let open = rival_pre_goal_open(c, iface13, mode, 11)?;
            let key = if open { 0x80 } else { 0x98 };
            set_text_id(c, status_b, 0x0047_0000 + key)?;
        }
        _ => {}
    }
    Ok(0)
}

// ---------------------------------------------------------------------------------------------
// `OVScreenSaveReplay`: the "save replay" screen of the pause overlay (a memory-card state), and
// `Replay_EndPlayback`.

pub const REPLAY_END_SAVE: u32 = 0x0027_0ed8;
pub const REPLAY_BEGIN_PLAYBACK: u32 = 0x0026_f8a0;
pub const MEM_CARD_STATE_SHUTDOWN: u32 = 0x001d_58b8;
pub const MEM_CARD_STATE_ON_CHILD_EVENT: u32 = 0x001d_8700;
pub const UI_CLOSE_TOP_STATE_AND_POPUPS: u32 = 0x0039_f718;
pub const UI_TEXT_SET_STRING: u32 = 0x003a_0c50;
pub const MC_MANAGER_GET: u32 = 0x0022_7f80;
pub const MC_BEGIN_SAVE: u32 = 0x0023_cae8;
pub const MC_SET_MODE: u32 = 0x0023_d570;

/// Names in `.rodata` (`0x470000 + n`, `0x4a0000 + n`).
pub const SR_SCREEN_NAME: u32 = 0x0047_0000 + 0xe0; // "119Save Replay"
pub const SR_PERCENTAGE: u32 = 0x0047_0000 + 0xf0; // "1percentage"
pub const SR_TITLE: u32 = 0x0047_0000 + 0x100; // "title_Save Replay"
pub const SR_TITLE_RECORDS: u32 = 0x0047_0000 + 0x118; // "title_Save Records"
pub const SR_MEMORY_CARD_INFO: u32 = 0x0047_0000 + 0x130; // "Memory card info"
pub const SR_O_DELETE: u32 = 0x0047_0000 + 0x188; // "o_delete"
pub const SR_PS2X: u32 = 0x004a_2090; // "ps2x"
pub const SR_PS2SQ: u32 = 0x004a_20a0; // "ps2sq"
pub const SR_X_SAVE: u32 = 0x004a_2568; // "x_save"
/// The empty string the text widgets are cleared with.
pub const EMPTY_TEXT: u32 = 0x004a_2560;

/// `OVScreenSaveReplay` state fields (after the `MemCardStateBase` part).
pub mod save_replay {
    /// The base's child-event state (5: done).
    pub const CHILD_STATE: u32 = 0x19c;
    /// Nonzero while a save is being handled.
    pub const BUSY: u32 = 0x1a8;
    /// Set once the screen has closed itself.
    pub const DONE: u32 = 0x1ac;
    /// The save mode (4: saving, 6: finished, 2/1/0: cancelled).
    pub const MODE: u32 = 0x1c0;
    pub const VALUE: u32 = 0x1c4;
    /// Nonzero while the replay's save is open (it must be ended on the way out).
    pub const SAVING: u32 = 0x1c8;
    pub const F1DC: u32 = 0x1dc;
    pub const F1E4: u32 = 0x1e4;
    pub const MC_STATE: u32 = 0x214;
    /// The shown flags of the delete and main buttons, and of the action buttons.
    pub const DELETE_SHOWN: u32 = 0x220;
    pub const MAIN_SHOWN: u32 = 0x224;
    pub const ACTIONS_HIDDEN: u32 = 0x22c;
}

/// `MCManager` fields.
pub mod mc_manager {
    pub const VALUE: u32 = 0xf8;
    pub const CARD: u32 = 0x428;
    pub const SLOT: u32 = 0x434;
    pub const VTABLE: u32 = 0x748;
}

/// The game-mode stack (`gp - 0x69c`: its depth) pop: the new top entry selects the current game
/// mode (`gp - 0x6a0`) from the mode table. Leaves the table entry's address (the result register).
fn pop_game_mode(c: &mut Cpu) -> u64 {
    let depth_address = gp_addr(c, -0x69c);
    let depth = sx((c.lw(depth_address) as u32).wrapping_sub(1));
    c.sw(depth_address, depth);
    let stack_entry = addu(sx(MODE_STACK), sx((depth as u32) << 2));
    let index = c.lw(stack_entry as u32);
    let table_entry = addu(sx(MODE_TABLE), sx((index as u32) << 2));
    let mode = c.lw(table_entry as u32);
    let mode_address = gp_addr(c, -0x6a0);
    c.sw(mode_address, mode);
    table_entry
}

/// `OVScreenSaveReplay_Init(this)`: creates and starts the screen, sets its widgets (empty
/// percentage text, the title shown and the records title, the help text and the card info
/// hidden, the four memory-card slot widgets valued 0..3), starts the dark overlay and pushes the
/// pause game mode (value 2).
pub fn save_replay_init(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = rd(c, this, STATE_ENGINE);
    let hash = call(c, STR_HASH, &[sx(SR_SCREEN_NAME)])?;
    let screen = call(c, UI_CREATE_SCREEN, &[engine, this, hash, 0])?;
    wr(c, this, STATE_SCREEN, screen);
    if screen != 0 {
        call(c, UI_START_THREAD, &[screen, 0, 0])?;
        let percentage = find_widget(c, this, SR_PERCENTAGE)?;
        call(c, UI_TEXT_SET_STRING, &[percentage, sx(EMPTY_TEXT)])?;
        let title = find_widget(c, this, SR_TITLE)?;
        vcall(c, title, 8, widget::SLOT_ENABLE, &[1, title])?;
        let records = find_widget(c, this, SR_TITLE_RECORDS)?;
        vcall(c, records, 8, widget::SLOT_ENABLE, &[0, records])?;
        let help = find_widget(c, this, HELPTEXT_01)?;
        vcall(c, help, 8, widget::SLOT_ENABLE, &[0, help])?;
        let info = find_widget(c, this, SR_MEMORY_CARD_INFO)?;
        call(c, UI_TEXT_SET_STRING, &[info, sx(EMPTY_TEXT)])?;
        for slot in 1..=4u32 {
            // `sprintf(text, "%dmemory card", slot)` and its `StrHash`, folded.
            let text = format!("{slot}memory card");
            let hash = sx(crate::ui_boundaries::str_hash_bytes(text.as_bytes()));
            let screen = rd(c, this, STATE_SCREEN);
            let slot_widget = call(c, UI_FIND_OBJECT, &[screen, hash])?;
            c.sw(at(slot_widget, widget::VALUE), u64::from(slot - 1));
        }
    }
    let engine = rd(c, this, STATE_ENGINE);
    let hash = call(c, STR_HASH, &[sx(DARK_BLUE_NAME)])?;
    let overlay = call(c, UI_CREATE_SCREEN, &[engine, this, hash, 0])?;
    if overlay != 0 {
        call(c, UI_START_THREAD, &[overlay, 0, 0])?;
    }
    let depth_address = gp_addr(c, -0x69c);
    let depth = sx((c.lw(depth_address) as u32).wrapping_add(1));
    let mode = c.lw(MODE_TABLE + 8);
    let mode_address = gp_addr(c, -0x6a0);
    c.sw(mode_address, mode);
    let stack_entry = addu(sx(MODE_STACK), sx((depth as u32) << 2));
    c.sw(stack_entry as u32, 2);
    c.sw(depth_address, depth);
    call(c, OVERLAY_INIT, &[this])
}

/// `OVScreenSaveReplay_Shutdown(this)`: ends the replay's save when one is open, pops the game
/// mode, shuts the memory-card base state down and starts the replay playback again.
pub fn save_replay_shutdown(c: &mut Cpu, this: u64) -> R<u64> {
    if rd(c, this, save_replay::SAVING) == 1 {
        let depth = gp_word(c, -0x69c);
        let app = gp_word(c, GP_APP);
        let game = rd(c, app, 0x84);
        let replay = module_word(c, game, |g| g.replay);
        // a2/a3 are the caller's own (old `a2 = in_a2`, `a3 = in_a3`), and the shutdown call
        // below gets the lanes this one leaves (`a3` of `MemCardStateBase_Shutdown`, audit
        // decision FIXED).
        call_keep(c, REPLAY_END_SAVE, &[replay, depth])?;
        wr(c, this, save_replay::SAVING, 0);
    }
    pop_game_mode(c);
    let depth = gp_word(c, -0x69c);
    call_keep(c, MEM_CARD_STATE_SHUTDOWN, &[this, depth, sx(MODE_TABLE)])?;
    let app = gp_word(c, GP_APP);
    let game = rd(c, app, 0x84);
    let replay = module_word(c, game, |g| g.replay);
    call(c, REPLAY_BEGIN_PLAYBACK, &[replay, 0, 0, 0])
}

/// `OVScreenSaveReplay_v33(this)` (`updateDone`): closes the top state and its popups the first
/// time, marks the screen done. Answers 1.
pub fn save_replay_update_done(c: &mut Cpu, this: u64) -> R<u64> {
    if rd(c, this, save_replay::DONE) == 0 {
        let engine = rd(c, this, STATE_ENGINE);
        call(c, UI_CLOSE_TOP_STATE_AND_POPUPS, &[addi(engine, 0x18)])?;
    }
    wr(c, this, save_replay::DONE, 1);
    Ok(1)
}

/// `OVScreenSaveReplay_v37(this, hidden)` (`hideActionButtons`): when the flag changes, the four
/// action widgets (`ps2x`, `x_save`, `o_delete`, `ps2sq`) get `hidden ^ 1` through their enable
/// slot and the flag is stored. Leaves the old flag (unchanged) or the last slot call's answer.
pub fn save_replay_hide_action_buttons(c: &mut Cpu, this: u64, hidden: u64) -> R<u64> {
    let current = rd(c, this, save_replay::ACTIONS_HIDDEN);
    if current == hidden {
        return Ok(current);
    }
    let shown = hidden ^ 1;
    let mut result = 0;
    for name in [SR_PS2X, SR_X_SAVE, SR_O_DELETE, SR_PS2SQ] {
        let button = find_widget(c, this, name)?;
        result = vcall_lane(c, button, 8, widget::SLOT_ENABLE, &[shown], Some(2))?;
    }
    wr(c, this, save_replay::ACTIONS_HIDDEN, hidden);
    Ok(result)
}

/// `OVScreenSaveReplay_v38(this, hidden)` (`hideDeleteButton`): the delete and `ps2sq` widgets
/// get `hidden ^ 1`, which is also stored.
pub fn save_replay_hide_delete_button(c: &mut Cpu, this: u64, hidden: u64) -> R<u64> {
    let shown = hidden ^ 1;
    let delete = find_widget(c, this, SR_O_DELETE)?;
    vcall_lane(c, delete, 8, widget::SLOT_ENABLE, &[shown], Some(2))?;
    let square = find_widget(c, this, SR_PS2SQ)?;
    let result = vcall_lane(c, square, 8, widget::SLOT_ENABLE, &[shown], Some(2))?;
    wr(c, this, save_replay::DELETE_SHOWN, shown);
    Ok(result)
}

/// `OVScreenSaveReplay_v39(this, _, hidden)` (`hideMainButton`): the `x_save` and `ps2x` widgets
/// get `hidden ^ 1`, which is also stored.
pub fn save_replay_hide_main_button(c: &mut Cpu, this: u64, hidden: u64) -> R<u64> {
    let shown = hidden ^ 1;
    let cross = find_widget(c, this, SR_PS2X)?;
    let save = find_widget(c, this, SR_X_SAVE)?;
    vcall_lane(c, save, 8, widget::SLOT_ENABLE, &[shown], Some(2))?;
    wr(c, this, save_replay::MAIN_SHOWN, shown);
    vcall(c, cross, 8, widget::SLOT_ENABLE, &[shown])
}

/// `OVScreenSaveReplay_OnChildEvent(this, child, event)`: when the memory-card base reports
/// event 0x16 with its child state at 5, the replay's save is ended; the base state then handles
/// the event.
pub fn save_replay_on_child_event(c: &mut Cpu, this: u64, child: u64, event: u64) -> R<u64> {
    if event == 0x16 && rd(c, this, save_replay::CHILD_STATE) == 5 {
        let app = gp_word(c, GP_APP);
        let game = rd(c, app, 0x84);
        let replay = module_word(c, game, |g| g.replay);
        // a1..a3 are the caller's own (old `a1 = in_a1`, ...), and the base call below gets the
        // lanes this one leaves (`a3` of `MemCardStateBase_OnChildEvent`, audit decision FIXED).
        call_keep(c, REPLAY_END_SAVE, &[replay])?;
        wr(c, this, save_replay::SAVING, 0);
    }
    call_keep(c, MEM_CARD_STATE_ON_CHILD_EVENT, &[this, child, event])
}

/// `OVScreenSaveReplay_OnWidgetAction(this, widget, event)`: the three save buttons (events 5, 6
/// and 7) drive the memory-card manager through the save modes. `None`: a null widget, or the
/// old body's untouched `v0`; the other results are the register values the old body leaves.
pub fn save_replay_on_widget_action(
    c: &mut Cpu,
    this: u64,
    selected: u64,
    event: u64,
) -> R<Option<u64>> {
    if selected == 0 {
        return Ok(None);
    }
    // The manager lookup sets only `a0` (a1..a3 are the caller's own) and each virtual call of the
    // manager and its card object only `this` and the arguments listed; a2/a3 of the later calls
    // are what the calls before them leave (the virtual calls' a2/a3, audit decisions FIXED).
    let busy = rd(c, this, save_replay::BUSY);
    if busy != 0 {
        return Ok(Some(busy));
    }
    match event {
        6 => {
            let app = gp_word(c, GP_APP);
            let manager = call_keep(c, MC_MANAGER_GET, &[app])?;
            let busy = rd(c, this, save_replay::BUSY);
            if busy == 1 {
                return Ok(Some(busy));
            }
            let mode = rd(c, this, save_replay::MODE);
            if mode == 6 {
                return Ok(Some(busy));
            }
            wr(c, this, save_replay::F1E4, 1);
            if mode == 0 || mode == 1 || mode == 2 {
                vcall_keep(c, manager, mc_manager::VTABLE, 8, &[0, manager])?;
            }
            wr(c, this, save_replay::MODE, 6);
            Ok(Some(6))
        }
        5 => {
            let mode = rd(c, this, save_replay::MODE);
            if mode == 6 {
                return Ok(Some(mode));
            }
            let app = gp_word(c, GP_APP);
            let manager = call_keep(c, MC_MANAGER_GET, &[app])?;
            let state = rd(c, this, save_replay::MC_STATE);
            if state != 3 {
                return Ok(Some(3));
            }
            let value = rd(c, selected, widget::VALUE);
            wr(c, this, save_replay::VALUE, value);
            wr(c, manager, mc_manager::VALUE, value);
            wr(c, this, save_replay::BUSY, 1);
            if rd(c, this, save_replay::SAVING) == 1 {
                let app = gp_word(c, GP_APP);
                let game = rd(c, app, 0x84);
                let replay = module_word(c, game, |g| g.replay);
                call_keep(c, REPLAY_END_SAVE, &[replay])?;
                wr(c, this, save_replay::SAVING, 0);
            }
            let result = call_keep(c, MC_BEGIN_SAVE, &[manager, 0, u64::MAX])?;
            wr(c, this, save_replay::MODE, state);
            wr(c, this, save_replay::BUSY, 1);
            wr(c, this, save_replay::F1DC, 1);
            Ok(Some(result))
        }
        7 => {
            let mode = rd(c, this, save_replay::MODE);
            if mode == 6 {
                return Ok(Some(mode));
            }
            let app = gp_word(c, GP_APP);
            let manager = call_keep(c, MC_MANAGER_GET, &[app])?;
            let slot = rd(c, manager, mc_manager::SLOT);
            let card = rd(c, manager, mc_manager::CARD);
            let accepted = vcall_keep(c, slot, 0, 0x1b0, &[card, slot])?;
            if accepted == 0 {
                return Ok(Some(0));
            }
            let value = rd(c, selected, widget::VALUE);
            wr(c, this, save_replay::VALUE, value);
            wr(c, manager, mc_manager::VALUE, value);
            let mode = rd(c, this, save_replay::MODE);
            if mode != 1 {
                return Ok(Some(value));
            }
            let slot = rd(c, manager, mc_manager::SLOT);
            let chosen = rd(c, this, save_replay::VALUE);
            let confirmed = vcall_keep(c, slot, 0, 0x218, &[chosen, slot])?;
            if confirmed == 0 {
                return Ok(Some(4));
            }
            wr(c, this, save_replay::BUSY, mode);
            wr(c, this, save_replay::MODE, 4);
            call_keep(c, MC_SET_MODE, &[manager, 0])?;
            let result = vcall_keep(c, manager, mc_manager::VTABLE, 8, &[0x18])?;
            Ok(Some(result))
        }
        _ if event < 7 => Ok(Some(5)),
        _ => Ok(Some(7)),
    }
}

// ---------------------------------------------------------------------------------------------
// `OVScreenSaveReplay_v26` (the display-status update).

/// `OVScreenSaveReplay` vtable slots (byte offsets, table at `this + 8`): `v42` (the card state is
/// shown), `v35(state)` and `v43`.
const SRV_STATE_SHOWN: u32 = 0x150;
const SRV_STATE_SET: u32 = 0x118;
const SRV_STATE_REFRESH: u32 = 0x158;
/// The memory-card object's vtable slots (table at `card + 0`).
const CARD_HAS_CARD_ICON: u32 = 0x1a8; // v53
const CARD_SLOT_NAME_TEXT: u32 = 0x70; // v14(slot, text)
const CARD_STATUS_TEXT: u32 = 0x200; // v64(buffer)
const CARD_SLOT_UNUSABLE: u32 = 0x218; // v67(slot)
const CARD_SLOT_DAMAGED: u32 = 0x210; // v66(slot)
const CARD_CAN_SAVE: u32 = 0x1b8; // v55()
const CARD_DEVICE_USABLE: u32 = 0x1b0; // v54(device)
/// `MCManager` fields: the selected device (`+0x428`) and the card object (`+0x434`).
const MC_DEVICE: u32 = 0x428;
const MC_CARD_OBJECT: u32 = 0x434;
/// `MemCardStateBase` pieces the update calls: the "no card" notice and the per-device query
/// `(this, manager, device, flag)` answering -1 when there is nothing to show.
const MC_NO_CARD_NOTICE: u32 = 0x001d_8240;
const MC_DEVICE_QUERY: u32 = 0x001d_97e0;
/// Names: the device text (wrapped), the card status text, the localisation key looked up and
/// discarded, and the two widgets the device queries show or hide.
const SRV_DEVICE_TEXT: u32 = 0x0047_0130;
const SRV_CARD_TEXT: u32 = 0x0047_00f0;
const SRV_LOCALE_KEY: u32 = 0x0047_0158;
const SRV_QUERY_ONE_WIDGET: u32 = 0x0047_0168;
const SRV_QUERY_ZERO_WIDGET: u32 = 0x0047_0178;
/// The state's slot-name text buffer (`this + 0x230`, a wide string the card fills).
const SRV_SLOT_TEXT: u32 = 0x230;
/// The size of the old status text buffer (`unsigned short buf[0x320]`).
const SRV_TEXT_BYTES: u32 = 0x640;

/// A `"%dmemory card"` widget of the slot `number` (1..=4).
fn save_replay_slot_widget(c: &mut Cpu, this: u64, number: u32) -> R<u64> {
    // `sprintf(name, "%dmemory card", number)` and its `StrHash`, folded.
    let name = format!("{number}memory card");
    let hash = sx(crate::ui_boundaries::str_hash_bytes(name.as_bytes()));
    let screen = rd(c, this, STATE_SCREEN);
    call(c, UI_FIND_OBJECT, &[screen, hash])
}

/// `OVScreenSaveReplay_v26(this)` (0x1fdf40): refreshes the memory-card display of the save
/// screen. When the card state is shown (`v42`): the "no card" notice or the card state 3 is
/// requested first, then the device text (`GetCardErrorText`, an owned text lent to the wrapped
/// text widget), the card's status text (the card fills a lent buffer the status widget reads),
/// and, for each of the four slot widgets, the slot name and the enabled/selected look the card's
/// predicates give (the first usable slot is the selected one); then the two device query
/// widgets are shown or hidden. A card state other than 3 greys all four slot widgets out.
pub fn save_replay_v26(c: &mut Cpu, this: u64) -> R<()> {
    let app = gp_word(c, GP_APP);
    let manager = call_keep(c, MC_MANAGER_GET, &[app])?;
    if vcall_keep(c, this, STATE_VTABLE, SRV_STATE_SHOWN, &[])? != 0 {
        let card = rd(c, manager, MC_CARD_OBJECT);
        if vcall_keep(c, card, 0, CARD_HAS_CARD_ICON, &[card])? == 0 {
            call_keep(c, MC_NO_CARD_NOTICE, &[])?;
        } else if rd(c, this, save_replay::MC_STATE) != 3 {
            vcall_keep(c, this, STATE_VTABLE, SRV_STATE_SET, &[3])?;
        }
    }
    if vcall_keep(c, this, STATE_VTABLE, SRV_STATE_SHOWN, &[])? != 0 {
        let mut selected = false;
        vcall_keep(c, this, STATE_VTABLE, SRV_STATE_REFRESH, &[])?;
        let device = rd(c, manager, MC_DEVICE);
        let text = ssx3_game_movie::movieplayer::get_card_error_text_value(
            c,
            manager as u32,
            device as u32,
        )?
        .unwrap_or_default();
        let device_text = find_widget(c, this, SRV_DEVICE_TEXT)?;
        lend_wide(c, &text, |c, buffer| {
            call_keep(c, UI_TEXT_SET_WIDE_WRAP, &[device_text, sx(buffer)])
        })?;
        let card_text = find_widget(c, this, SRV_CARD_TEXT)?;
        let card = rd(c, manager, MC_CARD_OBJECT);
        // The card object fills the status text through its virtual slot (a real boundary): the
        // lent buffer is the old frame's.
        lend(c, SRV_TEXT_BYTES, |c, buffer| {
            vcall(c, card, 0, CARD_STATUS_TEXT, &[sx(buffer), card])?;
            call_keep(c, UI_TEXT_SET_WIDE, &[card_text, sx(buffer)])
        })?;
        vcall_keep(c, card_text, 8, WIDGET_SET_VISIBLE, &[0])?;
        lookup_string(c, SRV_LOCALE_KEY)?;
        for slot in 0..4u32 {
            let widget = save_replay_slot_widget(c, this, slot + 1)?;
            let card = rd(c, manager, MC_CARD_OBJECT);
            let name_text = addi(this, SRV_SLOT_TEXT as i32);
            let index = u64::from(slot);
            vcall(c, card, 0, CARD_SLOT_NAME_TEXT, &[index, name_text, card])?;
            call_keep(c, UI_TEXT_SET_WIDE, &[widget, name_text])?;
            let card = rd(c, manager, MC_CARD_OBJECT);
            let mut usable = false;
            if vcall_keep(c, card, 0, CARD_SLOT_UNUSABLE, &[index, card])? == 0 {
                let card = rd(c, manager, MC_CARD_OBJECT);
                if vcall_keep(c, card, 0, CARD_SLOT_DAMAGED, &[index, card])? == 0 {
                    let card = rd(c, manager, MC_CARD_OBJECT);
                    usable = vcall_keep(c, card, 0, CARD_CAN_SAVE, &[card])? != 0;
                }
            }
            if usable {
                if selected {
                    vcall_keep(c, widget, 8, WIDGET_SET_STATE_V25, &[1])?;
                    vcall_keep(c, widget, 8, WIDGET_SET_STATIC, &[1])?;
                } else {
                    selected = true;
                    vcall_keep(c, widget, 8, WIDGET_SET_STATE_V25, &[0])?;
                    vcall_keep(c, widget, 8, WIDGET_SET_STATIC, &[0])?;
                }
                continue;
            }
            let card = rd(c, manager, MC_CARD_OBJECT);
            let device = rd(c, manager, MC_DEVICE);
            if vcall_keep(c, card, 0, CARD_DEVICE_USABLE, &[device, card])? != 0 {
                let card = rd(c, manager, MC_CARD_OBJECT);
                if vcall_keep(c, card, 0, CARD_SLOT_DAMAGED, &[index, card])? != 0 {
                    vcall_keep(c, widget, 8, WIDGET_SET_STATIC, &[1])?;
                    vcall_keep(c, widget, 8, WIDGET_SET_STATE_V25, &[1])?;
                } else {
                    vcall_keep(c, widget, 8, WIDGET_SET_STATIC, &[0])?;
                    vcall_keep(c, widget, 8, WIDGET_SET_STATE_V25, &[0])?;
                }
            } else {
                vcall_keep(c, widget, 8, WIDGET_SET_STATE_V25, &[1])?;
                vcall_keep(c, widget, 8, WIDGET_SET_STATIC, &[1])?;
            }
        }
        for (flag, name) in [(1, SRV_QUERY_ONE_WIDGET), (0, SRV_QUERY_ZERO_WIDGET)] {
            let device = rd(c, manager, MC_DEVICE);
            let answer = call(c, MC_DEVICE_QUERY, &[this, manager, device, flag])?;
            let widget = find_widget(c, this, name)?;
            let shown = u64::from(answer != u64::MAX);
            vcall_lane(c, widget, 8, WIDGET_SET_VISIBLE, &[shown], Some(2))?;
        }
    }
    if rd(c, this, save_replay::MC_STATE) != 3 {
        for number in 1..5u32 {
            let widget = save_replay_slot_widget(c, this, number)?;
            vcall_keep(c, widget, 8, WIDGET_SET_STATE_V25, &[0])?;
            vcall_keep(c, widget, 8, WIDGET_SET_STATIC, &[1])?;
        }
    }
    Ok(())
}
pub fn save_replay_v26_a(c: &mut Cpu) {
    adapt(c, save_replay_v26_a_entry)
}

fn save_replay_v26_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    save_replay_v26(c, this)?;
    Ok(Out::VOID)
}

// ---------------------------------------------------------------------------------------------
// `Replay_EndPlayback`.

pub const REPLAY_CANCEL_INSTANT_REPLAY: u32 = 0x0027_0628;
pub const REPLAY_RESTORE_RESUME_SNAPSHOT: u32 = 0x0026_f850;
pub const REPLAY_RESTORE_INSTANT_REPLAY_CAMERAS: u32 = 0x0026_ef80;
pub const REPLAY_RESTORE_GAME_CAMERAS: u32 = 0x0026_eea0;
pub const REPLAY_SET_STATE: u32 = 0x0026_f4a0;
pub const AUDIO_ON_REPLAY_END: u32 = 0x0028_f2c0;

/// `Replay` object fields.
#[cfg(test)]
pub mod replay {
    /// The state (14 and 15: the playback is already over).
    pub const STATE: u32 = 0x0;
    pub const LOADED: u32 = 0x608;
    pub const END_REPLAY: u32 = 0x60c;
    pub const AUTO_REPLAY: u32 = 0x61c;
    pub const INSTANT_REPLAY: u32 = 0x620;
}

/// `Replay_EndPlayback(this)`: for a replay that is not already over, cancels an instant replay,
/// tells the audio system when no instant replay was running, clears the instant-replay words
/// and, when nothing to restore is pending, restores the resume snapshot and the cameras and sets
/// the state (13 when the flag at `+0x60c` is set, else 0). Leaves 0 (already over), the
/// pending restore word or the state call's answer in the result register.
pub fn replay_end_playback(c: &mut Cpu, this: u64) -> R<u64> {
    let replay = this as u32;
    let state = sx(replay_state(c, replay).wrapping_sub(0xe));
    if state < 2 {
        return Ok(0);
    }
    // Every call below sets only `a0` (and the state call `a1`): a1..a3 are the caller's own for
    // the first call and whatever the previous callee leaves for the rest (audit decisions
    // `Replay_RestoreGameCameras`, `Replay_RestoreResumeSnapshot`, `SSXAudioSystem_OnReplayEnd`
    // `a3`, FIXED).
    call_keep(c, REPLAY_CANCEL_INSTANT_REPLAY, &[this])?;
    if read_replay(c, replay, |r| r.auto_replay == 0 && r.instant_replay == 0) {
        let audio = call_keep(c, AUDIO_GET_INSTANCE, &[])?;
        call_keep(c, AUDIO_ON_REPLAY_END, &[audio])?;
    }
    let pending = with_replay(c, replay, |r| {
        r.auto_replay = 0;
        r.instant_replay = 0;
        r.start_instant_replay = 0;
        sx(r.loaded)
    });
    if pending != 0 {
        return Ok(pending);
    }
    call_keep(c, REPLAY_RESTORE_RESUME_SNAPSHOT, &[this])?;
    if read_replay(c, replay, |r| r.instant_replay) == 0 {
        call_keep(c, REPLAY_RESTORE_GAME_CAMERAS, &[this])?;
    } else {
        call_keep(c, REPLAY_RESTORE_INSTANT_REPLAY_CAMERAS, &[this])?;
    }
    if read_replay(c, replay, |r| r.end_replay) == 0 {
        call(c, REPLAY_SET_STATE, &[this, 0])
    } else {
        call(c, REPLAY_SET_STATE, &[this, 0xd])
    }
}

// ---------------------------------------------------------------------------------------------
// `cFEStateOptionsSound`: the sound options page. The option bits live in the game-wide options
// word at `0x535610` (music volume in bits 0..3, sfx volume 8..11, speech volume 4..7, speaker
// mode 12..13, sfx sub-channels bit 16, music channel bit 17, ...); every change is applied to
// the audio system straight away. (`RefreshControls` stays legacy: see the report.)

pub const OPTIONS_SOUND_REFRESH_CONTROLS: u32 = 0x0018_b380;
pub const OPTIONS_SOUND_SET_SPEAKER_MODE: u32 = 0x0018_bef8;
pub const BE_OPTION_SET_SOUND_DEFAULTS: u32 = 0x0014_f458;
pub const AUDIO_SET_MUSIC_VOLUME: u32 = 0x0028_7410;
pub const AUDIO_SET_SFX_VOLUME: u32 = 0x0028_7488;
pub const AUDIO_SET_SPEECH_VOLUME: u32 = 0x0028_7520;
pub const AUDIO_SET_MUSIC_CHANNEL_ENABLED: u32 = 0x0028_7558;
pub const AUDIO_SET_SFX_SUB_CHANNELS_ENABLED: u32 = 0x0028_75d0;
pub const AUDIO_GET_MUSIC_VOLUME_LEVEL: u32 = 0x0028_7670;
pub const AUDIO_GET_SFX_VOLUME_LEVEL: u32 = 0x0028_76a0;
pub const AUDIO_GET_SPEECH_VOLUME_LEVEL: u32 = 0x0028_76d0;
pub const AUDIO_UNLOAD_FRONT_END: u32 = 0x0028_6200;
pub const AUDIO_DESTROY: u32 = 0x0028_4c28;
pub const AUDIO_CREATE: u32 = 0x0028_4bb0;
pub const AUDIO_LOAD_FRONT_END: u32 = 0x0028_5fb0;
pub const UI_LISTBOX_GET_SELECTED_VALUE: u32 = 0x0039_a738;
pub const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
pub const UI_STATE_CTOR_2: u32 = 0x0039_e318;
pub const UI_PUSH_POPUP: u32 = 0x0039_f290;

/// The first word of `cBEOptionInterface::mOption` (the packed sound options).
pub const OPTIONS_WORD_0: u32 = 0x0053_5610;
/// Names in `.rodata`: the screen, the reset popup's class name and its tag hash source.
pub const OPTIONS_SOUND_SCREEN_NAME: u32 = 0x0045_dfc0; // "141advsettings"
pub const OPTIONS_SOUND_ON_GROUP: u32 = 0x004a_1580; // "ongroup"
pub const OPTIONS_SOUND_FE_GROUP: u32 = 0x004a_1588; // "fegroup"
pub const OPTIONS_SOUND_GROUP_7: u32 = 0x004a_1528; // "7"
pub const OPTIONS_SOUND_RESET_TAG: u32 = 0x0045_dd20; // "111resetopts"
pub const OPTIONS_SOUND_RESET_POPUP_NAME: u32 = 0x0045_dd68; // "cFEPopupOptionReset"
pub const OPTIONS_SOUND_RESET_POPUP_VTABLE: u32 = below_470000(0x4c30);
/// Widget tags (`.sdata` names) of the page's controls.
pub const TAG_SPEAKER: u32 = 0x004a_1568; // "1lb"
pub const TAG_MUSIC_VOLUME: u32 = 0x004a_1590; // "2sl"
pub const TAG_SFX_VOLUME: u32 = 0x004a_1598; // "3sl"
pub const TAG_SPEECH_VOLUME: u32 = 0x004a_15a0; // "4sl"
pub const TAG_MUSIC_CHANNEL: u32 = 0x004a_15a8; // "5lb"
pub const TAG_SFX_SUB_CHANNELS: u32 = 0x004a_15b0; // "6lb"
pub const TAG_BOOLEAN: u32 = 0x004a_15b8; // "7lb"
/// `gp - 0x1c1c`: set when an option changed (the page has unsaved changes).
pub const GP_OPTIONS_CHANGED: i32 = -0x1c1c;
/// `gp - 0x1680`: set when the advanced options are shown.
pub const GP_ADVANCED: i32 = -0x1680;
/// A slider widget's current value byte.
pub const SLIDER_VALUE: u32 = 0x74;
/// A widget's tag (the hash of its name).
pub const WIDGET_TAG: u32 = 0x38;

/// Applies the five audio settings the options word holds to the audio system: each setter gets
/// a fresh `SSXAudioSystem_GetInstance()` and a fresh read of the word (the old body copied the
/// whole options struct before each call).
fn options_sound_apply(c: &mut Cpu) -> R<()> {
    let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
    let word = c.lw(OPTIONS_WORD_0) as u32;
    call(c, AUDIO_SET_MUSIC_VOLUME, &[audio, u64::from(word & 0xf)])?;
    let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
    let word = c.lw(OPTIONS_WORD_0) as u32;
    call(
        c,
        AUDIO_SET_SFX_VOLUME,
        &[audio, u64::from((word >> 8) & 0xf)],
    )?;
    let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
    let byte = c.lbu(OPTIONS_WORD_0) as u32;
    call(c, AUDIO_SET_SPEECH_VOLUME, &[audio, u64::from(byte >> 4)])?;
    let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
    let word = c.lw(OPTIONS_WORD_0) as u32;
    call(
        c,
        AUDIO_SET_MUSIC_CHANNEL_ENABLED,
        &[audio, u64::from((word >> 17) & 1)],
    )?;
    let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
    let half = c.lh(OPTIONS_WORD_0 + 2);
    call(c, AUDIO_SET_SFX_SUB_CHANNELS_ENABLED, &[audio, half & 1])?;
    Ok(())
}

/// `UIListBox_Clear` and `UIListBox_AddEntryByStringID(list, hash, index)`; `UI_StateGetSoundMode`.
const UI_LIST_CLEAR: u32 = 0x0039_a670;
const UI_LIST_ADD_ENTRY: u32 = 0x0039_a568;
const AUDIO_GET_SOUND_MODE: u32 = 0x0028_9dc0;
/// The text ids of the speaker modes and of the off/on choices.
const SPEAKER_MODE_TEXTS: [u32; 4] = [0x0045_dfd0, 0x0045_dfe8, 0x0045_e000, 0x0045_e018];
const OFF_ON_TEXTS: [u32; 2] = [0x0045_df40, 0x0045_e028];

/// The game's speaker mode DTS (list value, card value and `SetSpeakerMode` argument alike).
const SPEAKER_DTS: u64 = 3;

/// A speaker list entry the host adds after the game's four (Stereo, Surround, Mono, DTS: values
/// 0..3, all four the memory card's two bits can hold): its list value, its text id, the game's
/// mode it plays as (kept on the card and given to `SetSpeakerMode`) and how the host plays that
/// mode (kept in the host settings, `ssx3_core::speakers`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostSpeakerEntry {
    pub value: u64,
    pub text: u32,
    pub card_mode: u64,
    pub surround: Surround,
}

/// The host's speaker entries.
pub const HOST_SPEAKER_ENTRIES: [HostSpeakerEntry; 3] = [
    HostSpeakerEntry {
        value: 4,
        text: host_text::SPEAKER_51,
        card_mode: SPEAKER_DTS,
        surround: Surround::FivePointOne,
    },
    HostSpeakerEntry {
        value: 5,
        text: host_text::SPEAKER_HEADPHONES,
        card_mode: SPEAKER_DTS,
        surround: Surround::Headphones,
    },
    HostSpeakerEntry {
        value: 6,
        text: host_text::SPEAKER_NATIVE,
        card_mode: SPEAKER_DTS,
        surround: Surround::Native,
    },
];

/// The host's speaker entries the list offers: all of them when the front end can keep the
/// choice (`ssx3_core::config::has_writer`; a choice it cannot keep would be lost at once, as
/// `ssx3_core::speakers::surround` reads it back), none otherwise (tests and tools: the list is
/// the game's own).
fn host_speaker_entries() -> &'static [HostSpeakerEntry] {
    if ssx3_core::config::has_writer() {
        &HOST_SPEAKER_ENTRIES
    } else {
        &[]
    }
}

/// What choosing the speaker list's `value` means: the game's mode (kept on the card, given to
/// `SetSpeakerMode`) and the host's way to play it. The game's own values, and any value no
/// entry holds, are the game's mode as they are (the old body's behaviour) and [`Surround::Quad`].
pub fn speaker_choice(entries: &[HostSpeakerEntry], value: u64) -> (u64, Surround) {
    match entries.iter().find(|e| e.value == value) {
        Some(e) => (e.card_mode, e.surround),
        None => (value, Surround::Quad),
    }
}

/// The speaker list entry to select for the game's `mode` while the host plays it as `surround`:
/// the host's entry for that pair, else the game's own entry (`mode`).
pub fn speaker_entry(entries: &[HostSpeakerEntry], mode: u64, surround: Surround) -> u64 {
    entries
        .iter()
        .find(|e| e.card_mode == mode && e.surround == surround)
        .map_or(mode, |e| e.value)
}

/// Empties a list box and adds one entry per text id (the entry's value is its position).
fn options_sound_fill_list(c: &mut Cpu, list: u64, texts: &[u32]) -> R<()> {
    call(c, UI_LIST_CLEAR, &[list])?;
    for (index, &text) in texts.iter().enumerate() {
        let hash = call(c, STR_HASH, &[sx(text)])?;
        call(c, UI_LIST_ADD_ENTRY, &[list, hash, index as u64])?;
    }
    Ok(())
}

/// Fills the speaker list: the game's four modes, then `entries` (their text ids are hashes
/// already, the locale serves their labels).
fn options_sound_speaker_list(c: &mut Cpu, list: u64, entries: &[HostSpeakerEntry]) -> R<()> {
    options_sound_fill_list(c, list, &SPEAKER_MODE_TEXTS)?;
    for entry in entries {
        call(c, UI_LIST_ADD_ENTRY, &[list, sx(entry.text), entry.value])?;
    }
    Ok(())
}

/// Selects the entry holding `key`; nothing changes when no entry does.
fn options_sound_select(c: &mut Cpu, list: u64, key: u64) {
    if let Some(index) = crate::festates_4::list_box_find_value(c, list, key) {
        crate::festates_4::list_box_set_selection(c, list, u64::from(index));
    }
}

/// A volume slider: its range (12) and its current value from the saved options word, then the
/// audio system is told the same value (the word is read again for the call, as the old body
/// copied the options struct again).
fn options_sound_slider(
    c: &mut Cpu,
    this: u64,
    tag: u32,
    setter: u32,
    value: fn(&mut Cpu) -> u64,
) -> R<()> {
    let slider = find_widget(c, this, tag)?;
    if slider == 0 {
        return Ok(());
    }
    wr(c, slider, 0x78, 12);
    let shown = value(c);
    wr(c, slider, SLIDER_VALUE, shown);
    let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
    let applied = value(c);
    call(c, setter, &[audio, applied]).map(|_| ())
}

/// `cFEStateOptionsSound_RefreshControls(this)` (0x18b380): fills the sound options page from the
/// saved options word at `0x535610`: the speaker mode list (selecting the audio system's
/// current mode), the music, sfx and speech sliders, the music channel and sfx sub-channel
/// off/on lists (selecting the saved flag and applying it) and, when the advanced flag is 1, the
/// last off/on list (bit 18). A list that has no entry holding the key keeps its selection. The
/// old body copied the 0x288-byte options struct onto its stack for each read; the word is read
/// in place here. Leaves `v0` alone.
///
/// The speaker list also gets the host's entries ([`host_speaker_entries`]) after the game's
/// four, and the host's entry is selected when the mode is the one it plays as and the host
/// settings choose its way to play it.
pub fn options_sound_refresh_controls(c: &mut Cpu, this: u64) -> R<()> {
    let library = call(c, BE_GET, &[])?;
    call(c, BE_INTERFACE, &[library, 4])?;
    let speaker = find_widget(c, this, TAG_SPEAKER)?;
    if speaker != 0 {
        let entries = host_speaker_entries();
        options_sound_speaker_list(c, speaker, entries)?;
        let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
        let mode = call(c, AUDIO_GET_SOUND_MODE, &[audio])?;
        let current = if entries.is_empty() {
            Surround::Quad
        } else {
            surround()
        };
        options_sound_select(c, speaker, speaker_entry(entries, mode, current));
    }
    options_sound_slider(c, this, TAG_MUSIC_VOLUME, AUDIO_SET_MUSIC_VOLUME, |c| {
        u64::from((c.lw(OPTIONS_WORD_0) as u32) & 0xf)
    })?;
    options_sound_slider(c, this, TAG_SFX_VOLUME, AUDIO_SET_SFX_VOLUME, |c| {
        u64::from(((c.lw(OPTIONS_WORD_0) as u32) >> 8) & 0xf)
    })?;
    options_sound_slider(c, this, TAG_SPEECH_VOLUME, AUDIO_SET_SPEECH_VOLUME, |c| {
        u64::from((c.lbu(OPTIONS_WORD_0) as u32) >> 4)
    })?;
    let list = find_widget(c, this, TAG_MUSIC_CHANNEL)?;
    if list != 0 {
        options_sound_fill_list(c, list, &OFF_ON_TEXTS)?;
        let flag = u64::from(((c.lw(OPTIONS_WORD_0) as u32) >> 17) & 1);
        options_sound_select(c, list, flag);
        let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
        let flag = u64::from(((c.lw(OPTIONS_WORD_0) as u32) >> 17) & 1);
        call(c, AUDIO_SET_MUSIC_CHANNEL_ENABLED, &[audio, flag])?;
    }
    let list = find_widget(c, this, TAG_SFX_SUB_CHANNELS)?;
    if list != 0 {
        options_sound_fill_list(c, list, &OFF_ON_TEXTS)?;
        let flag = c.lhu(OPTIONS_WORD_0 + 2) & 1;
        options_sound_select(c, list, flag);
        let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
        let flag = c.lh(OPTIONS_WORD_0 + 2) & 1;
        call(c, AUDIO_SET_SFX_SUB_CHANNELS_ENABLED, &[audio, flag])?;
    }
    if gp_word(c, GP_ADVANCED) == 1 {
        let list = find_widget(c, this, TAG_BOOLEAN)?;
        if list != 0 {
            options_sound_fill_list(c, list, &OFF_ON_TEXTS)?;
            let flag = u64::from(((c.lw(OPTIONS_WORD_0) as u32) >> 18) & 1);
            options_sound_select(c, list, flag);
        }
    }
    Ok(())
}
pub fn options_sound_refresh_controls_a(c: &mut Cpu) {
    adapt(c, options_sound_refresh_controls_a_entry)
}

fn options_sound_refresh_controls_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    options_sound_refresh_controls(c, this)?;
    Ok(Out::VOID)
}

/// `cFEStateOptionsSound_Init(this)`: creates and starts the page's screen, fills its controls
/// (`RefreshControls`), and shows the group the advanced flag selects (`ongroup` or `fegroup`)
/// and the two states of the `7` group.
pub fn options_sound_init(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = rd(c, this, STATE_ENGINE);
    let hash = call(c, STR_HASH, &[sx(OPTIONS_SOUND_SCREEN_NAME)])?;
    let screen = call(c, UI_CREATE_SCREEN, &[engine, this, hash, 0])?;
    wr(c, this, STATE_SCREEN, screen);
    if screen != 0 {
        call(c, UI_START_THREAD, &[screen, 0, 0])?;
    }
    call(c, OPTIONS_SOUND_REFRESH_CONTROLS, &[this])?;
    let advanced = u64::from(gp_word(c, GP_ADVANCED) == 1);
    let on_group = find_widget(c, this, OPTIONS_SOUND_ON_GROUP)?;
    if on_group != 0 {
        vcall(c, on_group, 8, widget::SLOT_ENABLE, &[advanced, on_group])?;
    }
    let fe_group = find_widget(c, this, OPTIONS_SOUND_FE_GROUP)?;
    if fe_group != 0 {
        vcall(
            c,
            fe_group,
            8,
            widget::SLOT_ENABLE,
            &[advanced ^ 1, fe_group],
        )?;
    }
    let group = find_widget(c, this, OPTIONS_SOUND_GROUP_7)?;
    if group == 0 {
        return Ok(group);
    }
    vcall(c, group, 8, widget::SLOT_ENABLE, &[advanced])?;
    vcall(c, group, 8, widget::SLOT_SHOW, &[advanced ^ 1])
}

/// `cFEStateOptionsSound_SetSpeakerMode(_, mode)`: tells the audio system's output device the new
/// speaker mode (0 stereo, 1 surround, 2 mono, 3 DTS map to the device's 1, 2, 0, 3; anything
/// else 1); when it accepts (answers 1) the audio system is rebuilt around it: the three volume
/// levels are read, the front-end audio unloaded, the system destroyed and created again with the
/// mode, the volumes and the channel settings restored, the front end audio loaded again and the
/// output device told the saved flag. Leaves the last call's answer in the result register.
pub fn options_sound_set_speaker_mode(c: &mut Cpu, mode: u64) -> R<u64> {
    // Every call sets only the lanes listed: the first call nothing (a0..a3 are the caller's own),
    // the others what the old body sets and nothing of a1..a3 else, so the lanes the callees
    // leave reach the next call as before (audit decisions `SSXAudioSystem_UnloadFrontEndAudio`
    // a3 and the two virtual calls' a3, FIXED).
    let device_mode: u64 = match mode {
        1 => 2,
        0 => 1,
        2 => 0,
        3 => 3,
        _ => 1,
    };
    let audio = call_keep(c, AUDIO_GET_INSTANCE, &[])?;
    let state = rd(c, audio, 0x118);
    let device = rd(c, state, 0);
    let output = rd(c, device, 0x1d8);
    let accepted = vcall_keep(c, output, 4, 0x10, &[device_mode, output])?;
    if accepted != 1 {
        return Ok(accepted);
    }
    let audio = call_keep(c, AUDIO_GET_INSTANCE, &[])?;
    let music = call_keep(c, AUDIO_GET_MUSIC_VOLUME_LEVEL, &[audio])?;
    let music = FpuF32::from_i32(music as i32);
    let audio = call_keep(c, AUDIO_GET_INSTANCE, &[])?;
    let sfx = call_keep(c, AUDIO_GET_SFX_VOLUME_LEVEL, &[audio])?;
    let sfx = FpuF32::from_i32(sfx as i32);
    let audio = call_keep(c, AUDIO_GET_INSTANCE, &[])?;
    let speech = call_keep(c, AUDIO_GET_SPEECH_VOLUME_LEVEL, &[audio])?;
    let speech = FpuF32::from_i32(speech as i32);
    let audio = call_keep(c, AUDIO_GET_INSTANCE, &[])?;
    let music_channel = audio_word(c, audio, |a| a.dj_speech);
    let audio = call_keep(c, AUDIO_GET_INSTANCE, &[])?;
    let sub_channels = audio_word(c, audio, |a| a.arcade_sfx);
    let audio = call_keep(c, AUDIO_GET_INSTANCE, &[])?;
    let flag = audio_word(c, audio, |a| a.music_state);
    let audio = call_keep(c, AUDIO_GET_INSTANCE, &[])?;
    call_keep(c, AUDIO_UNLOAD_FRONT_END, &[audio])?;
    call_keep(c, AUDIO_DESTROY, &[])?;
    call_keep(c, AUDIO_CREATE, &[device_mode])?;
    let audio = call_keep(c, AUDIO_GET_INSTANCE, &[])?;
    call_keep(
        c,
        AUDIO_SET_MUSIC_VOLUME,
        &[audio, sx(music.to_i32() as u32)],
    )?;
    let audio = call_keep(c, AUDIO_GET_INSTANCE, &[])?;
    call_keep(c, AUDIO_SET_SFX_VOLUME, &[audio, sx(sfx.to_i32() as u32)])?;
    let audio = call_keep(c, AUDIO_GET_INSTANCE, &[])?;
    call_keep(
        c,
        AUDIO_SET_SPEECH_VOLUME,
        &[audio, sx(speech.to_i32() as u32)],
    )?;
    let audio = call_keep(c, AUDIO_GET_INSTANCE, &[])?;
    call_keep(c, AUDIO_SET_MUSIC_CHANNEL_ENABLED, &[audio, music_channel])?;
    let audio = call_keep(c, AUDIO_GET_INSTANCE, &[])?;
    call_keep(
        c,
        AUDIO_SET_SFX_SUB_CHANNELS_ENABLED,
        &[audio, sub_channels],
    )?;
    let audio = call_keep(c, AUDIO_GET_INSTANCE, &[])?;
    call_keep(c, AUDIO_LOAD_FRONT_END, &[audio])?;
    let audio = call_keep(c, AUDIO_GET_INSTANCE, &[])?;
    let table = rd(c, audio, 0x5558);
    let receiver = addi(audio, 0x118);
    let delta = c.lh(at(table, 0x20));
    let target = c.lw(at(table, 0x24)) as u32;
    call_keep(c, target, &[addu(receiver, delta), flag, sx(target)])
}

/// `cFEStateOptionsSound_OnChildEvent(this, child, event)`: events other than 0x16 answer 0x16; event
/// 0x16 from the reset popup (its tag hashes to `"111resetopts"`) whose
/// answer slot (`+0xb8`) accepts: the sound options go back to their defaults, the speaker mode
/// and all five audio settings are re-applied, the controls refreshed. Flags the page changed.
pub fn options_sound_on_child_event(c: &mut Cpu, this: u64, child: u64, event: u64) -> R<u64> {
    // The calls up to the speaker-mode call set only the lanes listed (the first one nothing:
    // a0..a3 are the caller's own); a2/a3 of the speaker-mode call are what the calls before it
    // leave (audit decision `cFEStateOptionsSound_SetSpeakerMode` a3, FIXED).
    let library = call_keep(c, BE_GET, &[])?;
    let interface = call_keep(c, BE_INTERFACE, &[library, 4])?;
    // Event 0x15 (and any event but 0x16) answers 0x16 without touching the changed flag.
    if event != 0x16 {
        return Ok(0x16);
    }
    let tag = rd(c, child, 0xc);
    let hash = call_keep(c, STR_HASH, &[sx(OPTIONS_SOUND_RESET_TAG)])?;
    if tag != hash {
        return Ok(hash);
    }
    let accepted = vcall_keep(c, child, 8, 0xb8, &[2])?;
    if accepted != 0 {
        call_keep(c, BE_OPTION_SET_SOUND_DEFAULTS, &[interface])?;
        // The host's way to play DTS goes back to its default with the game's options.
        store_surround(Surround::Quad);
        let word = c.lw(OPTIONS_WORD_0) as u32;
        call_keep(
            c,
            OPTIONS_SOUND_SET_SPEAKER_MODE,
            &[this, u64::from((word >> 12) & 3)],
        )?;
        options_sound_apply(c)?;
        call(c, OPTIONS_SOUND_REFRESH_CONTROLS, &[this])?;
    }
    let flag = gp_addr(c, GP_OPTIONS_CHANGED);
    c.sw(flag, 1);
    Ok(1)
}

/// Rewrites the options word: the bits `mask` replaced by `bits` (the whole 64-bit register, as the
/// old body computes it; only the word is stored).
fn options_word_set(c: &mut Cpu, keep: u64, bits: u64) {
    let word = c.lw(OPTIONS_WORD_0);
    c.sw(OPTIONS_WORD_0, (word & keep) | bits);
}

/// `cFEStateOptionsSound_OnWidgetAction(this, widget, event)`: event 6 (the reset button) resets
/// the interface, re-applies the audio settings and switches to the state the engine's owner
/// answers; event 7 pushes the reset-confirmation popup; event 9 (a control changed) stores the
/// control's value in the options word and applies it (speaker list, three volume sliders, the
/// two channel lists and, with the advanced flag, the boolean list), then flags the page
/// changed. `None`: a null widget (`v0` is not touched).
pub fn options_sound_on_widget_action(
    c: &mut Cpu,
    this: u64,
    selected: u64,
    event: u64,
) -> R<Option<u64>> {
    if selected == 0 {
        return Ok(None);
    }
    // The first call sets nothing (a0..a3 are the caller's own); the lanes the calls before the
    // speaker-mode call leave are the old ones (audit decision
    // `cFEStateOptionsSound_SetSpeakerMode` a3, FIXED; see `options_sound_control_changed`).
    let library = call_keep(c, BE_GET, &[])?;
    let interface = call_keep(c, BE_INTERFACE, &[library, 4])?;
    match event {
        6 => {
            vcall(c, interface, 0xc, 8, &[interface])?;
            options_sound_apply(c)?;
            let engine = rd(c, this, STATE_ENGINE);
            let owner = rd(c, engine, 0);
            let value = rd(c, selected, widget::VALUE);
            let state = vcall(c, owner, 4, 0x28, &[this, value, owner])?;
            if state == 0 {
                return Ok(Some(0));
            }
            let engine = rd(c, this, STATE_ENGINE);
            let result = call(c, UI_SWITCH_STATE, &[addi(engine, 0x18), state])?;
            Ok(Some(result))
        }
        7 => {
            let object = call(
                c,
                EA_MEM_ALLOC_NAMED,
                &[0x4c, sx(OPTIONS_SOUND_RESET_POPUP_NAME), 0x100, 0],
            )?;
            let engine = rd(c, this, STATE_ENGINE);
            call(c, UI_STATE_CTOR_2, &[object, engine, this])?;
            let engine = rd(c, this, STATE_ENGINE);
            wr(
                c,
                object,
                STATE_VTABLE,
                u64::from(OPTIONS_SOUND_RESET_POPUP_VTABLE),
            );
            c.sb(at(object, 0x48), 0);
            let result = call(c, UI_PUSH_POPUP, &[addi(engine, 0x18), object])?;
            Ok(Some(result))
        }
        9 => {
            options_sound_control_changed(c, this, selected, interface)?;
            Ok(Some(1))
        }
        _ if event < 7 => Ok(Some(1)),
        _ => Ok(Some(9)),
    }
}

/// The event-9 body of `OnWidgetAction`: the control's tag picks which part of the options word it
/// owns.
fn options_sound_control_changed(c: &mut Cpu, this: u64, selected: u64, interface: u64) -> R<()> {
    let tag = rd(c, selected, WIDGET_TAG);
    // The old body keeps the interface in a1 here and the options mask and the options word's
    // high half in a1/a2 for the second list query; the speaker-mode call gets the lanes the
    // calls before it leave (a3 of `cFEStateOptionsSound_SetSpeakerMode`, audit decision FIXED).
    let hash = call_keep(c, STR_HASH, &[sx(TAG_SPEAKER), interface])?;
    if tag == hash {
        // A host entry plays as one of the game's modes: the card keeps that mode, the host
        // settings how to play it, kept before the audio system is told the mode (it reads them).
        let entries = host_speaker_entries();
        let value = call_keep(c, UI_LISTBOX_GET_SELECTED_VALUE, &[selected])?;
        let (card_mode, how) = speaker_choice(entries, value);
        store_surround(how);
        options_word_set(c, 0xffff_ffff_ffff_cfff, sx(((card_mode as u32) & 3) << 12));
        let value = call_keep(
            c,
            UI_LISTBOX_GET_SELECTED_VALUE,
            &[selected, 0xffff_ffff_ffff_cfff, 0x0053_0000],
        )?;
        let (mode, _) = speaker_choice(entries, value);
        call_keep(c, OPTIONS_SOUND_SET_SPEAKER_MODE, &[this, mode])?;
    } else {
        let sliders = [
            (
                TAG_MUSIC_VOLUME,
                0xffff_ffff_ffff_fff0u64,
                0u32,
                AUDIO_SET_MUSIC_VOLUME,
            ),
            (
                TAG_SFX_VOLUME,
                0xffff_ffff_ffff_f0ff,
                8,
                AUDIO_SET_SFX_VOLUME,
            ),
            (
                TAG_SPEECH_VOLUME,
                0xffff_ffff_ffff_ff0f,
                4,
                AUDIO_SET_SPEECH_VOLUME,
            ),
        ];
        let mut handled = false;
        for (name, keep, shift, setter) in sliders {
            let tag = rd(c, selected, WIDGET_TAG);
            let hash = call(c, STR_HASH, &[sx(name)])?;
            if tag != hash {
                continue;
            }
            let level = c.lbu(at(selected, SLIDER_VALUE)) & 0xf;
            options_word_set(c, keep, sx((level as u32) << shift));
            let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
            let word = c.lw(OPTIONS_WORD_0) as u32;
            let applied = match setter {
                AUDIO_SET_MUSIC_VOLUME => word & 0xf,
                AUDIO_SET_SFX_VOLUME => (word >> 8) & 0xf,
                _ => (c.lbu(OPTIONS_WORD_0) as u32) >> 4,
            };
            call(c, setter, &[audio, u64::from(applied)])?;
            handled = true;
            break;
        }
        if !handled {
            let lists = [
                (
                    TAG_MUSIC_CHANNEL,
                    0xffff_ffff_fffd_ffffu64,
                    17u32,
                    AUDIO_SET_MUSIC_CHANNEL_ENABLED,
                ),
                (
                    TAG_SFX_SUB_CHANNELS,
                    0xffff_ffff_fffe_ffff,
                    16,
                    AUDIO_SET_SFX_SUB_CHANNELS_ENABLED,
                ),
            ];
            for (name, keep, shift, setter) in lists {
                let tag = rd(c, selected, WIDGET_TAG);
                let hash = call(c, STR_HASH, &[sx(name)])?;
                if tag != hash {
                    continue;
                }
                let value = call(c, UI_LISTBOX_GET_SELECTED_VALUE, &[selected])?;
                options_word_set(c, keep, sx(u32::from(value != 0) << shift));
                let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
                let applied = if shift == 17 {
                    (c.lw(OPTIONS_WORD_0) as u32 >> 17) & 1
                } else {
                    (c.lh(OPTIONS_WORD_0 + 2) as u32) & 1
                };
                call(c, setter, &[audio, u64::from(applied)])?;
                break;
            }
        }
    }
    if gp_word(c, GP_ADVANCED) == 1 {
        let tag = rd(c, selected, WIDGET_TAG);
        let hash = call(c, STR_HASH, &[sx(TAG_BOOLEAN)])?;
        if tag == hash {
            let value = call(c, UI_LISTBOX_GET_SELECTED_VALUE, &[selected])?;
            options_word_set(c, 0xffff_ffff_fffb_ffff, sx(u32::from(value != 0) << 18));
        }
    }
    let flag = gp_addr(c, GP_OPTIONS_CHANGED);
    c.sw(flag, 1);
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Register adapters (authored; not installed: `TYPED` stays empty until the batch qualifies).

pub fn bolt_alloc_node_a(c: &mut Cpu) {
    adapt(c, bolt_alloc_node_a_entry)
}

fn bolt_alloc_node_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(bolt_alloc_node(c, this)))
}

pub fn bolt_get_prev_node_a(c: &mut Cpu) {
    adapt(c, bolt_get_prev_node_a_entry)
}

fn bolt_get_prev_node_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let node = a.d(1);
    Ok(Out::raw(bolt_get_prev_node(c, this, node)))
}

pub fn bolt_get_next_node_a(c: &mut Cpu) {
    adapt(c, bolt_get_next_node_a_entry)
}

fn bolt_get_next_node_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let node = a.d(1);
    Ok(Out::raw(bolt_get_next_node(c, this, node)))
}

pure_adapter!(bolt_node_index_a, bolt_node_index, this = 0, node = 1);
pub fn bolt_find_node_a(c: &mut Cpu) {
    adapt(c, bolt_find_node_a_entry)
}

fn bolt_find_node_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let part = a.d(1);
    let low = a.d(2);
    let create = a.d(3);
    Ok(Out::raw(bolt_find_node(c, this, part, low, create)))
}

leaf_option_adapter!(bolt_free_node_a, bolt_free_node, this = 0, node = 1);
pub fn bolt_ctor_a(c: &mut Cpu) {
    adapt(c, bolt_ctor_a_entry)
}

fn bolt_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(bolt_ctor(c, this)?))
}

pub fn bolt_reset_a(c: &mut Cpu) {
    adapt(c, bolt_reset_a_entry)
}

fn bolt_reset_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(bolt_reset(c, this)?))
}

pub fn bolt_get_model_slot_a(c: &mut Cpu) {
    adapt(c, bolt_get_model_slot_a_entry)
}

fn bolt_get_model_slot_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let part = a.d(1);
    let low = a.d(2);
    Ok(Out::raw(bolt_get_model_slot(c, this, part, low)))
}

pub fn bolt_set_model_slot_a(c: &mut Cpu) {
    adapt(c, bolt_set_model_slot_a_entry)
}

fn bolt_set_model_slot_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let part = a.d(1);
    let low = a.d(2);
    let value = a.d(3);
    Ok(Out::raw(bolt_set_model_slot(c, this, part, low, value)))
}

pub fn bolt_get_texture_slot_a(c: &mut Cpu) {
    adapt(c, bolt_get_texture_slot_a_entry)
}

fn bolt_get_texture_slot_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let part = a.d(1);
    let low = a.d(2);
    Ok(Out::raw(bolt_get_texture_slot(c, this, part, low)))
}

pub fn bolt_set_texture_slot_a(c: &mut Cpu) {
    adapt(c, bolt_set_texture_slot_a_entry)
}

fn bolt_set_texture_slot_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let part = a.d(1);
    let low = a.d(2);
    let value = a.d(3);
    Ok(Out::raw(bolt_set_texture_slot(c, this, part, low, value)))
}

pub fn hiscore_ctor_a(c: &mut Cpu) {
    adapt(c, hiscore_ctor_a_entry)
}

fn hiscore_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(hiscore_ctor(c, this)?))
}

pub fn hiscore_ctor_2_a(c: &mut Cpu) {
    adapt(c, hiscore_ctor_2_a_entry)
}

fn hiscore_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let owner = a.d(2);
    Ok(Out::raw(hiscore_ctor_2(c, this, a1, owner)?))
}

pub fn hiscore_dtor_a(c: &mut Cpu) {
    adapt(c, hiscore_dtor_a_entry)
}

fn hiscore_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    hiscore_dtor(c, this, flags, a2, a3)?;
    Ok(Out::VOID)
}

pub fn be_options_dtor_a(c: &mut Cpu) {
    adapt(c, be_options_dtor_a_entry)
}

fn be_options_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    be_options_dtor(c, this, flags, a2, a3)?;
    Ok(Out::VOID)
}

pub fn be_options_ctor_a(c: &mut Cpu) {
    adapt(c, be_options_ctor_a_entry)
}

fn be_options_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let owner = a.d(2);
    Ok(Out::raw(be_options_ctor(c, this, a1, owner)?))
}

pub fn in_game_error_ctor_a(c: &mut Cpu) {
    adapt(c, in_game_error_ctor_a_entry)
}

fn in_game_error_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(in_game_error_ctor(c, this)?))
}

pub fn in_game_error_ctor_2_a(c: &mut Cpu) {
    adapt(c, in_game_error_ctor_2_a_entry)
}

fn in_game_error_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let owner = a.d(2);
    Ok(Out::raw(in_game_error_ctor_2(c, this, a1, owner)?))
}

pub fn in_game_error_dtor_a(c: &mut Cpu) {
    adapt(c, in_game_error_dtor_a_entry)
}

fn in_game_error_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    in_game_error_dtor(c, this, flags, a2, a3)?;
    Ok(Out::VOID)
}

unit_adapter!(in_game_error_v13_a, in_game_error_v13);
pure_adapter!(in_game_error_transition_in_a, in_game_error_transition_in);
pub fn rival_pre_dtor_a(c: &mut Cpu) {
    adapt(c, rival_pre_dtor_a_entry)
}

fn rival_pre_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    rival_pre_dtor(c, this, flags, a2, a3)?;
    Ok(Out::VOID)
}

pub fn rival_pre_ctor_a(c: &mut Cpu) {
    adapt(c, rival_pre_ctor_a_entry)
}

fn rival_pre_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let owner = a.d(2);
    Ok(Out::raw(rival_pre_ctor(c, this, a1, owner)?))
}

pub fn save_replay_dtor_a(c: &mut Cpu) {
    adapt(c, save_replay_dtor_a_entry)
}

fn save_replay_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    save_replay_dtor(c, this, flags, a2, a3)?;
    Ok(Out::VOID)
}

pub fn save_replay_ctor_2_a(c: &mut Cpu) {
    adapt(c, save_replay_ctor_2_a_entry)
}

fn save_replay_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(save_replay_ctor_2(c, this)?))
}

pub fn save_replay_ctor_a(c: &mut Cpu) {
    adapt(c, save_replay_ctor_a_entry)
}

fn save_replay_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    Ok(Out::raw(save_replay_ctor(c, this, a1, a2)?))
}

pub fn options_sound_ctor_a(c: &mut Cpu) {
    adapt(c, options_sound_ctor_a_entry)
}

fn options_sound_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let owner = a.d(1);
    Ok(Out::raw(options_sound_ctor(c, this, owner)?))
}

pub fn options_sound_ctor_2_a(c: &mut Cpu) {
    adapt(c, options_sound_ctor_2_a_entry)
}

fn options_sound_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(options_sound_ctor_2(c, this)?))
}

pub fn options_sound_dtor_a(c: &mut Cpu) {
    adapt(c, options_sound_dtor_a_entry)
}

fn options_sound_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    options_sound_dtor(c, this, flags, a2, a3)?;
    Ok(Out::VOID)
}

unit_adapter!(options_sound_on_deactivate_a, options_sound_on_deactivate);
pub fn options_sound_on_activate_a(c: &mut Cpu) {
    adapt(c, options_sound_on_activate_a_entry)
}

fn options_sound_on_activate_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    options_sound_on_activate(c, this, a1, a2, a3)?;
    Ok(Out::VOID)
}

pure_adapter!(
    options_sound_on_widget_notify_a,
    options_sound_on_widget_notify,
    event = 2
);
pure_adapter!(options_sound_v21_a, options_sound_v21, event = 2);
pure_adapter!(be_options_v21_a, be_options_v21, event = 2);
pure_adapter!(be_options_v22_a, be_options_v22, event = 2);
pub fn toys_ctor_a(c: &mut Cpu) {
    adapt(c, toys_ctor_a_entry)
}

fn toys_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(toys_ctor(c, this, a1, a2, a3)?))
}

pure_adapter!(toys_get_icon_path_a, toys_get_icon_path);
pub fn toys_get_icon_id_a(c: &mut Cpu) {
    adapt(c, toys_get_icon_id_a_entry)
}

fn toys_get_icon_id_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let index = a.d(1);
    Ok(Out::raw(toys_get_icon_id(c, this, index)?))
}

pub fn toys_init_buttons_a(c: &mut Cpu) {
    adapt(c, toys_init_buttons_a_entry)
}

fn toys_init_buttons_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(toys_init_buttons(c, this)?))
}

pub fn toys_clear_item_flags_a(c: &mut Cpu) {
    adapt(c, toys_clear_item_flags_a_entry)
}

fn toys_clear_item_flags_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(toys_clear_item_flags(c, this)))
}

pub fn hiscore_init_a(c: &mut Cpu) {
    adapt(c, hiscore_init_a_entry)
}

fn hiscore_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(hiscore_init(c, this)?))
}

pub fn hiscore_on_widget_action_a(c: &mut Cpu) {
    adapt(c, hiscore_on_widget_action_a_entry)
}

fn hiscore_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let action = a.d(2);
    Ok(hiscore_on_widget_action(c, this, widget, action)?.map_or(Out::VOID, Out::raw))
}

pub fn be_options_on_render_a(c: &mut Cpu) {
    adapt(c, be_options_on_render_a_entry)
}

fn be_options_on_render_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(be_options_on_render(c, this)?))
}

pub fn be_options_update_a(c: &mut Cpu) {
    adapt(c, be_options_update_a_entry)
}

fn be_options_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(be_options_update(c, this)?))
}

pub fn be_options_on_widget_notify_a(c: &mut Cpu) {
    adapt(c, be_options_on_widget_notify_a_entry)
}

fn be_options_on_widget_notify_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let widget = a.d(1);
    let event = a.d(2);
    let index = a.d(3);
    Ok(Out::raw(be_options_on_widget_notify(
        c, widget, event, index,
    )?))
}

pub fn in_game_error_init_a(c: &mut Cpu) {
    adapt(c, in_game_error_init_a_entry)
}

fn in_game_error_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(in_game_error_init(c, this)?))
}

pub fn in_game_error_update_a(c: &mut Cpu) {
    adapt(c, in_game_error_update_a_entry)
}

fn in_game_error_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(in_game_error_update(c, this)?))
}

pub fn in_game_error_show_cancel_game_a(c: &mut Cpu) {
    adapt(c, in_game_error_show_cancel_game_a_entry)
}

fn in_game_error_show_cancel_game_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let shown = a.d(1);
    Ok(Out::raw(in_game_error_show_cancel_game(c, this, shown)?))
}

pub fn in_game_error_on_widget_action_a(c: &mut Cpu) {
    adapt(c, in_game_error_on_widget_action_a_entry)
}

fn in_game_error_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let selected = a.d(1);
    let event = a.d(2);
    Ok(in_game_error_on_widget_action(c, this, selected, event)?.map_or(Out::VOID, Out::raw))
}

pub fn in_game_error_update_server_timeout_text_a(c: &mut Cpu) {
    adapt(c, in_game_error_update_server_timeout_text_a_entry)
}

fn in_game_error_update_server_timeout_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(in_game_error_update_server_timeout_text(c, this)?))
}

pub fn in_game_error_update_opponent_disconnected_text_a(c: &mut Cpu) {
    adapt(c, in_game_error_update_opponent_disconnected_text_a_entry)
}

fn in_game_error_update_opponent_disconnected_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(in_game_error_update_opponent_disconnected_text(
        c, this,
    )?))
}

pub fn in_game_error_handle_select_a(c: &mut Cpu) {
    adapt(c, in_game_error_handle_select_a_entry)
}

fn in_game_error_handle_select_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let selected = a.d(1);
    Ok(Out::raw(in_game_error_handle_select(c, this, selected)?))
}

pub fn in_game_error_show_continue_button_a(c: &mut Cpu) {
    adapt(c, in_game_error_show_continue_button_a_entry)
}

fn in_game_error_show_continue_button_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let shown = a.d(1);
    Ok(Out::raw(in_game_error_show_continue_button(
        c, this, shown,
    )?))
}

pub fn in_game_error_highlight_continue_a(c: &mut Cpu) {
    adapt(c, in_game_error_highlight_continue_a_entry)
}

fn in_game_error_highlight_continue_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let highlighted = a.d(1);
    Ok(Out::raw(in_game_error_highlight_continue(
        c,
        this,
        highlighted,
    )?))
}

pub fn in_game_error_highlight_cancel_a(c: &mut Cpu) {
    adapt(c, in_game_error_highlight_cancel_a_entry)
}

fn in_game_error_highlight_cancel_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let highlighted = a.d(1);
    Ok(Out::raw(in_game_error_highlight_cancel(
        c,
        this,
        highlighted,
    )?))
}

pub fn rival_pre_init_a(c: &mut Cpu) {
    adapt(c, rival_pre_init_a_entry)
}

fn rival_pre_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(rival_pre_init(c, this)?))
}

pub fn rival_pre_transition_in_a(c: &mut Cpu) {
    adapt(c, rival_pre_transition_in_a_entry)
}

fn rival_pre_transition_in_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let msg = a.d(1);
    Ok(Out::raw(rival_pre_transition_in(c, this, msg)?))
}

pure_adapter!(
    rival_pre_on_widget_notify_a,
    rival_pre_on_widget_notify,
    event = 2
);
pub fn rival_pre_on_widget_action_a(c: &mut Cpu) {
    adapt(c, rival_pre_on_widget_action_a_entry)
}

fn rival_pre_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let event = a.d(2);
    Ok(rival_pre_on_widget_action(c, this, widget, event)?.map_or(Out::VOID, Out::raw))
}

pub fn save_replay_init_a(c: &mut Cpu) {
    adapt(c, save_replay_init_a_entry)
}

fn save_replay_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(save_replay_init(c, this)?))
}

pub fn save_replay_shutdown_a(c: &mut Cpu) {
    adapt(c, save_replay_shutdown_a_entry)
}

fn save_replay_shutdown_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(save_replay_shutdown(c, this)?))
}

pub fn save_replay_update_done_a(c: &mut Cpu) {
    adapt(c, save_replay_update_done_a_entry)
}

fn save_replay_update_done_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(save_replay_update_done(c, this)?))
}

pub fn save_replay_hide_action_buttons_a(c: &mut Cpu) {
    adapt(c, save_replay_hide_action_buttons_a_entry)
}

fn save_replay_hide_action_buttons_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let hidden = a.d(1);
    Ok(Out::raw(save_replay_hide_action_buttons(c, this, hidden)?))
}

pub fn save_replay_hide_delete_button_a(c: &mut Cpu) {
    adapt(c, save_replay_hide_delete_button_a_entry)
}

fn save_replay_hide_delete_button_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let hidden = a.d(1);
    Ok(Out::raw(save_replay_hide_delete_button(c, this, hidden)?))
}

pub fn save_replay_hide_main_button_a(c: &mut Cpu) {
    adapt(c, save_replay_hide_main_button_a_entry)
}

fn save_replay_hide_main_button_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let hidden = a.d(2);
    Ok(Out::raw(save_replay_hide_main_button(c, this, hidden)?))
}

pub fn save_replay_on_widget_action_a(c: &mut Cpu) {
    adapt(c, save_replay_on_widget_action_a_entry)
}

fn save_replay_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let selected = a.d(1);
    let event = a.d(2);
    Ok(save_replay_on_widget_action(c, this, selected, event)?.map_or(Out::VOID, Out::raw))
}

pub fn save_replay_on_child_event_a(c: &mut Cpu) {
    adapt(c, save_replay_on_child_event_a_entry)
}

fn save_replay_on_child_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let event = a.d(2);
    Ok(Out::raw(save_replay_on_child_event(c, this, child, event)?))
}

pub fn replay_end_playback_a(c: &mut Cpu) {
    adapt(c, replay_end_playback_a_entry)
}

fn replay_end_playback_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(replay_end_playback(c, this)?))
}

pub fn options_sound_init_a(c: &mut Cpu) {
    adapt(c, options_sound_init_a_entry)
}

fn options_sound_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(options_sound_init(c, this)?))
}

pub fn options_sound_on_child_event_a(c: &mut Cpu) {
    adapt(c, options_sound_on_child_event_a_entry)
}

fn options_sound_on_child_event_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let child = a.d(1);
    let event = a.d(2);
    Ok(Out::raw(options_sound_on_child_event(
        c, this, child, event,
    )?))
}

pub fn options_sound_on_widget_action_a(c: &mut Cpu) {
    adapt(c, options_sound_on_widget_action_a_entry)
}

fn options_sound_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let selected = a.d(1);
    let event = a.d(2);
    Ok(options_sound_on_widget_action(c, this, selected, event)?.map_or(Out::VOID, Out::raw))
}

pub fn options_sound_set_speaker_mode_a(c: &mut Cpu) {
    adapt(c, options_sound_set_speaker_mode_a_entry)
}

fn options_sound_set_speaker_mode_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let mode = a.d(1);
    Ok(Out::raw(options_sound_set_speaker_mode(c, mode)?))
}

/// This unit installs nothing until the orchestrator qualifies it.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0018_a258,
        options_sound_ctor_a,
        "cFEStateOptionsSound_ctor",
    ),
    (
        0x0018_a298,
        options_sound_init_a,
        "cFEStateOptionsSound_Init",
    ),
    (
        0x0018_a3d8,
        options_sound_on_child_event_a,
        "cFEStateOptionsSound_OnChildEvent",
    ),
    (
        0x0018_a870,
        options_sound_on_activate_a,
        "cFEStateOptionsSound_OnActivate",
    ),
    (
        0x0018_a890,
        options_sound_on_widget_notify_a,
        "cFEStateOptionsSound_OnWidgetNotify",
    ),
    (0x0018_a8c0, options_sound_v21_a, "cFEStateOptionsSound_v21"),
    (
        0x0018_a8d0,
        options_sound_on_widget_action_a,
        "cFEStateOptionsSound_OnWidgetAction",
    ),
    (
        0x0018_b380,
        options_sound_refresh_controls_a,
        "cFEStateOptionsSound_RefreshControls",
    ),
    (
        0x0018_bef8,
        options_sound_set_speaker_mode_a,
        "cFEStateOptionsSound_SetSpeakerMode",
    ),
    (
        0x0019_c880,
        bolt_alloc_node_a,
        "BoltFileIndexManager_AllocNode",
    ),
    (
        0x0019_c8d0,
        bolt_get_prev_node_a,
        "BoltFileIndexManager_GetPrevNode",
    ),
    (
        0x0019_c8f8,
        bolt_get_next_node_a,
        "BoltFileIndexManager_GetNextNode",
    ),
    (
        0x0019_c920,
        bolt_node_index_a,
        "BoltFileIndexManager_NodeIndex",
    ),
    (
        0x0019_c938,
        bolt_find_node_a,
        "BoltFileIndexManager_FindNode",
    ),
    (
        0x0019_ca70,
        bolt_free_node_a,
        "BoltFileIndexManager_FreeNode",
    ),
    (0x0019_cb38, bolt_ctor_a, "BoltFileIndexManager_ctor"),
    (0x0019_cb60, bolt_reset_a, "BoltFileIndexManager_Reset"),
    (
        0x0019_cbe0,
        bolt_get_model_slot_a,
        "BoltFileIndexManager_GetModelSlot",
    ),
    (
        0x0019_cc30,
        bolt_set_model_slot_a,
        "BoltFileIndexManager_SetModelSlot",
    ),
    (
        0x0019_cce8,
        bolt_get_texture_slot_a,
        "BoltFileIndexManager_GetTextureSlot",
    ),
    (
        0x0019_cd38,
        bolt_set_texture_slot_a,
        "BoltFileIndexManager_SetTextureSlot",
    ),
    (0x001d_1790, toys_ctor_a, "cFEStateRewardGalleryToys_ctor"),
    (
        0x001d_17f8,
        toys_get_icon_path_a,
        "cFEStateRewardGalleryToys_GetIconPath",
    ),
    (
        0x001d_1808,
        toys_get_icon_id_a,
        "cFEStateRewardGalleryToys_v26",
    ),
    (
        0x001d_1858,
        toys_init_buttons_a,
        "cFEStateRewardGalleryToys_InitButtons",
    ),
    (
        0x001d_18f0,
        toys_clear_item_flags_a,
        "cFEStateRewardGalleryToys_ClearItemFlags",
    ),
    (
        0x001d_dfb0,
        options_sound_ctor_2_a,
        "cFEStateOptionsSound_ctor_2",
    ),
    (
        0x001d_dfe8,
        options_sound_dtor_a,
        "cFEStateOptionsSound_dtor",
    ),
    (
        0x001d_e010,
        options_sound_on_deactivate_a,
        "cFEStateOptionsSound_OnDeactivate",
    ),
    (0x001e_8ff0, hiscore_init_a, "OVScreenHiscoreList_Init"),
    (
        0x001e_9130,
        hiscore_on_widget_action_a,
        "OVScreenHiscoreList_OnWidgetAction",
    ),
    (
        0x001f_a100,
        be_options_on_render_a,
        "OVScreenBEOptions_OnRender",
    ),
    (0x001f_a9e0, be_options_update_a, "OVScreenBEOptions_Update"),
    (
        0x001f_aa78,
        be_options_on_widget_notify_a,
        "OVScreenBEOptions_OnWidgetNotify",
    ),
    (0x001f_aaf0, be_options_v22_a, "OVScreenBEOptions_v22"),
    (0x001f_ab08, be_options_v21_a, "OVScreenBEOptions_v21"),
    (
        0x001f_ab18,
        in_game_error_init_a,
        "OVScreenInGameError_Init",
    ),
    (
        0x001f_af08,
        in_game_error_transition_in_a,
        "OVScreenInGameError_TransitionIn",
    ),
    (
        0x001f_af10,
        in_game_error_update_a,
        "OVScreenInGameError_Update",
    ),
    (
        0x001f_aff8,
        in_game_error_show_cancel_game_a,
        "OVScreenInGameError_ShowCancelGame",
    ),
    (
        0x001f_b0c0,
        in_game_error_on_widget_action_a,
        "OVScreenInGameError_OnWidgetAction",
    ),
    (
        0x001f_b180,
        in_game_error_update_server_timeout_text_a,
        "OVScreenInGameError_UpdateServerTimeoutText",
    ),
    (
        0x001f_b218,
        in_game_error_update_opponent_disconnected_text_a,
        "OVScreenInGameError_UpdateOpponentDisconnectedText",
    ),
    (
        0x001f_b2b8,
        in_game_error_handle_select_a,
        "OVScreenInGameError_HandleSelect",
    ),
    (
        0x001f_b378,
        in_game_error_show_continue_button_a,
        "OVScreenInGameError_ShowContinueButton",
    ),
    (
        0x001f_b458,
        in_game_error_highlight_continue_a,
        "OVScreenInGameError_HighlightContinue",
    ),
    (
        0x001f_b588,
        in_game_error_highlight_cancel_a,
        "OVScreenInGameError_HighlightCancel",
    ),
    (0x001f_d268, rival_pre_init_a, "OVScreenRivalPre_Init"),
    (
        0x001f_db78,
        rival_pre_on_widget_notify_a,
        "OVScreenRivalPre_OnWidgetNotify",
    ),
    (
        0x001f_db88,
        rival_pre_on_widget_action_a,
        "OVScreenRivalPre_OnWidgetAction",
    ),
    (0x001f_dbf0, save_replay_ctor_a, "OVScreenSaveReplay_ctor"),
    (0x001f_dc30, save_replay_init_a, "OVScreenSaveReplay_Init"),
    (
        0x001f_de60,
        save_replay_shutdown_a,
        "OVScreenSaveReplay_Shutdown",
    ),
    (
        0x001f_df00,
        save_replay_update_done_a,
        "OVScreenSaveReplay_v33",
    ),
    (0x001f_9188, be_options_init_a, "OVScreenBEOptions_Init"),
    (
        0x001f_a238,
        be_options_on_widget_action_a,
        "OVScreenBEOptions_OnWidgetAction",
    ),
    (0x001f_df40, save_replay_v26_a, "OVScreenSaveReplay_v26"),
    (
        0x001f_e4a8,
        save_replay_hide_action_buttons_a,
        "OVScreenSaveReplay_v37",
    ),
    (
        0x001f_e5b0,
        save_replay_hide_delete_button_a,
        "OVScreenSaveReplay_v38",
    ),
    (
        0x001f_e648,
        save_replay_hide_main_button_a,
        "OVScreenSaveReplay_v39",
    ),
    (
        0x001f_e6e8,
        save_replay_on_widget_action_a,
        "OVScreenSaveReplay_OnWidgetAction",
    ),
    (
        0x001f_e8f0,
        save_replay_on_child_event_a,
        "OVScreenSaveReplay_OnChildEvent",
    ),
    (0x0021_d070, hiscore_ctor_a, "OVScreenHiscoreList_ctor"),
    (0x0021_d0d0, hiscore_ctor_2_a, "OVScreenHiscoreList_ctor_2"),
    (0x0021_d138, hiscore_dtor_a, "OVScreenHiscoreList_dtor"),
    (0x0022_1bf0, be_options_dtor_a, "OVScreenBEOptions_dtor"),
    (0x0022_1c18, be_options_ctor_a, "OVScreenBEOptions_ctor"),
    (
        0x0022_1c80,
        in_game_error_ctor_a,
        "OVScreenInGameError_ctor",
    ),
    (
        0x0022_1ce0,
        in_game_error_ctor_2_a,
        "OVScreenInGameError_ctor_2",
    ),
    (
        0x0022_1d58,
        in_game_error_dtor_a,
        "OVScreenInGameError_dtor",
    ),
    (0x0022_1d80, in_game_error_v13_a, "OVScreenInGameError_v13"),
    (0x0022_1fa0, rival_pre_dtor_a, "OVScreenRivalPre_dtor"),
    (0x0022_1fc8, rival_pre_ctor_a, "OVScreenRivalPre_ctor"),
    (0x0022_2030, save_replay_dtor_a, "OVScreenSaveReplay_dtor"),
    (
        0x0022_2058,
        save_replay_ctor_2_a,
        "OVScreenSaveReplay_ctor_2",
    ),
    (0x0026_f980, replay_end_playback_a, "Replay_EndPlayback"),
    (
        0x001f_d320,
        rival_pre_transition_in_a,
        "OVScreenRivalPre_TransitionIn",
    ),
];

/// Authored adapters, installed by tests only (address, adapter, name).
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &str)] = &[
    (
        0x0019_c880,
        bolt_alloc_node_a,
        "BoltFileIndexManager_AllocNode",
    ),
    (
        0x0019_c8d0,
        bolt_get_prev_node_a,
        "BoltFileIndexManager_GetPrevNode",
    ),
    (
        0x0019_c8f8,
        bolt_get_next_node_a,
        "BoltFileIndexManager_GetNextNode",
    ),
    (
        0x0019_c920,
        bolt_node_index_a,
        "BoltFileIndexManager_NodeIndex",
    ),
    (
        0x0019_c938,
        bolt_find_node_a,
        "BoltFileIndexManager_FindNode",
    ),
    (
        0x0019_ca70,
        bolt_free_node_a,
        "BoltFileIndexManager_FreeNode",
    ),
    (0x0019_cb38, bolt_ctor_a, "BoltFileIndexManager_ctor"),
    (0x0019_cb60, bolt_reset_a, "BoltFileIndexManager_Reset"),
    (
        0x0019_cbe0,
        bolt_get_model_slot_a,
        "BoltFileIndexManager_GetModelSlot",
    ),
    (
        0x0019_cc30,
        bolt_set_model_slot_a,
        "BoltFileIndexManager_SetModelSlot",
    ),
    (
        0x0019_cce8,
        bolt_get_texture_slot_a,
        "BoltFileIndexManager_GetTextureSlot",
    ),
    (
        0x0019_cd38,
        bolt_set_texture_slot_a,
        "BoltFileIndexManager_SetTextureSlot",
    ),
    (0x0021_d070, hiscore_ctor_a, "OVScreenHiscoreList_ctor"),
    (0x0021_d0d0, hiscore_ctor_2_a, "OVScreenHiscoreList_ctor_2"),
    (0x0021_d138, hiscore_dtor_a, "OVScreenHiscoreList_dtor"),
    (0x0022_1bf0, be_options_dtor_a, "OVScreenBEOptions_dtor"),
    (0x0022_1c18, be_options_ctor_a, "OVScreenBEOptions_ctor"),
    (
        0x0022_1c80,
        in_game_error_ctor_a,
        "OVScreenInGameError_ctor",
    ),
    (
        0x0022_1ce0,
        in_game_error_ctor_2_a,
        "OVScreenInGameError_ctor_2",
    ),
    (
        0x0022_1d58,
        in_game_error_dtor_a,
        "OVScreenInGameError_dtor",
    ),
    (0x0022_1d80, in_game_error_v13_a, "OVScreenInGameError_v13"),
    (
        0x001f_af08,
        in_game_error_transition_in_a,
        "OVScreenInGameError_TransitionIn",
    ),
    (0x0022_1fa0, rival_pre_dtor_a, "OVScreenRivalPre_dtor"),
    (0x0022_1fc8, rival_pre_ctor_a, "OVScreenRivalPre_ctor"),
    (0x0022_2030, save_replay_dtor_a, "OVScreenSaveReplay_dtor"),
    (
        0x0022_2058,
        save_replay_ctor_2_a,
        "OVScreenSaveReplay_ctor_2",
    ),
    (0x001f_dbf0, save_replay_ctor_a, "OVScreenSaveReplay_ctor"),
    (
        0x0018_a258,
        options_sound_ctor_a,
        "cFEStateOptionsSound_ctor",
    ),
    (
        0x001d_dfb0,
        options_sound_ctor_2_a,
        "cFEStateOptionsSound_ctor_2",
    ),
    (
        0x001d_dfe8,
        options_sound_dtor_a,
        "cFEStateOptionsSound_dtor",
    ),
    (
        0x001d_e010,
        options_sound_on_deactivate_a,
        "cFEStateOptionsSound_OnDeactivate",
    ),
    (
        0x0018_a870,
        options_sound_on_activate_a,
        "cFEStateOptionsSound_OnActivate",
    ),
    (
        0x0018_a890,
        options_sound_on_widget_notify_a,
        "cFEStateOptionsSound_OnWidgetNotify",
    ),
    (0x0018_a8c0, options_sound_v21_a, "cFEStateOptionsSound_v21"),
    (0x001f_ab08, be_options_v21_a, "OVScreenBEOptions_v21"),
    (0x001f_aaf0, be_options_v22_a, "OVScreenBEOptions_v22"),
    (0x001d_1790, toys_ctor_a, "cFEStateRewardGalleryToys_ctor"),
    (
        0x001d_17f8,
        toys_get_icon_path_a,
        "cFEStateRewardGalleryToys_GetIconPath",
    ),
    (
        0x001d_1808,
        toys_get_icon_id_a,
        "cFEStateRewardGalleryToys_v26",
    ),
    (
        0x001d_1858,
        toys_init_buttons_a,
        "cFEStateRewardGalleryToys_InitButtons",
    ),
    (
        0x001d_18f0,
        toys_clear_item_flags_a,
        "cFEStateRewardGalleryToys_ClearItemFlags",
    ),
    (0x001e_8ff0, hiscore_init_a, "OVScreenHiscoreList_Init"),
    (
        0x001e_9130,
        hiscore_on_widget_action_a,
        "OVScreenHiscoreList_OnWidgetAction",
    ),
    (
        0x001f_a100,
        be_options_on_render_a,
        "OVScreenBEOptions_OnRender",
    ),
    (0x001f_a9e0, be_options_update_a, "OVScreenBEOptions_Update"),
    (
        0x001f_aa78,
        be_options_on_widget_notify_a,
        "OVScreenBEOptions_OnWidgetNotify",
    ),
    (
        0x001f_ab18,
        in_game_error_init_a,
        "OVScreenInGameError_Init",
    ),
    (
        0x001f_af10,
        in_game_error_update_a,
        "OVScreenInGameError_Update",
    ),
    (
        0x001f_aff8,
        in_game_error_show_cancel_game_a,
        "OVScreenInGameError_ShowCancelGame",
    ),
    (
        0x001f_b0c0,
        in_game_error_on_widget_action_a,
        "OVScreenInGameError_OnWidgetAction",
    ),
    (
        0x001f_b180,
        in_game_error_update_server_timeout_text_a,
        "OVScreenInGameError_UpdateServerTimeoutText",
    ),
    (
        0x001f_b218,
        in_game_error_update_opponent_disconnected_text_a,
        "OVScreenInGameError_UpdateOpponentDisconnectedText",
    ),
    (
        0x001f_b2b8,
        in_game_error_handle_select_a,
        "OVScreenInGameError_HandleSelect",
    ),
    (
        0x001f_b378,
        in_game_error_show_continue_button_a,
        "OVScreenInGameError_ShowContinueButton",
    ),
    (
        0x001f_b458,
        in_game_error_highlight_continue_a,
        "OVScreenInGameError_HighlightContinue",
    ),
    (
        0x001f_b588,
        in_game_error_highlight_cancel_a,
        "OVScreenInGameError_HighlightCancel",
    ),
    (0x001f_d268, rival_pre_init_a, "OVScreenRivalPre_Init"),
    (
        0x001f_db78,
        rival_pre_on_widget_notify_a,
        "OVScreenRivalPre_OnWidgetNotify",
    ),
    (
        0x001f_db88,
        rival_pre_on_widget_action_a,
        "OVScreenRivalPre_OnWidgetAction",
    ),
    (0x001f_dc30, save_replay_init_a, "OVScreenSaveReplay_Init"),
    (
        0x001f_de60,
        save_replay_shutdown_a,
        "OVScreenSaveReplay_Shutdown",
    ),
    (
        0x001f_df00,
        save_replay_update_done_a,
        "OVScreenSaveReplay_v33",
    ),
    (0x001f_9188, be_options_init_a, "OVScreenBEOptions_Init"),
    (
        0x001f_a238,
        be_options_on_widget_action_a,
        "OVScreenBEOptions_OnWidgetAction",
    ),
    (0x001f_df40, save_replay_v26_a, "OVScreenSaveReplay_v26"),
    (
        0x001f_e4a8,
        save_replay_hide_action_buttons_a,
        "OVScreenSaveReplay_v37",
    ),
    (
        0x001f_e5b0,
        save_replay_hide_delete_button_a,
        "OVScreenSaveReplay_v38",
    ),
    (
        0x001f_e648,
        save_replay_hide_main_button_a,
        "OVScreenSaveReplay_v39",
    ),
    (
        0x001f_e6e8,
        save_replay_on_widget_action_a,
        "OVScreenSaveReplay_OnWidgetAction",
    ),
    (
        0x001f_e8f0,
        save_replay_on_child_event_a,
        "OVScreenSaveReplay_OnChildEvent",
    ),
    (0x0026_f980, replay_end_playback_a, "Replay_EndPlayback"),
    (
        0x0018_a298,
        options_sound_init_a,
        "cFEStateOptionsSound_Init",
    ),
    (
        0x0018_a3d8,
        options_sound_on_child_event_a,
        "cFEStateOptionsSound_OnChildEvent",
    ),
    (
        0x0018_a8d0,
        options_sound_on_widget_action_a,
        "cFEStateOptionsSound_OnWidgetAction",
    ),
    (
        0x0018_b380,
        options_sound_refresh_controls_a,
        "cFEStateOptionsSound_RefreshControls",
    ),
    (
        0x0018_bef8,
        options_sound_set_speaker_mode_a,
        "cFEStateOptionsSound_SetSpeakerMode",
    ),
];

// ---------------------------------------------------------------------------------------------
// Boundary tests: every candidate against its generated twin (the old body), with the callees
// faked at their override slots (a gated fake per callee) and vtable targets answered by the
// `miss` hook. Fixture range: 0x015c0000..0x015cf000 (control words, a state object, eight
// objects with eight vtables, the call journal, one big manager object); gate word 0x015cf000,
// magic 0x4e313708. Every word of a fixture object is a small integer, a pointer to another
// fixture object or zero (never a wild pointer), so a field chain the old body follows stays
// inside RAM; the fields a function really depends on are placed by its own setup.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, GAME_GP, Rng, fakes};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, T0, T1, T2, T3};
    use ssx3_game_base::gamemode::GameModeMan;
    use ssx3_game_base::replay::Replay;
    use ssx3_game_base::view_man::GameViewMan;

    const GATE: u32 = 0x015c_f000;
    const MAGIC: u32 = 0x4e31_3708;
    const AREA: u32 = 0x015c_0000;
    const SEED: u32 = AREA + 0x10;
    const CALL_COUNT: u32 = AREA + 0x14;
    const UNWIND_AT: u32 = AREA + 0x18;
    const RESULT: u32 = AREA + 0x20;
    /// A word the fakes read to answer (set by a setup).
    const KNOB: u32 = AREA + 0x40;
    /// The entry under test (the fakes of `TransitionIn` fold the owned text producers).
    const ENTRY: u32 = AREA + 0x50;
    const TRANSITION_IN: u32 = 0x001f_d320;
    const THIS: u32 = AREA + 0x1000; // a state object (0x1000 bytes)
    const OBJECTS: u32 = AREA + 0x2000; // eight objects of 0x400 bytes
    const VTABLES: u32 = AREA + 0x4000; // eight vtables of 0x300 bytes
    const JOURNAL: u32 = AREA + 0x5800; // 0x20 bytes per fake call
    const EXTRA: u32 = AREA + 0x6800; // 0x1000 bytes of fixture words
    /// The index manager, the audio system or the memory-card manager (one per test; 0x6400 bytes).
    const BIG: u32 = AREA + 0x7800;
    const MANAGER: u32 = BIG;
    const MAX_CALLS: u32 = 128;
    /// `TransitionIn` fixtures (inside `EXTRA`): the statistics object, the ASCII strings the
    /// back end answers and the wide strings the localisation getter answers.
    const STATS_OBJ: u32 = EXTRA;
    const ASCII_POOL: u32 = EXTRA + 0x200;
    const WIDE_POOL: u32 = EXTRA + 0x400;
    const FAKE_BASE: u32 = fakes::FAKE;

    /// An independent pseudo-random digit `< n` for choice `k` of fixture `seed`.
    fn digit(seed: u32, k: u32, n: usize) -> usize {
        (fakes::mix((seed as u64) << 8 | k as u64) % n as u64) as usize
    }

    fn sel<T: Copy>(seed: u32, k: u32, list: &[T]) -> T {
        list[digit(seed, k, list.len())]
    }

    fn pick(h: u64, pool: &[u64]) -> u64 {
        pool[(h >> 20) as usize % pool.len()]
    }

    /// A pointer register: mostly canonical, sometimes with noncanonical upper words.
    fn wide(address: u32, seed: u32, k: u32) -> u64 {
        match digit(seed, k, 4) {
            0 | 1 => sx(address),
            2 => 0x1234_5678_0000_0000 | address as u64,
            _ => 0xffff_ffff_0000_0000 | address as u64,
        }
    }

    fn obj(k: u32) -> u32 {
        OBJECTS + 0x400 * (k % 8)
    }

    fn vtable(k: u32) -> u32 {
        VTABLES + 0x300 * (k % 8)
    }

    /// The fake string hash (of the address of a constant string).
    fn hash_of(address: u32) -> u64 {
        sx((fakes::mix(address as u64 ^ 0x5bd1_e995) as u32) | 0x100)
    }

    fn jw(c: &mut Cpu, n: u32, i: u32, value: u32) {
        c.bus.write32(JOURNAL + 0x20 * n + 4 * i, value);
    }

    fn set_arg(c: &mut Cpu, index: usize, value: u64) {
        c.g[[A0, A1, A2, A3, T0, T1, T2, T3][index]][0] = value;
    }

    /// A fixture word that is safe to follow: zero, a small integer (either sign), or a pointer
    /// to a fixture object.
    fn word(r: &mut Rng) -> u32 {
        match r.next_u32() % 8 {
            0 | 1 => 0,
            2 => r.next_u32() % 300,
            3 => (r.next_u32() % 9).wrapping_sub(4),
            4 | 5 | 6 => obj(r.next_u32()) + 4 * (r.next_u32() % 4),
            _ => 1 + r.next_u32() % 2,
        }
    }

    fn fill_words(c: &mut Cpu, r: &mut Rng, address: u32, bytes: u32) {
        for off in (0..bytes).step_by(4) {
            let value = word(r);
            c.bus.write32(address + off, value);
        }
    }

    /// Eight objects (a pointer to an object at `+0`, vtable pointers at `+4` and `+8`, safe
    /// words elsewhere) and eight vtables whose every slot is `{ delta, 0, fake target }`.
    fn objects(c: &mut Cpu, r: &mut Rng) {
        for k in 0..8 {
            fill_words(c, r, obj(k), 0x400);
            let first = obj(r.next_u32());
            c.bus.write32(obj(k), first);
            c.bus.write32(obj(k) + 4, vtable(r.next_u32()));
            c.bus.write32(obj(k) + 8, vtable(k));
            for slot in (0..0x300).step_by(8) {
                let delta = [0u16, 0, 4, 8, 0xfffc, 0xfff8, 0x10][(r.next_u32() % 7) as usize];
                c.bus.write16(vtable(k) + slot, delta);
                c.bus.write16(vtable(k) + slot + 2, 0);
                c.bus
                    .write32(vtable(k) + slot + 4, FAKE_BASE + 0x10 * (slot / 8));
            }
        }
    }

    /// What a callee may change behind the caller's back (live reloads must see it).
    fn mutate(c: &mut Cpu, h: u64) {
        match (h >> 56) % 6 {
            0 => difftest::store32(c, THIS + 4 * ((h >> 8) as u32 % 0x400), word_of(h)),
            1 => c.bus.write32(
                obj((h >> 12) as u32) + 4 * ((h >> 20) as u32 % 0x100),
                word_of(h),
            ),
            _ => {}
        }
    }

    fn word_of(h: u64) -> u32 {
        match (h >> 40) % 5 {
            0 => 0,
            1 => 1,
            2 => (h >> 44) as u32 % 300,
            _ => obj((h >> 44) as u32),
        }
    }

    fn fake(c: &mut Cpu, target: u32) {
        // `TransitionIn` owns its text producers: the old side runs the real `UStr_FromAscii_2`
        // and `UStr_Sprintf` unrecorded (their effects stay in the RAM diff, in the stack window).
        if c.bus.read32(ENTRY) == TRANSITION_IN {
            match target {
                0x002c_2540 => {
                    return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
                }
                0x002c_26d0 => {
                    return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
                }
                _ => {}
            }
        }
        // `RefreshControls` and `OVScreenBEOptions_Init` own the list lookup and the selection
        // (`list_box_find_value`, `list_box_set_selection`): the old side runs the real routines
        // unrecorded.
        let entry = c.bus.read32(ENTRY);
        if matches!(entry, OPTIONS_SOUND_REFRESH_CONTROLS | PAUSE_BEO_INIT) {
            match target {
                0x0039_a768 => {
                    return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
                }
                0x0039_a7a8 => {
                    return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
                }
                _ => {}
            }
        }
        // `OVScreenBEOptions_Init` formats the camera captions natively: the old side runs the
        // real `UStr_Sprintf` unrecorded (the lent text is compared by content, see `observe`).
        if entry == PAUSE_BEO_INIT && target == 0x002c_26d0 {
            return fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
        }
        // `OVScreenSaveReplay_v26` takes the device text from the owned core.
        if entry == PAUSE_SR_V26 && target == MC_GET_CARD_ERROR_TEXT {
            return card_error_text_stand_in(c);
        }
        // `cVoipMan_GetStatus` is an owned core: the typed side calls its RPC (0x3f6ba0) with a
        // lent pair, so the old side's call is turned into that RPC call (or none when the
        // manager is not connected).
        if matches!(entry, PAUSE_BEO_INIT | PAUSE_BEO_ACTION) && target == 0x0026_6f90 {
            let ra = c.g[RA][0] as u32;
            if let Some(trace) = ssx3_ee_rt::prof::trace::pop_last() {
                assert!(trace.ra == ra, "the last recorded call is not GetStatus's");
            }
            if c.lw(c.g[A0][0] as u32) == 0 {
                c.g[RA][0] = sx(ra);
                c.pc = ra;
                return;
            }
            c.g[A0][0] = c.g[A1][0];
            c.g[A1][0] = c.g[A2][0];
            // The typed side's RPC call runs through its generated entry, which the trace
            // records besides the fake's own log: record the stand-in's call the same way.
            ssx3_ee_rt::prof::enter(c, 0x003f_6ba0);
            return fake(c, 0x003f_6ba0);
        }
        if folded(c, target) {
            return;
        }
        let n = c.bus.read32(CALL_COUNT);
        assert!(n < MAX_CALLS, "unbounded front-end fixture");
        c.bus.write32(CALL_COUNT, n + 1);
        let regs = [
            c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0], c.g[T1][0], c.g[T2][0],
            c.g[T3][0],
        ];
        fakes::fake_call(c, target);
        observe(c, target, n, regs);
        // The callees that take a fifth..eighth argument record it: the oracle does not compare it.
        for &lane in t_reads(target) {
            let value = regs[4 + lane];
            jw(c, n, 2 * lane as u32, value as u32);
            jw(c, n, 2 * lane as u32 + 1, (value >> 32) as u32);
        }
        let seed = c.bus.read32(SEED) as u64;
        let h = fakes::mix(seed << 40 ^ (n as u64) << 20 ^ target as u64);
        if entry == PAUSE_SR_V26 && target == FAKE_BASE + 0x400 && in_stack(regs[1]) {
            // The card's status text slot (`+0x200`) fills the buffer it is lent: a short text
            // of the call's hash. (Without it the old body shows the device text it left in the
            // same frame buffer, which the typed side's fresh buffer does not hold.)
            let text = regs[1] as u32;
            let len = (h >> 12) as u32 % 5;
            for i in 0..len {
                c.sh(text + 2 * i, 0x30 + ((h >> (16 + 4 * i)) & 0xf));
            }
            c.sh(text + 2 * len, 0);
        }
        let value = answer(c, target, n, h, regs);
        if target == 0x003f_6ba0 && matches!(entry, PAUSE_BEO_INIT | PAUSE_BEO_ACTION) {
            // The status pair the RPC writes: below, at and above the talk slider's tenth.
            let levels = [0, 5, 9, 10, 11, 25, 0xffff_fff0, 100];
            c.sw(regs[0] as u32, levels[(h >> 20) as usize % 8]);
            c.sw(regs[1] as u32, levels[(h >> 32) as usize % 8]);
        }
        if n % 3 == 1 {
            if c.bus.read32(ENTRY) == TRANSITION_IN {
                // Only the state object changes: the localisation chain and the statistics must
                // stay well-formed text.
                if (h >> 56) % 6 == 0 {
                    c.bus
                        .write32(THIS + 4 * ((h >> 8) as u32 % 0x400), word_of(h));
                }
            } else if pause_entry(c.bus.read32(ENTRY)) {
                mutate_pause(c, h);
            } else {
                mutate(c, h);
            }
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
            fake_0012b340,
            ssx3_ee::s00::OVERRIDE_0012B340,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0012_b340
        ),
        (
            fake_00144be0,
            ssx3_ee::s01::OVERRIDE_00144BE0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_4be0
        ),
        (
            fake_00144bf0,
            ssx3_ee::s01::OVERRIDE_00144BF0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_4bf0
        ),
        (
            fake_00145750,
            ssx3_ee::s01::OVERRIDE_00145750,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_5750
        ),
        (
            fake_00146a70,
            ssx3_ee::s01::OVERRIDE_00146A70,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_6a70
        ),
        (
            fake_00146e98,
            ssx3_ee::s01::OVERRIDE_00146E98,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_6e98
        ),
        (
            fake_0014a080,
            ssx3_ee::s01::OVERRIDE_0014A080,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_a080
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
            fake_0014ee58,
            ssx3_ee::s01::OVERRIDE_0014EE58,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_ee58
        ),
        (
            fake_0014eec8,
            ssx3_ee::s01::OVERRIDE_0014EEC8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_eec8
        ),
        (
            fake_0014f458,
            ssx3_ee::s01::OVERRIDE_0014F458,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0014_f458
        ),
        (
            fake_00157310,
            ssx3_ee::s01::OVERRIDE_00157310,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0015_7310
        ),
        (
            fake_00157b08,
            ssx3_ee::s01::OVERRIDE_00157B08,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0015_7b08
        ),
        (
            fake_0015a478,
            ssx3_ee::s01::OVERRIDE_0015A478,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0015_a478
        ),
        (
            fake_00161ef0,
            ssx3_ee::s01::OVERRIDE_00161EF0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0016_1ef0
        ),
        (
            fake_0018b380,
            ssx3_ee::s02::OVERRIDE_0018B380,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0018_b380
        ),
        (
            fake_0018bef8,
            ssx3_ee::s02::OVERRIDE_0018BEF8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0018_bef8
        ),
        (
            fake_00194498,
            ssx3_ee::s02::OVERRIDE_00194498,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0019_4498
        ),
        (
            fake_0019cb60,
            ssx3_ee::s03::OVERRIDE_0019CB60,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0019_cb60
        ),
        (
            fake_001ceea0,
            ssx3_ee::s04::OVERRIDE_001CEEA0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_eea0
        ),
        (
            fake_001cfdd0,
            ssx3_ee::s04::OVERRIDE_001CFDD0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001c_fdd0
        ),
        (
            fake_001d5330,
            ssx3_ee::s04::OVERRIDE_001D5330,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_5330
        ),
        (
            fake_001d53b0,
            ssx3_ee::s04::OVERRIDE_001D53B0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_53b0
        ),
        (
            fake_001d5428,
            ssx3_ee::s04::OVERRIDE_001D5428,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_5428
        ),
        (
            fake_001d58b8,
            ssx3_ee::s04::OVERRIDE_001D58B8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_58b8
        ),
        (
            fake_001d8240,
            ssx3_ee::s04::OVERRIDE_001D8240,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_8240
        ),
        (
            fake_001d8700,
            ssx3_ee::s04::OVERRIDE_001D8700,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_8700
        ),
        (
            fake_001d97e0,
            ssx3_ee::s04::OVERRIDE_001D97E0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001d_97e0
        ),
        (
            fake_001faff8,
            ssx3_ee::s04::OVERRIDE_001FAFF8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001f_aff8
        ),
        (
            fake_001fb180,
            ssx3_ee::s04::OVERRIDE_001FB180,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001f_b180
        ),
        (
            fake_001fb218,
            ssx3_ee::s04::OVERRIDE_001FB218,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001f_b218
        ),
        (
            fake_001fb2b8,
            ssx3_ee::s04::OVERRIDE_001FB2B8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001f_b2b8
        ),
        (
            fake_001fb378,
            ssx3_ee::s04::OVERRIDE_001FB378,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001f_b378
        ),
        (
            fake_001fb458,
            ssx3_ee::s04::OVERRIDE_001FB458,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001f_b458
        ),
        (
            fake_001fb588,
            ssx3_ee::s04::OVERRIDE_001FB588,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001f_b588
        ),
        (
            fake_001fd190,
            ssx3_ee::s04::OVERRIDE_001FD190,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x001f_d190
        ),
        (
            fake_0020a1a8,
            ssx3_ee::s05::OVERRIDE_0020A1A8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0020_a1a8
        ),
        (
            fake_0020a380,
            ssx3_ee::s05::OVERRIDE_0020A380,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0020_a380
        ),
        (
            fake_0020e900,
            ssx3_ee::s05::OVERRIDE_0020E900,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0020_e900
        ),
        (
            fake_00211088,
            ssx3_ee::s05::OVERRIDE_00211088,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0021_1088
        ),
        (
            fake_00227f80,
            ssx3_ee::s05::OVERRIDE_00227F80,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0022_7f80
        ),
        (
            fake_00230488,
            ssx3_ee::s06::OVERRIDE_00230488,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0023_0488
        ),
        (
            fake_0023cae8,
            ssx3_ee::s06::OVERRIDE_0023CAE8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0023_cae8
        ),
        (
            fake_0023d570,
            ssx3_ee::s06::OVERRIDE_0023D570,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0023_d570
        ),
        (
            fake_00241710,
            ssx3_ee::s06::OVERRIDE_00241710,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0024_1710
        ),
        (
            fake_002583a8,
            ssx3_ee::s06::OVERRIDE_002583A8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0025_83a8
        ),
        (
            fake_00266e30,
            ssx3_ee::s07::OVERRIDE_00266E30,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_6e30
        ),
        (
            fake_00266e88,
            ssx3_ee::s07::OVERRIDE_00266E88,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_6e88
        ),
        (
            fake_00266f58,
            ssx3_ee::s07::OVERRIDE_00266F58,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_6f58
        ),
        (
            fake_003f6ba0,
            ssx3_ee::s14::OVERRIDE_003F6BA0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003f_6ba0
        ),
        (
            fake_00266f90,
            ssx3_ee::s07::OVERRIDE_00266F90,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_6f90
        ),
        (
            fake_0026eea0,
            ssx3_ee::s07::OVERRIDE_0026EEA0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_eea0
        ),
        (
            fake_0026ef80,
            ssx3_ee::s07::OVERRIDE_0026EF80,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_ef80
        ),
        (
            fake_0026f4a0,
            ssx3_ee::s07::OVERRIDE_0026F4A0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_f4a0
        ),
        (
            fake_0026f850,
            ssx3_ee::s07::OVERRIDE_0026F850,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_f850
        ),
        (
            fake_0026f8a0,
            ssx3_ee::s07::OVERRIDE_0026F8A0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0026_f8a0
        ),
        (
            fake_00270628,
            ssx3_ee::s07::OVERRIDE_00270628,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0027_0628
        ),
        (
            fake_00270ed8,
            ssx3_ee::s07::OVERRIDE_00270ED8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0027_0ed8
        ),
        (
            fake_00284bb0,
            ssx3_ee::s07::OVERRIDE_00284BB0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0028_4bb0
        ),
        (
            fake_00284c28,
            ssx3_ee::s07::OVERRIDE_00284C28,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0028_4c28
        ),
        (
            fake_00285fb0,
            ssx3_ee::s07::OVERRIDE_00285FB0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0028_5fb0
        ),
        (
            fake_00286200,
            ssx3_ee::s07::OVERRIDE_00286200,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0028_6200
        ),
        (
            fake_002872a8,
            ssx3_ee::s07::OVERRIDE_002872A8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0028_72a8
        ),
        (
            fake_00287410,
            ssx3_ee::s07::OVERRIDE_00287410,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0028_7410
        ),
        (
            fake_00287488,
            ssx3_ee::s07::OVERRIDE_00287488,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0028_7488
        ),
        (
            fake_00287520,
            ssx3_ee::s07::OVERRIDE_00287520,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0028_7520
        ),
        (
            fake_00287558,
            ssx3_ee::s07::OVERRIDE_00287558,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0028_7558
        ),
        (
            fake_002875d0,
            ssx3_ee::s07::OVERRIDE_002875D0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0028_75d0
        ),
        (
            fake_00287670,
            ssx3_ee::s07::OVERRIDE_00287670,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0028_7670
        ),
        (
            fake_002876a0,
            ssx3_ee::s07::OVERRIDE_002876A0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0028_76a0
        ),
        (
            fake_002876d0,
            ssx3_ee::s07::OVERRIDE_002876D0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0028_76d0
        ),
        (
            fake_00289dc0,
            ssx3_ee::s07::OVERRIDE_00289DC0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0028_9dc0
        ),
        (
            fake_0028b180,
            ssx3_ee::s07::OVERRIDE_0028B180,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0028_b180
        ),
        (
            fake_0028f2c0,
            ssx3_ee::s07::OVERRIDE_0028F2C0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0028_f2c0
        ),
        (
            fake_00294f78,
            ssx3_ee::s08::OVERRIDE_00294F78,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0029_4f78
        ),
        (
            fake_002c2540,
            ssx3_ee::s08::OVERRIDE_002C2540,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_2540
        ),
        (
            fake_002c26d0,
            ssx3_ee::s08::OVERRIDE_002C26D0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x002c_26d0
        ),
        (
            fake_00317670,
            ssx3_ee::s10::OVERRIDE_00317670,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_7670
        ),
        (
            fake_00317d70,
            ssx3_ee::s10::OVERRIDE_00317D70,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0031_7d70
        ),
        (
            fake_00397870,
            ssx3_ee::s13::OVERRIDE_00397870,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_7870
        ),
        (
            fake_00397cc0,
            ssx3_ee::s13::OVERRIDE_00397CC0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_7cc0
        ),
        (
            fake_0039a568,
            ssx3_ee::s13::OVERRIDE_0039A568,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_a568
        ),
        (
            fake_0039a670,
            ssx3_ee::s13::OVERRIDE_0039A670,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_a670
        ),
        (
            fake_0039a738,
            ssx3_ee::s13::OVERRIDE_0039A738,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_a738
        ),
        (
            fake_0039a768,
            ssx3_ee::s13::OVERRIDE_0039A768,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_a768
        ),
        (
            fake_0039a7a8,
            ssx3_ee::s13::OVERRIDE_0039A7A8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_a7a8
        ),
        (
            fake_0039b960,
            ssx3_ee::s13::OVERRIDE_0039B960,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_b960
        ),
        (
            fake_0039c778,
            ssx3_ee::s13::OVERRIDE_0039C778,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_c778
        ),
        (
            fake_0039c870,
            ssx3_ee::s13::OVERRIDE_0039C870,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_c870
        ),
        (
            fake_0039d860,
            ssx3_ee::s13::OVERRIDE_0039D860,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_d860
        ),
        (
            fake_0039e2a0,
            ssx3_ee::s13::OVERRIDE_0039E2A0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_e2a0
        ),
        (
            fake_0039e318,
            ssx3_ee::s13::OVERRIDE_0039E318,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_e318
        ),
        (
            fake_0039e390,
            ssx3_ee::s13::OVERRIDE_0039E390,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_e390
        ),
        (
            fake_0039e4c0,
            ssx3_ee::s13::OVERRIDE_0039E4C0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_e4c0
        ),
        (
            fake_0039e8b8,
            ssx3_ee::s13::OVERRIDE_0039E8B8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_e8b8
        ),
        (
            fake_0039e948,
            ssx3_ee::s13::OVERRIDE_0039E948,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_e948
        ),
        (
            fake_0039f190,
            ssx3_ee::s13::OVERRIDE_0039F190,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_f190
        ),
        (
            fake_0039f290,
            ssx3_ee::s13::OVERRIDE_0039F290,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_f290
        ),
        (
            fake_0039f320,
            ssx3_ee::s13::OVERRIDE_0039F320,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_f320
        ),
        (
            fake_0039f400,
            ssx3_ee::s13::OVERRIDE_0039F400,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_f400
        ),
        (
            fake_0039f718,
            ssx3_ee::s13::OVERRIDE_0039F718,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0039_f718
        ),
        (
            fake_003a0c50,
            ssx3_ee::s13::OVERRIDE_003A0C50,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_0c50
        ),
        (
            fake_003a0d00,
            ssx3_ee::s13::OVERRIDE_003A0D00,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_0d00
        ),
        (
            fake_003a0e90,
            ssx3_ee::s13::OVERRIDE_003A0E90,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_0e90
        ),
        (
            fake_003a1000,
            ssx3_ee::s13::OVERRIDE_003A1000,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003a_1000
        ),
        (
            fake_003e6448,
            ssx3_ee::s14::OVERRIDE_003E6448,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x003e_6448
        ),
        (
            fake_004139f8,
            ssx3_ee::s15::OVERRIDE_004139F8,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_39f8
        ),
        (
            fake_00416ce0,
            ssx3_ee::s15::OVERRIDE_00416CE0,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_6ce0
        ),
        (
            fake_00417828,
            ssx3_ee::s15::OVERRIDE_00417828,
            ssx3_game_base::difftest::fakes::deleted_body,
            0x0041_7828
        ),
    );

    /// The t-lanes (t0..t3 = 0..3) a callee really reads (the scanner's READ verdicts): the fake
    /// journals those into RAM, since the oracle log compares only a0..a3.
    fn t_reads(target: u32) -> &'static [usize] {
        match target {
            0x001c_eea0 => &[0],
            _ => &[],
        }
    }

    const SPRINTF: u32 = 0x0041_7828;
    const STRNCPY: u32 = 0x0041_6ce0;

    fn in_stack(pointer: u64) -> bool {
        (difftest::SP - 0x4000..difftest::SP).contains(&(pointer as u32))
    }

    /// Calls the typed side folds away (`sprintf` into a stack buffer, the `StrHash` of that
    /// buffer, `strncpy` into a stack buffer): the fake performs them without counting, journalling or logging them, so both
    /// sides see the same call sequence and the same hash of the real text.
    fn folded(c: &mut Cpu, target: u32) -> bool {
        let a0 = c.g[A0][0];
        if !in_stack(a0) {
            return false;
        }
        match target {
            STR_HASH => {
                let hash = crate::ui_boundaries::str_hash(c, a0 as u32);
                c.g[V0][0] = sx(hash);
            }
            SPRINTF => {
                // The only format of this unit: `"%dmemory card"`.
                let text = format!("{}memory card", c.g[A2][0] as u32 as i32);
                for (i, byte) in text.bytes().enumerate() {
                    c.bus.write8(a0 as u32 + i as u32, byte);
                }
                c.bus.write8(a0 as u32 + text.len() as u32, 0);
                c.g[V0][0] = text.len() as u64;
            }
            STRNCPY => {
                // `strncpy(dst, src, n)`: the text up to its terminator, zero-padded to `n` bytes.
                let (source, count) = (c.g[A1][0] as u32, c.g[A2][0] as u32);
                let mut ended = false;
                for i in 0..count.min(0x100) {
                    let byte = if ended {
                        0
                    } else {
                        c.bus.read8(source.wrapping_add(i))
                    };
                    ended |= byte == 0;
                    c.bus.write8(a0 as u32 + i, byte);
                }
                c.g[V0][0] = a0;
            }
            _ => return false,
        }
        c.pc = c.g[RA][0] as u32;
        true
    }

    /// What a fake records of the call (arguments the oracle log does not carry), and what the real
    /// callee would change in the caller's objects.
    fn observe(c: &mut Cpu, target: u32, n: u32, regs: [u64; 8]) {
        if matches!(target, UI_TEXT_SET_WIDE | UI_TEXT_SET_WIDE_WRAP)
            && matches!(
                c.bus.read32(ENTRY),
                TRANSITION_IN | PAUSE_BEO_INIT | PAUSE_SR_V26
            )
            && in_stack(regs[1])
        {
            // The lent text, by content (the buffer is stack scratch of either side).
            let mut hash = 0u64;
            for i in 0..0x200u32 {
                let unit = c.bus.read16((regs[1] as u32).wrapping_add(2 * i));
                if unit == 0 {
                    break;
                }
                hash = hash.wrapping_mul(0x1_0000_01b3) ^ unit as u64 ^ (i as u64) << 40;
            }
            jw(c, n, 0, hash as u32);
            jw(c, n, 1, (hash >> 32) as u32);
        }
        if target == REPLAY_RESTORE_RESUME_SNAPSHOT {
            // The snapshot restore may leave an instant replay running.
            let knob = c.bus.read32(KNOB);
            with_replay(c, regs[0] as u32, |r| r.instant_replay = knob & 1);
        }
        if matches!(
            target,
            REPLAY_RESTORE_GAME_CAMERAS | REPLAY_RESTORE_INSTANT_REPLAY_CAMERAS
        ) {
            // The state set last depends on the flag as the cameras leave it.
            with_replay(c, regs[0] as u32, |r| {
                r.end_replay = u32::from(r.end_replay == 0)
            });
        }
        if target == GALLERY_FIND_TEXTURE_BY_NAME {
            // The lent text: its characters up to the terminator (eight at most).
            let mut words = [0u32; 2];
            for i in 0..7u32 {
                let byte = c.bus.read8((regs[1] as u32).wrapping_add(i)) as u32;
                if byte == 0 {
                    break;
                }
                words[(i / 4) as usize] |= byte << (8 * (i % 4));
            }
            jw(c, n, 0, words[0]);
            jw(c, n, 1, words[1]);
        }
    }

    /// What a fake answers in `v0` (a whole register).
    fn answer(c: &mut Cpu, target: u32, n: u32, h: u64, regs: [u64; 8]) -> u64 {
        let [a0, a1, _a2, _a3, _t0, _t1, _t2, _t3] = regs;
        let _ = n;
        let knob = c.bus.read32(KNOB);
        if let Some(value) = pause_answer(c.bus.read32(ENTRY), target, h) {
            return value;
        }
        if c.bus.read32(ENTRY) == TRANSITION_IN {
            match target {
                // Short ASCII strings (the old buffers hold 23..31 characters).
                0x0014_4bf0 | 0x0014_eec8 | 0x0020_a1a8 => {
                    return sx(ASCII_POOL + 0x20 * ((h >> 24) as u32 % 6));
                }
                0x0014_4be0 => return pick(h, &[0xe, 0xf, 0x10, 0xe, 0x1_0000_000e, 5, 0x10, 0xf]),
                0x0014_6a70 | 0x0015_7b08 => return pick(h, &[0, 0, 1, 0x1_0000_0000, u64::MAX]),
                // The localisation getter: wide text with at most one `%s`.
                t if t == FAKE_BASE + 0x40 => {
                    return sx(WIDE_POOL + 0x40 * ((h >> 28) as u32 % 4));
                }
                _ => {}
            }
        }
        match target {
            STR_HASH if in_stack(a0) => sx(crate::ui_boundaries::str_hash(c, a0 as u32)),
            STR_HASH => hash_of(a0 as u32),
            EA_MEM_SET => {
                // The real EA_MemSet writes through its first argument: so does the fake (the
                // stores are compared, whichever side makes the call).
                let destination = a0 as u32;
                let value = a1 as u8;
                let count = regs[2] as u32;
                if count <= 0x2000 {
                    for i in 0..count {
                        c.bus.write8(destination.wrapping_add(i), value);
                    }
                }
                a0
            }
            AUDIO_GET_INSTANCE | MC_MANAGER_GET => sx(BIG),
            UI_CREATE_SCREEN => pick(h, &[0, sx(obj(1)), sx(obj(2)), sx(obj(3))]),
            UI_FIND_OBJECT => {
                if (h >> 30) % 8 == 0 {
                    0
                } else {
                    sx(obj((h >> 40) as u32))
                }
            }
            EA_MEM_ALLOC_NAMED => {
                if (h >> 33) % 10 == 0 {
                    0
                } else {
                    sx(obj((h >> 40) as u32))
                }
            }
            BE_TOY_COUNT => pick(
                h,
                &[0, 1, 3, 5, 12, 27, 28, u64::MAX, 0xffff_ffff_8000_0000],
            ),
            AUDIO_GET_MUSIC_VOLUME_LEVEL
            | AUDIO_GET_SFX_VOLUME_LEVEL
            | AUDIO_GET_SPEECH_VOLUME_LEVEL => pick(
                h,
                &[
                    0,
                    1,
                    5,
                    10,
                    15,
                    100,
                    0x7fff_ffff,
                    0xffff_ffff_ffff_fff0,
                    0x1_0000_0003,
                ],
            ),
            UI_LISTBOX_GET_SELECTED_VALUE => pick(h, &[0, 1, 2, 3, 4, 5, 0x1_0000_0000, u64::MAX]),
            UI_SCREEN_LOOKUP => pick(h, &[0xffff, 0xffff, 0x12345, 0, 7, 0x1_0000_ffff, u64::MAX]),
            // Virtual targets (the vtables point every slot at a fake address).
            t if (FAKE_BASE..FAKE_BASE + 0x1000).contains(&t) => {
                if knob != 0 && t == FAKE_BASE + 0x20 {
                    knob as u64 & 1
                } else {
                    pick(h, &[0, 1, 1, 5, sx(obj((h >> 44) as u32)), 0x1_0000_0001])
                }
            }
            _ => sx(obj((h >> 40) as u32)),
        }
    }

    // ----- the pause-menu screens (`OVScreenBEOptions_Init`, `_OnWidgetAction`,
    // `OVScreenSaveReplay_v26`) ------------------------------------------------------------------

    const PAUSE_BEO_INIT: u32 = 0x001f_9188;
    const PAUSE_BEO_ACTION: u32 = 0x001f_a238;
    const PAUSE_SR_V26: u32 = 0x001f_df40;
    const MC_GET_CARD_ERROR_TEXT: u32 = 0x0024_1710;

    fn pause_entry(entry: u32) -> bool {
        matches!(entry, PAUSE_BEO_INIT | PAUSE_BEO_ACTION | PAUSE_SR_V26)
    }

    /// What a callee changes behind these screens' back: the card state word of the screen, the
    /// manager's selected device, the options word. (The object words stay: the screens follow
    /// vtables and the localisation chain through them.)
    fn mutate_pause(c: &mut Cpu, h: u64) {
        match (h >> 56) % 4 {
            0 => c.bus.write32(
                THIS + save_replay::MC_STATE,
                [3, 0, 1, 3][((h >> 8) % 4) as usize],
            ),
            1 => c.bus.write32(MANAGER + MC_DEVICE, ((h >> 12) % 5) as u32),
            2 => c.bus.write32(OPTIONS_WORD_0, (h >> 16) as u32),
            _ => {}
        }
    }

    /// The answers of the callees the pause-menu screens branch on (`None`: the generic answer).
    fn pause_answer(entry: u32, target: u32, h: u64) -> Option<u64> {
        let slot = |bytes: u32| FAKE_BASE + 0x10 * (bytes / 8);
        if !pause_entry(entry) {
            return None;
        }
        // The localisation getter (slot 4 of the locale's table): wide text.
        if target == FAKE_BASE + 0x40 && entry != PAUSE_BEO_ACTION {
            // (Now and then none, which the options screen checks for.)
            if entry == PAUSE_BEO_INIT && (h >> 33).is_multiple_of(8) {
                return Some(0);
            }
            return Some(sx(WIDE_POOL + 0x40 * ((h >> 28) as u32 % 4)));
        }
        if entry != PAUSE_SR_V26 {
            return None;
        }
        let value = match target {
            // The device queries answer -1 (nothing to show), other values, and a word that is -1
            // only in its low half.
            0x001d_97e0 => pick(
                h,
                &[
                    u64::MAX,
                    0,
                    1,
                    0xffff_ffff,
                    u64::MAX,
                    sx(obj((h >> 40) as u32)),
                ],
            ),
            t if t == slot(CARD_SLOT_UNUSABLE) || t == slot(CARD_SLOT_DAMAGED) => {
                pick(h, &[0, 0, 0, 1, 0x1_0000_0000])
            }
            t if t == slot(CARD_CAN_SAVE) => pick(h, &[1, 1, 1, 0, 0x1_0000_0000]),
            t if t == slot(CARD_DEVICE_USABLE) => pick(h, &[1, 0, 1, 1, 0x1_0000_0000]),
            t if t == slot(CARD_HAS_CARD_ICON) => pick(h, &[1, 1, 1, 0, 5]),
            t if t == slot(SRV_STATE_SHOWN) => pick(h, &[1, 1, 1, 0, 0x1_0000_0000]),
            _ => return None,
        };
        Some(value)
    }

    /// The old side's `MCManager_GetCardErrorText(manager, slot, dst)`: the typed side asks the
    /// owned core instead (its card, name and locale calls are logged alike), so the old side runs
    /// the same core here, stores the text where the real routine would, and the call itself
    /// leaves the log (as [`fakes::fold`] does for a folded producer).
    fn card_error_text_stand_in(c: &mut Cpu) {
        let ra = c.g[RA][0] as u32;
        if let Some(entry) = ssx3_ee_rt::prof::trace::pop_last() {
            assert!(
                entry.ra == ra,
                "the last recorded call (ra {:#x}) is not the stand-in's (ra {ra:#x})",
                entry.ra
            );
        }
        let (manager, slot, dst) = (c.g[A0][0] as u32, c.g[A1][0] as u32, c.g[A2][0] as u32);
        let Ok(text) = ssx3_game_movie::movieplayer::get_card_error_text_value(c, manager, slot)
        else {
            return;
        };
        if let Some(text) = text {
            for (i, unit) in text.iter().enumerate() {
                c.sh(dst + 2 * i as u32, u64::from(*unit));
            }
            c.sh(dst + 2 * text.len() as u32, 0);
        }
        c.g[RA][0] = sx(ra);
        c.pc = ra;
    }

    fn put(c: &mut Cpu, address: u32, value: u32) {
        c.bus.write32(address, value);
    }

    fn gpw(c: &mut Cpu, offset: i32, value: u32) {
        c.bus.write32((GAME_GP as i32 + offset) as u32, value);
    }

    /// The globals the screens reach through `gp`: the application with its game, replay and
    /// rider objects, the pause-menu description, the clock owner, the game-mode stack.
    fn common_world(c: &mut Cpu, seed: u32, r: &mut Rng) {
        gpw(c, GP_APP, obj(0));
        put(c, obj(0) + 0x84, obj(1));
        put(c, obj(0) + 0x78, obj(2));
        put(c, obj(1) + 0x28, obj(3));
        put(c, obj(1) + 0xc, obj(4));
        put(c, obj(1) + 0x200, obj(5));
        gpw(c, GP_PAUSE_MENU, if seed % 9 == 0 { 0 } else { obj(6) });
        gpw(c, 0x2a74, obj(7));
        gpw(c, -0xc8, obj(2));
        gpw(c, GP_ADVANCED, sel(seed, 70, &[0, 1, 1, 2]));
        gpw(c, -0x69c, sel(seed, 71, &[1, 2, 3, 5]));
        for i in 0..8 {
            put(c, MODE_STACK + 4 * i, r.next_u32() % 6);
        }
        c.bus.write16(SCREEN_ID_SOURCE, r.next_u32() as u16);
        put(c, OPTIONS_WORD_0, r.next_u32());
        c.bus.write8(
            HISCORE_MODE,
            sel(seed, 72, &[0u8, 5, 1, 2, 3, 4, 6, 7, 0xff, 0x80]),
        );
        put(c, OPTIONS_WORD, sel(seed, 73, &[0, 1]));
        c.bus.write8(
            OPTIONS_BYTES + OPTIONS_BYTE_LOCK,
            sel(seed, 74, &[0u8, 2, 2, 1, 3]),
        );
        c.bus.write8(
            OPTIONS_BYTES + OPTIONS_BYTE_MODE,
            sel(seed, 75, &[0u8, 4, 4, 5, 1]),
        );
        // The state object's engine and screen.
        put(c, THIS + STATE_ENGINE, obj(2));
        put(
            c,
            THIS + STATE_SCREEN,
            if seed % 11 == 0 { 0 } else { obj(1) },
        );
    }

    /// The machine every fixture starts from: scrambled registers, the game image (jump tables,
    /// strings), the fakes armed, a zeroed stack window, a state object and sixteen objects.
    fn base(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = fakes::machine(c, seed, 0x4e31_3708_0000_0000 ^ entry as u64, 0);
        difftest::elf_image(c);
        if entry == 0x001f_d320 {
            difftest::put_c_str(c, RP_FORMAT_TIME, "%s %s");
            difftest::put_c_str(c, RP_FORMAT_SCORE, "%s %d");
            difftest::put_c_str(c, RP_FORMAT_RACE, "%s - %s");
            difftest::put_c_str(c, RP_FORMAT_JAM, "%s - Run");
            c.bus.write32(0x0049_dbb0, (1.0f32 / 60.0).to_bits());
            for mode in 4..12 {
                let target = match mode {
                    4 => 0x001f_d6ac,
                    5 => 0x001f_d794,
                    6..=8 => 0x001f_d8c0,
                    _ => 0x001f_da18,
                };
                c.bus.write32(0x0047_00c0 + (mode - 4) * 4, target);
            }
        }
        install_fakes();
        c.hooks.miss = miss;
        c.bus.write32(GATE, MAGIC);
        c.pc = entry;
        c.bus.write32(SEED, seed ^ entry);
        c.bus.write32(CALL_COUNT, 0);
        c.bus.write32(ENTRY, entry);
        c.bus.write32(
            UNWIND_AT,
            if seed >= 240 {
                fakes::late_stop(seed)
            } else if seed % 4 != 3 {
                u32::MAX
            } else {
                (seed / 4) % 12
            },
        );
        // Words the old body reads from its own frame but never writes: both sides read zero.
        for off in (0..0x1000).step_by(4) {
            c.bus.write32(difftest::SP - 0x1000 + off, 0);
        }
        fill_words(c, &mut r, THIS, 0x1000);
        objects(c, &mut r);
        r
    }

    type Setup = fn(&mut Cpu, u32, u32);

    fn run(entry: u32, typed: GuestFn, seeds: u32, setup: Setup) {
        fakes::boundary(typed, seeds, &|c, seed| setup(c, seed, entry));
    }

    // Functions that call nothing (the oracle demands fake calls from the others).
    fn run_leaf(entry: u32, typed: GuestFn, seeds: u32, setup: Setup) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| setup(c, seed, entry),
            fakes::kernel_map,
            &[],
        );
    }

    macro_rules! boundary_test {
        ($name:ident, $entry:expr, $old:path, $adapter:path, $seeds:expr, $setup:path) => {
            #[test]
            fn $name() {
                run($entry, $adapter, $seeds, $setup);
            }
        };
        ($name:ident, $entry:expr, $old:path, $adapter:path, $seeds:expr, $setup:path, result) => {
            #[test]
            fn $name() {
                fn typed(c: &mut Cpu) {
                    $adapter(c);
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
                run($entry, typed, $seeds, $setup);
            }
        };
    }

    macro_rules! leaf_test {
        ($name:ident, $entry:expr, $old:path, $adapter:path, $seeds:expr, $setup:path) => {
            #[test]
            fn $name() {
                run_leaf($entry, $old, $adapter, $seeds, $setup);
            }
        };
        ($name:ident, $entry:expr, $old:path, $adapter:path, $seeds:expr, $setup:path, result) => {
            #[test]
            fn $name() {
                fn typed(c: &mut Cpu) {
                    $adapter(c);
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
                run_leaf($entry, typed, $seeds, $setup);
            }
        };
    }

    // ----- BoltFileIndexManager ------------------------------------------------------------

    /// The index manager's private node helpers: replaced by plain Rust calls in the typed
    /// bodies, so their records leave the old body's call log (the real old helpers still run,
    /// and their effects are compared through RAM).
    const BOLT_INTERNAL: [u32; 6] = [
        0x0019_c880,
        0x0019_c8d0,
        0x0019_c8f8,
        0x0019_c920,
        0x0019_c938,
        0x0019_ca70,
    ];

    fn bolt_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if BOLT_INTERNAL.contains(&(r[0] as u32)) {
            fakes::Map::Drop(0)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    fn run_bolt(entry: u32, typed: GuestFn, seeds: u32) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| bolt_setup(c, seed, entry),
            bolt_map,
            &[],
        );
    }

    macro_rules! bolt_test {
        ($name:ident, $entry:expr, $old:path, $adapter:path, $seeds:expr) => {
            #[test]
            fn $name() {
                fn typed(c: &mut Cpu) {
                    $adapter(c);
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
                run_bolt($entry, typed, $seeds);
            }
        };
    }

    fn node_address(index: u32) -> u32 {
        MANAGER + 0x10 * index
    }

    /// A well-formed manager: every node free (a random permutation), then `count` of them taken
    /// into bucket chains by random keys (`part << 16 | low`, the bucket the key's remainder
    /// picks), with random masks and file slots.
    fn bolt_manager(c: &mut Cpu, seed: u32, r: &mut Rng) -> Vec<(u32, u32)> {
        let mut order: Vec<u32> = (0..400).collect();
        for i in (1..order.len()).rev() {
            let j = (r.next_u32() as usize) % (i + 1);
            order.swap(i, j);
        }
        for off in (0..0x1f44).step_by(4) {
            c.bus.write32(MANAGER + off, 0xffff_ffff);
        }
        let taken = match seed % 6 {
            0 => 0,
            1 => 400,
            _ => (r.next_u32() % 90) as usize,
        };
        // The free list: the nodes after `taken`, in order.
        let free = &order[taken..];
        for (i, &index) in free.iter().enumerate() {
            let prev = if i == 0 { 0xffff } else { free[i - 1] as u16 };
            let next = if i + 1 == free.len() {
                0xffff
            } else {
                free[i + 1] as u16
            };
            c.bus.write16(node_address(index) + bolt::PREV, prev);
            c.bus.write16(node_address(index) + bolt::NEXT, next);
        }
        c.bus.write32(
            MANAGER + bolt::FREE_HEAD,
            if free.is_empty() {
                0
            } else {
                node_address(free[0])
            },
        );
        for bucket in 0..400 {
            c.bus.write32(MANAGER + bolt::BUCKETS + 4 * bucket, 0);
        }
        // Taken nodes: keys with distinct values, appended to the chain of their bucket.
        let mut keys = Vec::new();
        let mut tails: Vec<Option<u32>> = vec![None; 400];
        for &index in &order[..taken] {
            let part = r.next_u32() % 0x7fff;
            let low = r.next_u32() % 0x10000;
            let key = part << 16 | low;
            // A third of the keys are forced into a few buckets, to make long chains.
            let key = if r.next_u32() % 3 == 0 {
                key / 400 * 400 + r.next_u32() % 3
            } else {
                key
            };
            let bucket = ((key as i32) % 400) as usize;
            let address = node_address(index);
            c.bus.write32(address + bolt::KEY, key);
            c.bus
                .write16(address + bolt::TEXTURE_MASK, r.next_u32() as u16);
            c.bus
                .write16(address + bolt::MODEL_MASK, r.next_u32() as u16);
            c.bus.write16(
                address + bolt::TEXTURE_SLOT,
                [0xffffu32, 0, 3, 100, 0x7fff, 0x8000][(r.next_u32() % 6) as usize] as u16,
            );
            c.bus.write16(
                address + bolt::MODEL_SLOT,
                [0xffffu32, 0, 7, 200, 0x7fff, 0x8001][(r.next_u32() % 6) as usize] as u16,
            );
            c.bus.write16(address + bolt::NEXT, 0xffff);
            match tails[bucket] {
                None => {
                    c.bus.write16(address + bolt::PREV, 0xffff);
                    c.bus
                        .write32(MANAGER + bolt::BUCKETS + 4 * bucket as u32, address);
                }
                Some(tail) => {
                    c.bus
                        .write16(address + bolt::PREV, ((tail - MANAGER) / 0x10) as u16);
                    c.bus
                        .write16(tail + bolt::NEXT, ((address - MANAGER) / 0x10) as u16);
                }
            }
            tails[bucket] = Some(address);
            keys.push((address, key));
        }
        keys
    }

    /// `(part, low)` of a key: an existing one (most of the time) or a fresh one.
    fn bolt_key(seed: u32, k: u32, keys: &[(u32, u32)]) -> (u64, u64) {
        if !keys.is_empty() && digit(seed, k, 5) < 3 {
            let key = keys[digit(seed, k + 1, keys.len())].1;
            (u64::from(key >> 16), u64::from(key & 0xffff))
        } else {
            let part = sel(
                seed,
                k + 2,
                &[0u64, 1, 7, 31, 32, 33, 0x1234, 0x7fff, 0x4000, 0x2000],
            );
            let low = sel(
                seed,
                k + 3,
                &[0u64, 1, 5, 399, 400, 0xffff, 0x1_0000_0000, 0x1234],
            );
            (part, low)
        }
    }

    fn bolt_setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = base(c, seed, entry);
        let keys = bolt_manager(c, seed, &mut r);
        let this = wide(MANAGER, seed, 1);
        let (part, low) = bolt_key(seed, 2, &keys);
        // A real node of the manager (or null, or a free one).
        let node = match digit(seed, 9, 8) {
            0 => 0,
            1 => u64::from(node_address(digit(seed, 10, 400) as u32)),
            _ if !keys.is_empty() => u64::from(keys[digit(seed, 11, keys.len())].0),
            _ => u64::from(node_address(digit(seed, 12, 400) as u32)),
        };
        let value = sel(
            seed,
            14,
            &[
                0u64,
                5,
                0x7fff,
                0x1_0000_0003,
                u64::MAX,
                u64::MAX,
                0xffff_ffff_ffff_fff0,
                0xffff_ffff_8000_0000,
                200,
                0x8000,
            ],
        );
        let wide_node = if node == 0 {
            0
        } else {
            wide(node as u32, seed, 15)
        };
        match entry {
            0x0019_c880 => set_arg(c, 0, this),
            0x0019_c8d0 | 0x0019_c8f8 | 0x0019_c920 | 0x0019_ca70 => {
                set_arg(c, 0, this);
                set_arg(c, 1, wide_node);
            }
            0x0019_c938 => {
                set_arg(c, 0, this);
                set_arg(c, 1, part);
                set_arg(c, 2, low);
                set_arg(c, 3, sel(seed, 16, &[0u64, 1, 2, 0x1_0000_0000, u64::MAX]));
            }
            0x0019_cb38 | 0x0019_cb60 => set_arg(c, 0, this),
            0x0019_cbe0 | 0x0019_cce8 => {
                set_arg(c, 0, this);
                set_arg(c, 1, part);
                set_arg(c, 2, low);
            }
            0x0019_cc30 | 0x0019_cd38 => {
                set_arg(c, 0, this);
                set_arg(c, 1, part);
                set_arg(c, 2, low);
                set_arg(c, 3, value);
            }
            _ => unreachable!("not a Bolt entry"),
        }
    }

    bolt_test!(
        bolt_alloc_node_boundary,
        0x0019_c880,
        ssx3_game_base::difftest::fakes::deleted_body,
        bolt_alloc_node_a,
        48
    );
    bolt_test!(
        bolt_get_prev_node_boundary,
        0x0019_c8d0,
        ssx3_game_base::difftest::fakes::deleted_body,
        bolt_get_prev_node_a,
        48
    );
    bolt_test!(
        bolt_get_next_node_boundary,
        0x0019_c8f8,
        ssx3_game_base::difftest::fakes::deleted_body,
        bolt_get_next_node_a,
        48
    );
    bolt_test!(
        bolt_node_index_boundary,
        0x0019_c920,
        ssx3_game_base::difftest::fakes::deleted_body,
        bolt_node_index_a,
        48
    );
    bolt_test!(
        bolt_find_node_boundary,
        0x0019_c938,
        ssx3_game_base::difftest::fakes::deleted_body,
        bolt_find_node_a,
        192
    );
    bolt_test!(
        bolt_free_node_boundary,
        0x0019_ca70,
        ssx3_game_base::difftest::fakes::deleted_body,
        bolt_free_node_a,
        192
    );
    boundary_test!(
        bolt_ctor_boundary,
        0x0019_cb38,
        ssx3_game_base::difftest::fakes::deleted_body,
        bolt_ctor_a,
        24,
        bolt_setup,
        result
    );
    boundary_test!(
        bolt_reset_boundary,
        0x0019_cb60,
        ssx3_game_base::difftest::fakes::deleted_body,
        bolt_reset_a,
        24,
        bolt_setup,
        result
    );
    bolt_test!(
        bolt_get_model_slot_boundary,
        0x0019_cbe0,
        ssx3_game_base::difftest::fakes::deleted_body,
        bolt_get_model_slot_a,
        192
    );
    bolt_test!(
        bolt_set_model_slot_boundary,
        0x0019_cc30,
        ssx3_game_base::difftest::fakes::deleted_body,
        bolt_set_model_slot_a,
        256
    );
    bolt_test!(
        bolt_get_texture_slot_boundary,
        0x0019_cce8,
        ssx3_game_base::difftest::fakes::deleted_body,
        bolt_get_texture_slot_a,
        192
    );
    bolt_test!(
        bolt_set_texture_slot_boundary,
        0x0019_cd38,
        ssx3_game_base::difftest::fakes::deleted_body,
        bolt_set_texture_slot_a,
        256
    );

    // ----- constructors, destructors and the small virtual stubs ----------------------------

    fn simple_setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = base(c, seed, entry);
        c.bus.write16(SCREEN_ID_SOURCE, r.next_u32() as u16);
        let flag = (GAME_GP as i32 - 0x1c1c) as u32;
        c.bus.write32(flag, r.next_u32());
        set_arg(c, 0, wide(THIS, seed, 1));
        set_arg(
            c,
            1,
            sel(
                seed,
                2,
                &[0, 1, 2, 0x1_0000_0001, u64::MAX, sx(obj(seed)), 0x8000_0000],
            ),
        );
        set_arg(
            c,
            2,
            sel(
                seed,
                3,
                &[
                    0,
                    1,
                    4,
                    6,
                    9,
                    0x100,
                    0x1_0000_0000,
                    0x1_0000_0006,
                    u64::MAX,
                    sx(obj(seed + 3)),
                    0x8000_0000,
                ],
            ),
        );
        set_arg(
            c,
            3,
            sel(
                seed,
                4,
                &[0, 1, 0x1234, 0x1_0000_0000, u64::MAX, sx(obj(seed + 5))],
            ),
        );
    }

    boundary_test!(
        hiscore_ctor_boundary,
        0x0021_d070,
        ssx3_game_base::difftest::fakes::deleted_body,
        hiscore_ctor_a,
        24,
        simple_setup,
        result
    );
    boundary_test!(
        hiscore_ctor_2_boundary,
        0x0021_d0d0,
        ssx3_game_base::difftest::fakes::deleted_body,
        hiscore_ctor_2_a,
        24,
        simple_setup,
        result
    );
    boundary_test!(
        hiscore_dtor_boundary,
        0x0021_d138,
        ssx3_game_base::difftest::fakes::deleted_body,
        hiscore_dtor_a,
        24,
        simple_setup
    );
    boundary_test!(
        be_options_dtor_boundary,
        0x0022_1bf0,
        ssx3_game_base::difftest::fakes::deleted_body,
        be_options_dtor_a,
        24,
        simple_setup
    );
    boundary_test!(
        be_options_ctor_boundary,
        0x0022_1c18,
        ssx3_game_base::difftest::fakes::deleted_body,
        be_options_ctor_a,
        24,
        simple_setup,
        result
    );
    boundary_test!(
        in_game_error_ctor_boundary,
        0x0022_1c80,
        ssx3_game_base::difftest::fakes::deleted_body,
        in_game_error_ctor_a,
        24,
        simple_setup,
        result
    );
    boundary_test!(
        in_game_error_ctor_2_boundary,
        0x0022_1ce0,
        ssx3_game_base::difftest::fakes::deleted_body,
        in_game_error_ctor_2_a,
        24,
        simple_setup,
        result
    );
    boundary_test!(
        in_game_error_dtor_boundary,
        0x0022_1d58,
        ssx3_game_base::difftest::fakes::deleted_body,
        in_game_error_dtor_a,
        24,
        simple_setup
    );
    leaf_test!(
        in_game_error_v13_boundary,
        0x0022_1d80,
        ssx3_game_base::difftest::fakes::deleted_body,
        in_game_error_v13_a,
        16,
        simple_setup,
        result
    );
    leaf_test!(
        in_game_error_transition_in_boundary,
        0x001f_af08,
        ssx3_game_base::difftest::fakes::deleted_body,
        in_game_error_transition_in_a,
        16,
        simple_setup,
        result
    );
    boundary_test!(
        rival_pre_dtor_boundary,
        0x0022_1fa0,
        ssx3_game_base::difftest::fakes::deleted_body,
        rival_pre_dtor_a,
        24,
        simple_setup
    );
    boundary_test!(
        rival_pre_ctor_boundary,
        0x0022_1fc8,
        ssx3_game_base::difftest::fakes::deleted_body,
        rival_pre_ctor_a,
        24,
        simple_setup,
        result
    );
    boundary_test!(
        save_replay_dtor_boundary,
        0x0022_2030,
        ssx3_game_base::difftest::fakes::deleted_body,
        save_replay_dtor_a,
        24,
        simple_setup
    );
    boundary_test!(
        save_replay_ctor_2_boundary,
        0x0022_2058,
        ssx3_game_base::difftest::fakes::deleted_body,
        save_replay_ctor_2_a,
        24,
        simple_setup,
        result
    );
    boundary_test!(
        save_replay_ctor_boundary,
        0x001f_dbf0,
        ssx3_game_base::difftest::fakes::deleted_body,
        save_replay_ctor_a,
        24,
        simple_setup,
        result
    );
    boundary_test!(
        options_sound_ctor_boundary,
        0x0018_a258,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_sound_ctor_a,
        24,
        simple_setup,
        result
    );
    boundary_test!(
        options_sound_ctor_2_boundary,
        0x001d_dfb0,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_sound_ctor_2_a,
        24,
        simple_setup,
        result
    );
    boundary_test!(
        options_sound_dtor_boundary,
        0x001d_dfe8,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_sound_dtor_a,
        24,
        simple_setup
    );
    leaf_test!(
        options_sound_on_deactivate_boundary,
        0x001d_e010,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_sound_on_deactivate_a,
        16,
        simple_setup,
        result
    );
    boundary_test!(
        options_sound_on_activate_boundary,
        0x0018_a870,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_sound_on_activate_a,
        24,
        simple_setup,
        result
    );
    leaf_test!(
        options_sound_on_widget_notify_boundary,
        0x0018_a890,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_sound_on_widget_notify_a,
        48,
        simple_setup,
        result
    );
    leaf_test!(
        options_sound_v21_boundary,
        0x0018_a8c0,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_sound_v21_a,
        48,
        simple_setup,
        result
    );
    leaf_test!(
        be_options_v21_boundary,
        0x001f_ab08,
        ssx3_game_base::difftest::fakes::deleted_body,
        be_options_v21_a,
        48,
        simple_setup,
        result
    );
    leaf_test!(
        be_options_v22_boundary,
        0x001f_aaf0,
        ssx3_game_base::difftest::fakes::deleted_body,
        be_options_v22_a,
        48,
        simple_setup,
        result
    );

    // ----- the reward gallery toys, the hiscore list and the pause-menu screens ------------

    /// A word of the state object, from a pool.
    fn this_pool(c: &mut Cpu, seed: u32, k: u32, field: u32, pool: &[u32]) {
        put(c, THIS + field, sel(seed, k, pool));
    }

    fn arg_pool(c: &mut Cpu, seed: u32, k: u32, lane: usize, pool: &[u64]) {
        set_arg(c, lane, sel(seed, k, pool));
    }

    // The toys: a table of item records in EXTRA, each pointing at a short text.
    const TEXTS: [&str; 8] = ["", "a", "ab", "abc", "abcd", "abcdefgh", "xyz1234", "q"];

    fn toys_setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = base(c, seed, entry);
        common_world(c, seed, &mut r);
        for (j, text) in TEXTS.iter().enumerate() {
            let at = EXTRA + 0x200 + 0x10 * j as u32;
            for (i, byte) in text.bytes().enumerate() {
                c.bus.write8(at + i as u32, byte);
            }
            c.bus.write8(at + text.len() as u32, 0);
            put(c, EXTRA + 0x10 * j as u32 + toys::RECORD_NAME, at);
        }
        for slot in 0..toys::ITEM_SLOTS {
            put(
                c,
                THIS + toys::ITEMS + 4 * slot,
                EXTRA + 0x10 * (r.next_u32() % 8),
            );
        }
        put(c, THIS + toys::ITEM_COUNT, sel(seed, 80, &[0, 3, 27]));
        let this = wide(THIS, seed, 1);
        set_arg(c, 0, this);
        match entry {
            0x001d_1790 => {
                arg_pool(c, seed, 81, 1, &[0, 1, 0x1_0000_0001, u64::MAX, 77]);
                arg_pool(
                    c,
                    seed,
                    82,
                    2,
                    &[0, 1, 0x7f, 0x80, 0xff, 0x1234_5681, u64::MAX, 0x1_0000_0003],
                );
                arg_pool(c, seed, 83, 3, &[0, 5, 0x1_0000_0000, u64::MAX]);
            }
            0x001d_1808 => arg_pool(
                c,
                seed,
                84,
                1,
                &[0, 1, 5, 7, 27, 28, 30, 0x1_0000_0003, 0xffff_ffff, u64::MAX],
            ),
            _ => {}
        }
    }

    boundary_test!(
        toys_ctor_boundary,
        0x001d_1790,
        ssx3_game_base::difftest::fakes::deleted_body,
        toys_ctor_a,
        32,
        toys_setup,
        result
    );
    leaf_test!(
        toys_get_icon_path_boundary,
        0x001d_17f8,
        ssx3_game_base::difftest::fakes::deleted_body,
        toys_get_icon_path_a,
        16,
        toys_setup,
        result
    );
    // The old body's `strncpy` of the item's icon name (a real callee) leaves the call log, the
    // typed body builds the five-byte text itself.
    #[test]
    fn toys_get_icon_id_boundary() {
        fn typed(c: &mut Cpu) {
            toys_get_icon_id_a(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fn map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
            let target = r[0] as u32;
            if target == 0x0041_6ce0 {
                // The folded `strncpy` (a real callee of the old body).
                fakes::Map::Drop(0)
            } else if target == GALLERY_FIND_TEXTURE_BY_NAME {
                // FindTextureByName reads only `a0` (the gallery) and `a1` (the text) and passes
                // them to its own `strcmp` (twin f_001cfdd0: no other argument register, no FPU
                // register is read); the stale `a2`/`a3`/`f12`/`f13` the old body leaves after its
                // real `strncpy` are projected out of the compared record on both sides.
                fakes::Map::As([r[0], r[1], r[2], 0, 0, 0, 0])
            } else {
                fakes::kernel_map(c, r)
            }
        }
        fakes::boundary_mapped(
            typed,
            32,
            &|c, seed| toys_setup(c, seed, 0x001d_1808),
            map,
            &[],
        );
    }
    boundary_test!(
        toys_init_buttons_boundary,
        0x001d_1858,
        ssx3_game_base::difftest::fakes::deleted_body,
        toys_init_buttons_a,
        32,
        toys_setup,
        result
    );
    leaf_test!(
        toys_clear_item_flags_boundary,
        0x001d_18f0,
        ssx3_game_base::difftest::fakes::deleted_body,
        toys_clear_item_flags_a,
        16,
        toys_setup,
        result
    );

    // The screens that start from a state object with an engine and a screen.
    fn screen_setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = base(c, seed, entry);
        common_world(c, seed, &mut r);
        put(c, KNOB, sel(seed, 90, &[0, 1, 2, 3]));
        let this = wide(THIS, seed, 1);
        set_arg(c, 0, this);
        let selected = if digit(seed, 91, 6) == 0 {
            0
        } else {
            wide(obj(seed + 1), seed, 92)
        };
        // The selected widget: a tag word the screen compares, a value word.
        let tag = [
            IGERR_CANCEL_GAME,
            IGERR_CONTINUE_GAME,
            BE_OPTIONS_SAVE_TAG,
            IGERR_CANCEL_BUTTON_BACK,
        ][digit(seed, 93, 4)];
        for k in 0..8 {
            let word = [
                hash_of(BE_OPTIONS_SAVE_TAG) as u32,
                hash_of(IGERR_CANCEL_GAME) as u32,
                hash_of(IGERR_CONTINUE_GAME) as u32,
                r.next_u32(),
            ][digit(seed, 120 + k, 4)];
            put(c, obj(k) + 0x38, word);
        }
        let widget_obj = obj(seed + 1);
        put(c, widget_obj + 0x38, hash_of(tag) as u32);
        put(
            c,
            widget_obj + widget::VALUE,
            sel(seed, 94, &[0, 1, 1, 2, 4, 4, 5, 0xffff_ffff]),
        );
        let event = sel(
            seed,
            95,
            &[
                1,
                5,
                5,
                4,
                0,
                6,
                7,
                9,
                8,
                0x1_0000_0001,
                0x1_0000_0005,
                u64::MAX,
            ],
        );
        match entry {
            // OnWidgetAction (this, widget, event) of Hiscore, InGameError, RivalPre.
            0x001e_9130 | 0x001f_b0c0 | 0x001f_db88 | 0x001f_e6e8 => {
                set_arg(c, 1, selected);
                set_arg(c, 2, event);
            }
            0x001f_b2b8 => set_arg(c, 1, wide(obj(seed + 1), seed, 92)),
            0x001f_aa78 | 0x001f_db78 => {
                // OnWidgetNotify (this, widget, event, index)
                set_arg(c, 1, wide(obj(seed + 2), seed, 96));
                arg_pool(
                    c,
                    seed,
                    97,
                    2,
                    &[0, 3, 5, 6, 6, 6, 7, 8, 9, 10, 0x1_0000_0006, u64::MAX],
                );
                arg_pool(c, seed, 98, 3, &[0, 1, 5, 0x1_0000_0001]);
            }
            0x001f_aff8 | 0x001f_b378 | 0x001f_b458 | 0x001f_b588 => {
                arg_pool(c, seed, 99, 1, &[0, 1, 0x1_0000_0000, 2, u64::MAX]);
            }
            _ => {}
        }
        // The pause-menu description's fields the error screen reads.
        if seed % 9 != 0 {
            let desc = obj(6);
            put(
                c,
                desc + pause_desc::KIND,
                sel(seed, 100, &[0, 1, 2, 3, 4, 0xffff_ffff]),
            );
            put(c, desc + pause_desc::REASON, sel(seed, 101, &[0, 1, 2]));
            put(
                c,
                desc + pause_desc::OPPONENT_QUIT,
                sel(seed, 102, &[0, 1, 3]),
            );
            put(c, desc + pause_desc::KICKED, sel(seed, 103, &[0, 1]));
            put(
                c,
                desc + pause_desc::CONTINUE_ALLOWED,
                sel(seed, 104, &[0, 1, 2]),
            );
            put(c, desc + 0x138, sel(seed, 105, &[0, 1, 5, 0xffff_ffff]));
            put(c, desc + 0x13c, sel(seed, 106, &[0, 0, 1, 7]));
            put(c, desc + 0x80, sel(seed, 107, &[0, 1, 4]));
            put(c, desc + 0xa0, sel(seed, 108, &[0, 0, 1]));
            put(c, desc + 0x24, sel(seed, 109, &[0, 0, 1, 2]));
            put(c, desc + 0x64, sel(seed, 110, &[0, 1, 5]));
            put(c, desc + 0x68, sel(seed, 111, &[0, 1, 5]));
            put(c, desc + 0x14, sel(seed, 112, &[0, 1]));
            put(c, desc + 0x28, sel(seed, 113, &[0, 1, 3, 9]));
            put(c, desc + 0x8c, sel(seed, 114, &[0, 1, 9]));
        }
        // The state's own words.
        this_pool(c, seed, 115, igerr::CHECK_STATE, &[0, 1, 5]);
        this_pool(c, seed, 116, igerr::CONTINUE, &[0, 1, 2]);
        this_pool(c, seed, 117, igerr::FLAGS, &[0, 0xffff_ffff, 0x1234_5678]);
        put(c, gp_slot(0x2a74), obj(7));
        // The clock owner's countdown word read by the server check.
        put(c, obj(7) + 0x18, sel(seed, 118, &[0, 600, 0xffff_fff0]));
    }

    fn gp_slot(offset: i32) -> u32 {
        (GAME_GP as i32 + offset) as u32
    }

    boundary_test!(
        hiscore_init_boundary,
        0x001e_8ff0,
        ssx3_game_base::difftest::fakes::deleted_body,
        hiscore_init_a,
        48,
        screen_setup,
        result
    );
    boundary_test!(
        hiscore_on_widget_action_boundary,
        0x001e_9130,
        ssx3_game_base::difftest::fakes::deleted_body,
        hiscore_on_widget_action_a,
        48,
        screen_setup,
        result
    );
    boundary_test!(
        be_options_on_render_boundary,
        0x001f_a100,
        ssx3_game_base::difftest::fakes::deleted_body,
        be_options_on_render_a,
        48,
        screen_setup,
        result
    );
    boundary_test!(
        be_options_update_boundary,
        0x001f_a9e0,
        ssx3_game_base::difftest::fakes::deleted_body,
        be_options_update_a,
        64,
        screen_setup,
        result
    );
    boundary_test!(
        be_options_on_widget_notify_boundary,
        0x001f_aa78,
        ssx3_game_base::difftest::fakes::deleted_body,
        be_options_on_widget_notify_a,
        48,
        screen_setup,
        result
    );
    boundary_test!(
        in_game_error_init_boundary,
        0x001f_ab18,
        ssx3_game_base::difftest::fakes::deleted_body,
        in_game_error_init_a,
        96,
        screen_setup,
        result
    );
    boundary_test!(
        in_game_error_update_boundary,
        0x001f_af10,
        ssx3_game_base::difftest::fakes::deleted_body,
        in_game_error_update_a,
        96,
        screen_setup,
        result
    );
    boundary_test!(
        in_game_error_show_cancel_game_boundary,
        0x001f_aff8,
        ssx3_game_base::difftest::fakes::deleted_body,
        in_game_error_show_cancel_game_a,
        48,
        screen_setup,
        result
    );
    boundary_test!(
        in_game_error_on_widget_action_boundary,
        0x001f_b0c0,
        ssx3_game_base::difftest::fakes::deleted_body,
        in_game_error_on_widget_action_a,
        96,
        screen_setup,
        result
    );
    boundary_test!(
        in_game_error_update_server_timeout_text_boundary,
        0x001f_b180,
        ssx3_game_base::difftest::fakes::deleted_body,
        in_game_error_update_server_timeout_text_a,
        48,
        screen_setup,
        result
    );
    boundary_test!(
        in_game_error_update_opponent_disconnected_text_boundary,
        0x001f_b218,
        ssx3_game_base::difftest::fakes::deleted_body,
        in_game_error_update_opponent_disconnected_text_a,
        48,
        screen_setup,
        result
    );
    boundary_test!(
        in_game_error_handle_select_boundary,
        0x001f_b2b8,
        ssx3_game_base::difftest::fakes::deleted_body,
        in_game_error_handle_select_a,
        64,
        screen_setup,
        result
    );
    boundary_test!(
        in_game_error_show_continue_button_boundary,
        0x001f_b378,
        ssx3_game_base::difftest::fakes::deleted_body,
        in_game_error_show_continue_button_a,
        48,
        screen_setup,
        result
    );
    boundary_test!(
        in_game_error_highlight_continue_boundary,
        0x001f_b458,
        ssx3_game_base::difftest::fakes::deleted_body,
        in_game_error_highlight_continue_a,
        48,
        screen_setup,
        result
    );
    boundary_test!(
        in_game_error_highlight_cancel_boundary,
        0x001f_b588,
        ssx3_game_base::difftest::fakes::deleted_body,
        in_game_error_highlight_cancel_a,
        48,
        screen_setup,
        result
    );
    /// `TransitionIn`: every mode (3..12, negative, zero), a zero and a non-zero `msg`, the
    /// lock byte, the unlock/goal answers, the statistics words (also with the top bit), several
    /// tick steps, short ASCII strings (also with a high byte) and wide formats with one `%s`.
    fn transition_setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = base(c, seed, entry);
        common_world(c, seed, &mut r);
        put(c, obj(0) + 0xc0, STATS_OBJ);
        put(c, obj(0) + 0x8c, obj(7));
        put(
            c,
            obj(7) + 4,
            vtable(sel(seed, 150, &[1, 2, 3, 4, 5, 6, 7])),
        );
        put(
            c,
            STATS_OBJ + 0x78,
            sel(
                seed,
                151,
                &[
                    0u32,
                    1,
                    3600,
                    0x7fff_ffff,
                    0x8000_0000,
                    0xffff_ffff,
                    0x1234_5679,
                    0xc000_0001,
                    0x0100_0001,
                ],
            ),
        );
        put(
            c,
            STATS_OBJ + 0x7c,
            sel(
                seed,
                152,
                &[0u32, 1, 0xffff_fffb, 100_000, 0x7fff_ffff, 0x8000_0000],
            ),
        );
        gpw(
            c,
            -0x5540,
            sel(
                seed,
                153,
                &[
                    0x3c88_8889u32,
                    0x3f80_0000,
                    0x3f00_0000,
                    0x3c08_8889,
                    0x0000_0001,
                    0xbf80_0000,
                ],
            ),
        );
        c.bus.write8(
            OPTIONS_BYTES + 0x4a,
            sel(
                seed,
                154,
                &[
                    4u8, 5, 6, 7, 8, 9, 10, 11, 4, 5, 6, 7, 8, 9, 10, 11, 3, 12, 0xff, 0x80, 0,
                ],
            ),
        );
        let strings: [&[u8]; 6] = [
            b"Peak",
            b"Big Mountain",
            b"A",
            b"\xe9tude",
            b"",
            b"ZZZZZZZZZZZZZZZZZZZZZZ",
        ];
        for (i, text) in strings.iter().enumerate() {
            for (k, byte) in text.iter().chain(&[0u8]).enumerate() {
                c.bus.write8(ASCII_POOL + 0x20 * i as u32 + k as u32, *byte);
            }
        }
        let formats: [&[u16]; 4] = [
            &[
                0x43, 0x68, 0x61, 0x6c, 0x6c, 0x20, 0x62, 0x79, 0x20, 0x25, 0x73,
            ],
            &[0x25, 0x73],
            &[0x4e, 0x6f, 0x20, 0x25, 0x25, 0x20, 0x3042],
            &[0x54, 0x3a, 0x20, 0x25, 0x73, 0x21],
        ];
        for (i, text) in formats.iter().enumerate() {
            for (k, unit) in text.iter().chain(&[0u16]).enumerate() {
                c.bus
                    .write16(WIDE_POOL + 0x40 * i as u32 + 2 * k as u32, *unit);
            }
        }
        set_arg(c, 0, wide(THIS, seed, 1));
        set_arg(c, 1, sel(seed, 155, &[1u64, 5, 0x1_0000_0000, 1, 1, 1, 0]));
        // Half of the seeds read a live typed game-mode manager (stale guest bytes).
        if digit(seed, 156, 2) == 0 {
            difftest::adopt_stale::<GameModeMan>(c, STATS_OBJ);
        }
    }

    boundary_test!(
        rival_pre_init_boundary,
        0x001f_d268,
        ssx3_game_base::difftest::fakes::deleted_body,
        rival_pre_init_a,
        32,
        screen_setup,
        result
    );
    // Every mode, both `msg` kinds, the lock byte and the unlock/goal answers; unwinds.
    boundary_test!(
        rival_pre_transition_in_boundary,
        0x001f_d320,
        ssx3_game_base::difftest::fakes::deleted_body,
        rival_pre_transition_in_a,
        192,
        transition_setup,
        result
    );
    leaf_test!(
        rival_pre_on_widget_notify_boundary,
        0x001f_db78,
        ssx3_game_base::difftest::fakes::deleted_body,
        rival_pre_on_widget_notify_a,
        48,
        screen_setup,
        result
    );
    boundary_test!(
        rival_pre_on_widget_action_boundary,
        0x001f_db88,
        ssx3_game_base::difftest::fakes::deleted_body,
        rival_pre_on_widget_action_a,
        48,
        screen_setup,
        result
    );

    // ----- the save-replay screen, the replay and the sound options page -----------------------

    fn mc_manager(c: &mut Cpu) {
        put(c, BIG + mc_manager::CARD, obj(3));
        put(c, BIG + mc_manager::SLOT, obj(4));
        put(c, BIG + mc_manager::VTABLE, vtable(5));
    }

    fn save_setup(c: &mut Cpu, seed: u32, entry: u32) {
        screen_setup(c, seed, entry);
        mc_manager(c);
        this_pool(c, seed, 130, save_replay::CHILD_STATE, &[5, 0, 3]);
        this_pool(c, seed, 131, save_replay::BUSY, &[0, 0, 0, 1, 2]);
        this_pool(c, seed, 132, save_replay::DONE, &[0, 1]);
        this_pool(c, seed, 133, save_replay::MODE, &[0, 1, 2, 3, 4, 6, 7]);
        this_pool(c, seed, 134, save_replay::SAVING, &[0, 1, 2]);
        this_pool(c, seed, 135, save_replay::MC_STATE, &[3, 3, 1, 0]);
        this_pool(
            c,
            seed,
            136,
            save_replay::ACTIONS_HIDDEN,
            &[0, 1, 2, 0xffff_ffff],
        );
        match entry {
            0x001f_e4a8 | 0x001f_e5b0 => {
                arg_pool(c, seed, 137, 1, &[0, 1, 2, 0x1_0000_0001, u64::MAX])
            }
            0x001f_e648 => arg_pool(c, seed, 137, 2, &[0, 1, 2, 0x1_0000_0001, u64::MAX]),
            0x001f_e6e8 => arg_pool(
                c,
                seed,
                138,
                2,
                &[5, 6, 7, 5, 6, 7, 0, 3, 8, 0x1_0000_0006, u64::MAX],
            ),
            0x001f_e8f0 => {
                arg_pool(c, seed, 139, 1, &[0, 1, 0x1_0000_0001, 7]);
                arg_pool(c, seed, 140, 2, &[0x16, 0x16, 0x15, 0, 0x1_0000_0016, 3]);
            }
            _ => {}
        }
    }

    fn replay_setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = base(c, seed, entry);
        common_world(c, seed, &mut r);
        put(c, KNOB, sel(seed, 150, &[0, 1, 2, 3]));
        put(
            c,
            THIS + replay::STATE,
            sel(
                seed,
                151,
                &[0, 0xd, 0xe, 0xf, 0x10, 5, 0xffff_fff0, 0xffff_ffff],
            ),
        );
        this_pool(c, seed, 152, replay::AUTO_REPLAY, &[0, 0, 1]);
        this_pool(c, seed, 153, replay::INSTANT_REPLAY, &[0, 0, 1]);
        this_pool(c, seed, 154, replay::LOADED, &[0, 0, 3, 0x8000_0000]);
        this_pool(c, seed, 155, replay::END_REPLAY, &[0, 1]);
        // Half the seeds hold the replay typed, with its block stale.
        difftest::maybe_stale::<Replay>(c, &mut r, THIS);
        set_arg(c, 0, wide(THIS, seed, 1));
    }

    // The folded `sprintf("%dmemory card")` and the `StrHash` of its stack buffer leave the old
    // body's call log (whether the gated fakes or the real callees ran them).
    #[test]
    fn save_replay_init_boundary() {
        fn typed(c: &mut Cpu) {
            save_replay_init_a(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fn map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
            let target = r[0] as u32;
            if target == SPRINTF || (target == STR_HASH && in_stack(r[1])) {
                fakes::Map::Drop(0)
            } else {
                fakes::kernel_map(c, r)
            }
        }
        fakes::boundary_mapped(
            typed,
            48,
            &|c, seed| save_setup(c, seed, 0x001f_dc30),
            map,
            &[],
        );
    }
    boundary_test!(
        save_replay_shutdown_boundary,
        0x001f_de60,
        ssx3_game_base::difftest::fakes::deleted_body,
        save_replay_shutdown_a,
        48,
        save_setup,
        result
    );
    boundary_test!(
        save_replay_update_done_boundary,
        0x001f_df00,
        ssx3_game_base::difftest::fakes::deleted_body,
        save_replay_update_done_a,
        32,
        save_setup,
        result
    );
    boundary_test!(
        save_replay_hide_action_buttons_boundary,
        0x001f_e4a8,
        ssx3_game_base::difftest::fakes::deleted_body,
        save_replay_hide_action_buttons_a,
        48,
        save_setup,
        result
    );
    boundary_test!(
        save_replay_hide_delete_button_boundary,
        0x001f_e5b0,
        ssx3_game_base::difftest::fakes::deleted_body,
        save_replay_hide_delete_button_a,
        32,
        save_setup,
        result
    );
    boundary_test!(
        save_replay_hide_main_button_boundary,
        0x001f_e648,
        ssx3_game_base::difftest::fakes::deleted_body,
        save_replay_hide_main_button_a,
        32,
        save_setup,
        result
    );
    boundary_test!(
        save_replay_on_widget_action_boundary,
        0x001f_e6e8,
        ssx3_game_base::difftest::fakes::deleted_body,
        save_replay_on_widget_action_a,
        128,
        save_setup,
        result
    );
    boundary_test!(
        save_replay_on_child_event_boundary,
        0x001f_e8f0,
        ssx3_game_base::difftest::fakes::deleted_body,
        save_replay_on_child_event_a,
        48,
        save_setup,
        result
    );
    boundary_test!(
        replay_end_playback_boundary,
        0x0026_f980,
        ssx3_game_base::difftest::fakes::deleted_body,
        replay_end_playback_a,
        64,
        replay_setup,
        result
    );

    /// The audio system object the sound options page reads: the output device chain behind
    /// `+0x118`, the channel words and the flag word, the vtable of the output at `+0x5558`.
    fn audio_world(c: &mut Cpu, r: &mut Rng) {
        put(c, BIG + 0x118, obj(1));
        put(c, obj(1), obj(2));
        put(c, obj(2) + 0x1d8, obj(3));
        put(c, obj(3) + 4, vtable(3));
        put(c, BIG + 0x62b8, r.next_u32() % 3);
        put(c, BIG + 0x62b4, r.next_u32() % 3);
        put(c, BIG + 0x534, r.next_u32());
        put(c, BIG + 0x5558, vtable(4));
    }

    fn options_setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = Rng(0x2468_ace1 ^ seed as u64);
        screen_setup(c, seed, entry);
        audio_world(c, &mut r);
        put(c, KNOB, sel(seed, 160, &[0, 1, 1, 2, 3]));
        // The popup child and the changed control carry tags the page compares.
        let child = obj(seed + 3);
        put(
            c,
            child + 0xc,
            if digit(seed, 161, 3) == 0 {
                r.next_u32()
            } else {
                hash_of(OPTIONS_SOUND_RESET_TAG) as u32
            },
        );
        let tags = [
            TAG_SPEAKER,
            TAG_MUSIC_VOLUME,
            TAG_SFX_VOLUME,
            TAG_SPEECH_VOLUME,
            TAG_MUSIC_CHANNEL,
            TAG_SFX_SUB_CHANNELS,
            TAG_BOOLEAN,
        ];
        let widget_obj = obj(seed + 1);
        let tag_index = digit(seed, 162, 9);
        put(
            c,
            widget_obj + WIDGET_TAG,
            if tag_index < 7 {
                hash_of(tags[tag_index]) as u32
            } else {
                r.next_u32()
            },
        );
        c.bus.write8(widget_obj + SLIDER_VALUE, r.next_u32() as u8);
        match entry {
            0x0018_a3d8 => {
                set_arg(c, 1, wide(child, seed, 163));
                arg_pool(
                    c,
                    seed,
                    164,
                    2,
                    &[0x15, 0x16, 0x16, 0x16, 0x14, 0x1_0000_0016, 0],
                );
            }
            0x0018_a8d0 => {
                set_arg(
                    c,
                    1,
                    if digit(seed, 165, 12) == 0 {
                        0
                    } else {
                        wide(widget_obj, seed, 166)
                    },
                );
                arg_pool(
                    c,
                    seed,
                    167,
                    2,
                    &[9, 9, 9, 9, 6, 7, 5, 8, 0x1_0000_0009, 10, 9, 9],
                );
            }
            0x0018_bef8 => arg_pool(
                c,
                seed,
                168,
                1,
                &[0, 1, 2, 3, 4, 7, 0x1_0000_0001, u64::MAX],
            ),
            _ => {}
        }
    }

    boundary_test!(
        options_sound_init_boundary,
        0x0018_a298,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_sound_init_a,
        48,
        options_setup,
        result
    );
    boundary_test!(
        options_sound_on_child_event_boundary,
        0x0018_a3d8,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_sound_on_child_event_a,
        96,
        options_setup,
        result
    );
    boundary_test!(
        options_sound_on_widget_action_boundary,
        0x0018_a8d0,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_sound_on_widget_action_a,
        192,
        options_setup,
        result
    );
    /// The sound page with real list boxes behind the fixture objects: an entry count (zero to
    /// four) and entry data words that the audio mode and the saved flags match or miss.
    fn refresh_setup(c: &mut Cpu, seed: u32, entry: u32) {
        options_setup(c, seed, entry);
        for k in 0..8u32 {
            let list = obj(k);
            c.bus.write8(list + 0x318, ((seed + k) % 5) as u8);
            c.bus.write8(list + 0x319, 9);
            for i in 0..4u32 {
                let word = match (seed / 2 + k + 3 * i) % 6 {
                    0 => 0,
                    1 => 1,
                    2 => sx(obj(seed + i)) as u32,
                    3 => 1,
                    4 => sx(obj(seed / 3 + k + i)) as u32,
                    _ => 0,
                };
                c.bus.write32(list + 0xa4 + 0x14 * i, word);
            }
        }
    }

    /// `cFEStateOptionsSound_RefreshControls`: lists and sliders present or missing, the audio
    /// mode and the saved flags found at some entry or in none (the selection stays), the
    /// advanced flag 0, 1 and 2. `v0` is not compared (the old body leaves the last call's).
    #[test]
    fn options_sound_refresh_controls_boundary() {
        run(
            0x0018_b380,
            options_sound_refresh_controls_a,
            160,
            refresh_setup,
        );
    }
    // ----- the pause-menu screens ----------------------------------------------------------------

    /// The keys the fixture list boxes hold: the HUD ids, the camera algorithms, a negative one
    /// (matches a sign-extended key) and a miss.
    const LIST_KEYS: [u32; 8] = [0, 1, 2, 0x3c, 0x3d, 0x3e, 0xffff_ffff, 5];
    /// The camera algorithms the fixture controllers hold.
    const ALGORITHMS: [u32; 6] = [0x3c, 0x3d, 0x3e, 0, 5, 0xffff_ffff];

    /// The wide texts the locale answers: `%d` formats for the camera captions, `%s` ones for the
    /// card texts.
    fn pause_formats(c: &mut Cpu, entry: u32) {
        let formats: [&[u16]; 4] = if entry == PAUSE_BEO_INIT {
            [
                &[0x43, 0x61, 0x6d, 0x20, 0x25, 0x64],
                &[0x25, 0x64],
                &[0x4e, 0x6f, 0x20, 0x25, 0x25, 0x20, 0x25, 0x64],
                &[0x25, 0x64, 0x3042],
            ]
        } else {
            [
                &[
                    0x43, 0x68, 0x61, 0x6c, 0x6c, 0x20, 0x62, 0x79, 0x20, 0x25, 0x73,
                ],
                &[0x25, 0x73],
                &[0x4e, 0x6f, 0x20, 0x25, 0x25, 0x20, 0x3042],
                &[0x54, 0x3a, 0x20, 0x25, 0x73, 0x21],
            ]
        };
        for (i, text) in formats.iter().enumerate() {
            for (k, unit) in text.iter().chain(&[0u16]).enumerate() {
                c.bus
                    .write16(WIDE_POOL + 0x40 * i as u32 + 2 * k as u32, *unit);
            }
        }
    }

    /// The world of the pause-menu screens: the state's vtable, the locale object, the view
    /// manager with two cameras whose chase controllers hold an algorithm, the memory-card
    /// manager with its card object (a vtable at `+0`), the network flag and the voice manager,
    /// and real list boxes behind every fixture object (an entry count and data words).
    fn pause_world(c: &mut Cpu, seed: u32, entry: u32) {
        put(c, obj(0) + 0x8c, obj(7));
        put(c, THIS + STATE_VTABLE, vtable(6));
        let views = EXTRA + 0x800;
        let (camera_1, camera_2) = (EXTRA + 0x900, EXTRA + 0xa00);
        let (controller_1, controller_2) = (EXTRA + 0xb00, EXTRA + 0xb40);
        put(c, obj(1) + 0x84, views);
        put(c, views + 4, camera_1);
        put(c, views + 8, camera_2);
        put(c, views + 0x10, sel(seed, 180, &[0, 1, 2, 3, 0xffff_fffe]));
        put(c, camera_1 + 0xa8, controller_1);
        put(c, camera_2 + 0xa8, controller_2);
        put(c, controller_1 + 0x18, sel(seed, 181, &ALGORITHMS));
        put(c, controller_2 + 0x18, sel(seed, 182, &ALGORITHMS));
        put(c, MANAGER + MC_DEVICE, sel(seed, 183, &[0, 1, 2, 3, 4]));
        put(c, MANAGER + MC_CARD_OBJECT, obj(4));
        put(c, obj(4), vtable(2));
        put(c, OPTIONS_WORD, sel(seed, 184, &[0, 0, 1, 2, 0xffff_ffff]));
        gpw(c, GP_VOIP, obj(5));
        pause_formats(c, entry);
        for k in 0..8u32 {
            let list = obj(k);
            c.bus.write8(list + 0x318, ((seed + k) % 5) as u8);
            c.bus.write8(list + 0x319, 9);
            for i in 0..4u32 {
                put(
                    c,
                    list + 0xa4 + 0x14 * i,
                    sel(seed, 190 + 4 * k + i, &LIST_KEYS),
                );
            }
        }
    }

    /// Half of the seeds read the pause world's view manager as a live typed object (stale
    /// guest bytes).
    fn stale_views(c: &mut Cpu, seed: u32) {
        if digit(seed, 210, 2) == 0 {
            difftest::adopt_stale::<GameViewMan>(c, EXTRA + 0x800);
        }
    }

    fn be_options_init_setup(c: &mut Cpu, seed: u32, entry: u32) {
        refresh_setup(c, seed, entry);
        pause_world(c, seed, entry);
        stale_views(c, seed);
    }

    fn be_options_action_setup(c: &mut Cpu, seed: u32, entry: u32) {
        refresh_setup(c, seed, entry);
        pause_world(c, seed, entry);
        let mut r = Rng(0x0b00_5eed ^ seed as u64);
        let widget = obj(seed + 1);
        let tags = [
            BE_OPTIONS_SAVE_TAG,
            BEO_HUD_LIST,
            BEO_CAMERA_1_LIST,
            BEO_CAMERA_2_LIST,
            BEO_MUSIC_SLIDER,
            BEO_SFX_SLIDER,
            BEO_SPEECH_SLIDER,
            BEO_DJ_SPEECH_LIST,
            BEO_ARCADE_SFX_LIST,
            BEO_TALK_SLIDER,
        ];
        let which = digit(seed, 200, 13);
        put(
            c,
            widget + WIDGET_TAG,
            if which < tags.len() {
                hash_of(tags[which]) as u32
            } else {
                r.next_u32()
            },
        );
        c.bus.write8(widget + 0x319, r.next_u32() as u8);
        put(
            c,
            widget + SLIDER_VALUE,
            sel(
                seed,
                201,
                &[
                    0,
                    1,
                    5,
                    9,
                    10,
                    11,
                    12,
                    0xffff_fff0,
                    0x1234_5679,
                    0x7fff_ffff,
                ],
            ),
        );
        set_arg(
            c,
            1,
            if digit(seed, 202, 12) == 0 {
                0
            } else {
                sx(widget)
            },
        );
        set_arg(
            c,
            2,
            sel(
                seed,
                203,
                &[5, 5, 5, 6, 9, 9, 9, 9, 9, 9, 9, 0, 7, 0x1_0000_0009],
            ),
        );
        stale_views(c, seed);
    }

    fn save_replay_v26_setup(c: &mut Cpu, seed: u32, entry: u32) {
        save_setup(c, seed, entry);
        pause_world(c, seed, entry);
    }

    // The tags (14) of the widget the event handler tests, the three network/no-network paths,
    // both camera counts and every list/selection answer: see the setups.
    boundary_test!(
        be_options_init_boundary,
        PAUSE_BEO_INIT,
        ssx3_game_base::difftest::fakes::deleted_body,
        be_options_init_a,
        960,
        be_options_init_setup
    );
    // Events 5 (the save item or another tag), 6, 9 for each control and for none, other events,
    // a null widget, the network flag set and clear.
    boundary_test!(
        be_options_on_widget_action_boundary,
        PAUSE_BEO_ACTION,
        ssx3_game_base::difftest::fakes::deleted_body,
        be_options_on_widget_action_a,
        192,
        be_options_action_setup
    );
    // The folded `sprintf("%dmemory card")` and the `StrHash` of its stack buffer leave the old
    // body's call log, as in `save_replay_init_boundary`; the device text comes from the owned
    // core on both sides (see `card_error_text_stand_in`).
    #[test]
    fn save_replay_v26_boundary() {
        // A `void` function: `v0` is the last call's on the old side and not compared.
        fn typed(c: &mut Cpu) {
            save_replay_v26_a(c);
        }
        fn map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
            let target = r[0] as u32;
            if target == SPRINTF || (target == STR_HASH && in_stack(r[1])) {
                fakes::Map::Drop(0)
            } else if target == FAKE_BASE + 0x10 * (SRV_STATE_SHOWN / 8) {
                // `v42()` takes no argument: `a1` is the old body's stale `3` (set in the delay
                // slot of the state compare) against the typed side's last fake value.
                let mut x = *r;
                x[2] = 0;
                fakes::Map::As(x)
            } else {
                fakes::kernel_map(c, r)
            }
        }
        fakes::boundary_mapped(
            typed,
            192,
            &|c, seed| save_replay_v26_setup(c, seed, PAUSE_SR_V26),
            map,
            &[],
        );
    }

    boundary_test!(
        options_sound_set_speaker_mode_boundary,
        0x0018_bef8,
        ssx3_game_base::difftest::fakes::deleted_body,
        options_sound_set_speaker_mode_a,
        96,
        options_setup,
        result
    );

    // ----- the host's speaker entries ------------------------------------------------------------

    /// The game's values (and values no entry holds) stay as they are with the game's way to
    /// play them; 5.1 is DTS on the card, played on five speakers. Without entries every value is
    /// the game's.
    #[test]
    fn speaker_choice_maps_host_entries() {
        let entries = &HOST_SPEAKER_ENTRIES;
        for value in [0, 1, 2, 3, 7, 0x1_0000_0004, u64::MAX] {
            assert_eq!(speaker_choice(entries, value), (value, Surround::Quad));
        }
        assert_eq!(speaker_choice(entries, 4), (3, Surround::FivePointOne));
        assert_eq!(speaker_choice(entries, 5), (3, Surround::Headphones));
        assert_eq!(speaker_choice(entries, 6), (3, Surround::Native));
        assert_eq!(speaker_choice(&[], 4), (4, Surround::Quad));
    }

    /// DTS played on five speakers selects 5.1, any other pair the game's entry; a choice read
    /// back selects the entry chosen.
    #[test]
    fn speaker_entry_selects_host_entries() {
        let entries = &HOST_SPEAKER_ENTRIES;
        assert_eq!(speaker_entry(entries, 3, Surround::FivePointOne), 4);
        assert_eq!(speaker_entry(entries, 3, Surround::Headphones), 5);
        assert_eq!(speaker_entry(entries, 3, Surround::Native), 6);
        assert_eq!(speaker_entry(entries, 3, Surround::Quad), 3);
        for mode in [0, 1, 2, 0x1234] {
            assert_eq!(speaker_entry(entries, mode, Surround::FivePointOne), mode);
            assert_eq!(speaker_entry(entries, mode, Surround::Quad), mode);
        }
        assert_eq!(speaker_entry(&[], 3, Surround::FivePointOne), 3);
        for value in 0..=6 {
            let (mode, how) = speaker_choice(entries, value);
            assert_eq!(speaker_entry(entries, mode, how), value);
        }
    }

    /// The host's text ids hash as the game hashes its own.
    #[test]
    fn host_text_ids_are_game_hashes() {
        use crate::ui_boundaries::str_hash_bytes;
        assert_eq!(str_hash_bytes(b"kT_20Speaker51"), host_text::SPEAKER_51);
        assert_eq!(
            str_hash_bytes(b"kT_20SpeakerHeadphones"),
            host_text::SPEAKER_HEADPHONES
        );
        assert_eq!(
            str_hash_bytes(b"kT_20SpeakerNative"),
            host_text::SPEAKER_NATIVE
        );
    }

    /// The speaker list: cleared, the game's four entries (values 0..3), then 5.1, Headphones and
    /// Native Surround (values 4..6, their text ids' hashes).
    #[test]
    fn speaker_list_adds_host_entries() {
        let mut c = difftest::fresh();
        base(&mut c, 1, OPTIONS_SOUND_REFRESH_CONTROLS);
        let list = sx(obj(5));
        options_sound_speaker_list(&mut c, list, &HOST_SPEAKER_ENTRIES).unwrap();
        let targets = fakes::logged_targets(&mut c);
        let arg = |c: &mut Cpu, call: usize, reg: usize| {
            c.bus
                .read64(fakes::LOG_START + 0x220 * call as u32 + 0x10 + 16 * reg as u32)
        };
        assert_eq!(targets.first(), Some(&UI_LIST_CLEAR));
        let adds: Vec<usize> = (0..targets.len())
            .filter(|&i| targets[i] == UI_LIST_ADD_ENTRY)
            .collect();
        assert_eq!(adds.len(), 7);
        for (value, &call) in adds.iter().enumerate() {
            assert_eq!(arg(&mut c, call, A0), list);
            assert_eq!(arg(&mut c, call, A2), value as u64);
        }
        assert_eq!(arg(&mut c, adds[4], A1), sx(host_text::SPEAKER_51));
        assert_eq!(arg(&mut c, adds[5], A1), sx(host_text::SPEAKER_HEADPHONES));
        assert_eq!(arg(&mut c, adds[6], A1), sx(host_text::SPEAKER_NATIVE));
    }
}
