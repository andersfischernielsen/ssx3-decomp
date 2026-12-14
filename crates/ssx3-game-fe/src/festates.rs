//! n17 writer 1: the `cOVStateOverlay` family of `all_in_one_fe.cpp` and `ovstatereplay.cpp`
//! (`cOVState_onRender2D`, `cOVState_onUpdate`, the out-of-line `cOVState` constructors and
//! destructor, `cOVState_allowPauseMenu`, the unit's static initialiser `__sti__all_in_one_fe_cpp`
//! and the global constructor that runs it).
//!
//! Persistent guest layouts (the state object, the tables the static initialiser fills) keep their
//! addresses and field offsets; every temporary is a Rust local. Calls into code that is still
//! register-level stay address bridges that prepare the registers the old body had live (the
//! inherited `a1`..`a3` of a first call, the forwarded `a0`). Nothing here charges cycles, opens
//! guest stack frames or services kernel objects.
//!
//! `cOVStateOverlay_StaticInitDestroy` (the 40 KB `__sti__all_in_one_fe_cpp`, 10 134
//! instructions of straight-line code) is split by the old body's blocks into data and four
//! loops: the vector/colour constants written without a call, the `gp`-relative word table, the
//! 256-record `messageCenter_messageTable`, the 41 name hashes of the `0x4c88d8` word table,
//! the `gTextPictDB` records, the six `cHUDRadar_riderSlots` records and the eleven
//! `cHUDRadar_textureTable` records. The old body built each record on its stack frame
//! (`memset`, fields, `GetHashValue32` twice, a 24-byte copy) and the typed body writes the
//! record straight to its place with the typed `str_hash` (`ui_boundaries`) and the typed
//! `ov_state_static_init_record` (`all_in_one_fe`): the stack temporary, its `memset` calls and
//! the three native leaf callees are internal now. No callee of the old body can unwind (a hash,
//! a six-word reset and a `memset` never wait), so the typed body is infallible.
//!
//! The vector and `gp` words and the record tables were extracted from the complete generated
//! twin by a symbolic walk of its straight-line code (`target/gate/native/n17/festates/
//! symexec.py`, `gen_tables.py`): every store address is unique, no store reaches a string a
//! hash reads, and the hash calls come in the table order, so storing the call-free words first
//! changes nothing a callee or a register-level reader can see.
//!
//! `TYPED` is empty on purpose: the orchestrator installs after qualification. Authored adapters
//! are listed in the test-only `CANDIDATES`.

use crate::abi;
use crate::all_in_one_fe::ov_state_static_init_record;
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::ui_boundaries::str_hash;
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, T0, V0};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// ---------------------------------------------------------------------------------------------
// Helpers.

/// `base + field` as a guest address.
fn at(base: u64, field: u32) -> u32 {
    (base as u32).wrapping_add(field)
}

/// `lw base+field`, sign-extended.
fn rd(c: &mut Cpu, base: u64, field: u32) -> u64 {
    c.lw(at(base, field))
}

/// `sw base+field` of the low word.
fn wr(c: &mut Cpu, base: u64, field: u32, value: u64) {
    c.sw(at(base, field), value);
}

/// `lw gp+offset`, sign-extended.
fn gpw(c: &mut Cpu, offset: i32) -> u64 {
    let address = gp_at(c, offset);
    c.lw(address)
}

/// The address `gp + offset` (a word the game's global base addresses).
fn gp_at(c: &Cpu, offset: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(offset as u32)
}

/// A guest call with whole-register arguments (a0..a3, then t0..t3); unlisted a0..a3 are zero,
/// unlisted t0..t3 stay as they are. Returns the whole `v0`.
fn call(c: &mut Cpu, target: u32, args: &[u64]) -> R<u64> {
    assert!(args.len() <= 8);
    for i in 0..4 {
        c.g[A0 + i][0] = args.get(i).copied().unwrap_or(0);
    }
    for (i, &value) in args.iter().enumerate().skip(4) {
        c.g[T0 + i - 4][0] = value;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// Adapters: read the registers, run the typed function, write `v0` and return.

/// A typed body that calls guest code and returns `v0`.
macro_rules! value_adapter {
    ($adapter:ident, $native:ident $(, $arg:ident = $index:literal)*) => {
        pub fn $adapter(c: &mut Cpu) {
            let ra = c.g[RA][0];
            $(let $arg = abi::arg64(c, $index);)*
            if let Ok(value) = $native(c $(, $arg)*) {
                c.g[V0][0] = value;
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    };
}

/// A leaf (no calls) returning `v0`.
macro_rules! leaf_adapter {
    ($adapter:ident, $native:ident $(, $arg:ident = $index:literal)*) => {
        pub fn $adapter(c: &mut Cpu) {
            $(let $arg = abi::arg64(c, $index);)*
            let value = $native(c $(, $arg)*);
            c.g[V0][0] = value;
            abi::ret(c);
        }
    };
}

// ---------------------------------------------------------------------------------------------
// Addresses and layouts.

/// `cUIState` constructor, destructor, `onUpdate` and `onRender2D`.
const UI_STATE_CTOR: u32 = 0x0039_e2a0;
const UI_STATE_DTOR: u32 = 0x0039_e390;
const UI_STATE_UPDATE: u32 = 0x0039_e510;
const UI_STATE_RENDER: u32 = 0x0039_e6b8;
/// `cGame_activatePauseMenu(game, flag)`.
const ACTIVATE_PAUSE_MENU: u32 = 0x0023_1840;
/// `__sti__all_in_one_fe_cpp(initialize, priority)`.
const STATIC_INIT_DESTROY: u32 = 0x0021_27e8;
/// The `cOVState` vtable the constructors store and the destructor leaves behind.
const OV_STATE_VTABLE: u32 = 0x0047_4e08;
/// `str_sp_b`: the one-character `" "` the chat buffer starts with (a halfword).
const STR_SP_B: u32 = 0x004a_2088;
/// `gp - 0x848`: `SSXApp`; its `Game` is at `+0x84`.
const GP_APP: i32 = -0x848;
const APP_GAME: u32 = 0x84;

/// `cOVState` field offsets.
const STATE_VTABLE: u32 = 0x08;
const STATE_DONE_TRANSITION: u32 = 0x48;
const STATE_ALLOW_PAUSE_MENU: u32 = 0x4c;
const STATE_REMOVE_PDA: u32 = 0x54;
const STATE_CHAT_BUFFER: u32 = 0x58;
const STATE_OVERLAY_ID: u32 = 0x98;

// ---------------------------------------------------------------------------------------------
// cOVState_onRender2D, cOVState_onUpdate.

/// `cOVStateOverlay_Render` (0x20e8e0): `cUIState::onRender2D`, a forwarding wrapper. Every
/// argument lane goes on as it came in.
pub fn ov_state_overlay_render(c: &mut Cpu, a0: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, UI_STATE_RENDER, &[a0, a1, a2, a3])
}
value_adapter!(
    ov_state_overlay_render_a,
    ov_state_overlay_render,
    a0 = 0,
    a1 = 1,
    a2 = 2,
    a3 = 3
);

/// `cOVStateOverlay_Update` (0x20e900): pauses the game (`cGame_activatePauseMenu(SSXApp->Game,
/// 1)`; the first call's `a2`/`a3` are the caller's own lanes), then `cUIState::onUpdate(this)`.
/// Returns the update's `v0`.
pub fn ov_state_overlay_update(c: &mut Cpu, this: u64, a2: u64, a3: u64) -> R<u64> {
    let app = gpw(c, GP_APP);
    let game = rd(c, app, APP_GAME);
    call(c, ACTIVATE_PAUSE_MENU, &[game, 1, a2, a3])?;
    call(c, UI_STATE_UPDATE, &[this])
}
value_adapter!(
    ov_state_overlay_update_a,
    ov_state_overlay_update,
    this = 0,
    a2 = 2,
    a3 = 3
);

// ---------------------------------------------------------------------------------------------
// Constructors, destructor, allowPauseMenu.

/// `cOVStateOverlay_ctor` (0x21c640): a bare `cOVState` with no engine: the `cUIState`
/// constructor with a null engine (the caller's `a2`/`a3` go through), then the vtable. Returns
/// `this`.
pub fn ov_state_overlay_ctor(c: &mut Cpu, this: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, UI_STATE_CTOR, &[this, 0, a2, a3])?;
    wr(c, this, STATE_VTABLE, OV_STATE_VTABLE as u64);
    Ok(this)
}
value_adapter!(
    ov_state_overlay_ctor_a,
    ov_state_overlay_ctor,
    this = 0,
    a2 = 2,
    a3 = 3
);

/// `cOVStateOverlay_ctor_2` (0x21c678): `cOVState(engine, id)`: the `cUIState` constructor with
/// the caller's `engine`, `id` and `a3` lanes, then the overlay id, the cleared flags, the vtable
/// and the chat buffer's first halfword (read from `str_sp_b` after the stores). Returns `this`.
pub fn ov_state_overlay_ctor_2(c: &mut Cpu, this: u64, engine: u64, id: u64, a3: u64) -> R<u64> {
    call(c, UI_STATE_CTOR, &[this, engine, id, a3])?;
    wr(c, this, STATE_OVERLAY_ID, id);
    wr(c, this, STATE_DONE_TRANSITION, 0);
    wr(c, this, STATE_VTABLE, OV_STATE_VTABLE as u64);
    wr(c, this, STATE_ALLOW_PAUSE_MENU, 0);
    wr(c, this, STATE_REMOVE_PDA, 0);
    let chat = c.lhu(STR_SP_B);
    c.sh(at(this, STATE_CHAT_BUFFER), chat);
    Ok(this)
}
value_adapter!(
    ov_state_overlay_ctor_2_a,
    ov_state_overlay_ctor_2,
    this = 0,
    engine = 1,
    id = 2,
    a3 = 3
);

/// `cOVStateOverlay_dtor` (0x21c6d8): the `cOVState` vtable, then the `cUIState` destructor with
/// the caller's own lanes (`a1` carries the delete flags). Returns the destructor's `v0`.
pub fn ov_state_overlay_dtor(c: &mut Cpu, this: u64, flags: u64, a2: u64, a3: u64) -> R<u64> {
    wr(c, this, STATE_VTABLE, OV_STATE_VTABLE as u64);
    call(c, UI_STATE_DTOR, &[this, flags, a2, a3])
}
value_adapter!(
    ov_state_overlay_dtor_a,
    ov_state_overlay_dtor,
    this = 0,
    flags = 1,
    a2 = 2,
    a3 = 3
);

/// `cOVStateOverlay_v25` (0x21c700): `cOVState::allowPauseMenu()`, the `mAllowPauseMenu` word
/// (a `lw`: sign-extended into `v0`).
pub fn ov_state_overlay_v25(c: &mut Cpu, this: u64) -> u64 {
    rd(c, this, STATE_ALLOW_PAUSE_MENU)
}
leaf_adapter!(ov_state_overlay_v25_a, ov_state_overlay_v25, this = 0);

// ---------------------------------------------------------------------------------------------
// cOVStateOverlay_GlobalCtors.

/// `cOVStateOverlay_GlobalCtors` (0x222428): runs the unit's static constructors,
/// `__sti__all_in_one_fe_cpp(1, 0xffff)`; the caller's `a2`/`a3` lanes go through. Returns the
/// initialiser's `v0`. The initialiser is the register-level address in the call table.
pub fn ov_state_overlay_global_ctors(c: &mut Cpu, a2: u64, a3: u64) -> R<u64> {
    call(c, STATIC_INIT_DESTROY, &[1, 0xffff, a2, a3])
}
value_adapter!(
    ov_state_overlay_global_ctors_a,
    ov_state_overlay_global_ctors,
    a2 = 2,
    a3 = 3
);

// ---------------------------------------------------------------------------------------------
// cOVStateOverlay_StaticInitDestroy: `__sti__all_in_one_fe_cpp(initialize, priority)`.

/// One word the initialiser stores: an immediate, or the word at `gp + offset` (a `.lit4` or
/// `.sdata` float constant, copied bit for bit).
#[derive(Clone, Copy)]
enum Word {
    Imm(u32),
    Lit(i16),
}
use Word::{Imm as I, Lit as L};

/// `messageCenter_messageTable[256]`, `sMessage` records of 0x18 bytes: the table, the first
/// four words (`unk_00`, `groupIndex`, `kind`, `sender`) and the two text-id names whose hashes
/// are `subject` (`+0x10`) and `body` (`+0x14`).
const MESSAGE_TABLE: u32 = 0x004c_6c08;
const MESSAGE_RECORD: u32 = 0x18;
/// The 41-word table of name hashes at `0x4c88d8`.
const HASH_WORDS: u32 = 0x004c_88d8;
/// `gTextPictDB[9]` (records of 0x24 bytes: ident hash, texture hash, seven words); the zero
/// sentinel after it is in `VECTOR_RUNS`.
const TEXT_PICT_DB: u32 = 0x004c_8980;
const TEXT_PICT_RECORD: u32 = 0x24;
/// `cHUDRadar_riderSlots[6]` (`tRadarRiderInfo`, 0x18 bytes each, reset one by one).
const RIDER_SLOTS: u32 = 0x004c_8bc8;
const RIDER_SLOT_COUNT: u32 = 6;
const RIDER_SLOT_BYTES: u32 = 0x18;
/// `cHUDRadar_textureTable[11]` (records of 0x10 bytes: name hash, width, height, 0).
const TEXTURE_TABLE: u32 = 0x004c_8c58;
const TEXTURE_RECORD: u32 = 0x10;

struct Message {
    head: [u32; 4],
    subject: u32,
    body: u32,
}

const fn m(head: [u32; 4], subject: u32, body: u32) -> Message {
    Message {
        head,
        subject,
        body,
    }
}

struct TextPict {
    ident: u32,
    texture: u32,
    rest: [u32; 7],
}

struct Texture {
    name: u32,
    rest: [u32; 3],
}

/// Stores `word` at `address`.
fn store_word(c: &mut Cpu, address: u32, word: Word) {
    let value = match word {
        Word::Imm(value) => value as u64,
        Word::Lit(offset) => {
            let source = gp_at(c, offset as i32);
            c.lw(source)
        }
    };
    c.sw(address, value);
}

/// `__sti__all_in_one_fe_cpp(initialize, priority)` (0x2127e8): the static initialisers of
/// `all_in_one_fe.cpp` run for `initialize != 0` at priority `0xffff` (both compared as whole
/// registers); the destruction pass of the unit has nothing to destroy. The call-free words go
/// first; the hashes then follow in the old call order (messages, name words, text pictures,
/// rider slots, textures).
pub fn static_init_destroy(c: &mut Cpu, initialize: u64, priority: u64) {
    if priority != 0xffff || initialize == 0 {
        return;
    }
    for &(base, words) in VECTOR_RUNS {
        for (i, &word) in words.iter().enumerate() {
            store_word(c, base.wrapping_add(4 * i as u32), word);
        }
    }
    for &(offset, word) in GP_WORDS {
        let address = gp_at(c, offset as i32);
        store_word(c, address, word);
    }
    for (i, message) in MESSAGES.iter().enumerate() {
        let record = MESSAGE_TABLE + MESSAGE_RECORD * i as u32;
        let subject = str_hash(c, message.subject);
        let body = str_hash(c, message.body);
        for (k, &word) in message.head.iter().enumerate() {
            c.sw(record + 4 * k as u32, word as u64);
        }
        c.sw(record + 0x10, subject as u64);
        c.sw(record + 0x14, body as u64);
    }
    for (i, &name) in HASH_NAMES.iter().enumerate() {
        let hash = str_hash(c, name);
        c.sw(HASH_WORDS + 4 * i as u32, hash as u64);
    }
    for (i, picture) in TEXT_PICTS.iter().enumerate() {
        let record = TEXT_PICT_DB + TEXT_PICT_RECORD * i as u32;
        let ident = str_hash(c, picture.ident);
        let texture = str_hash(c, picture.texture);
        c.sw(record, ident as u64);
        c.sw(record + 4, texture as u64);
        for (k, &word) in picture.rest.iter().enumerate() {
            c.sw(record + 8 + 4 * k as u32, word as u64);
        }
    }
    for i in 0..RIDER_SLOT_COUNT {
        ov_state_static_init_record(c, RIDER_SLOTS + RIDER_SLOT_BYTES * i);
    }
    for (i, texture) in TEXTURES.iter().enumerate() {
        let record = TEXTURE_TABLE + TEXTURE_RECORD * i as u32;
        let name = str_hash(c, texture.name);
        c.sw(record, name as u64);
        for (k, &word) in texture.rest.iter().enumerate() {
            c.sw(record + 4 + 4 * k as u32, word as u64);
        }
    }
}

/// The register adapter: `(initialize, priority)` in `a0`/`a1`; the old body leaves a leftover
/// in `v0` that its only caller ignores.
pub fn static_init_destroy_a(c: &mut Cpu) {
    let (initialize, priority) = (abi::arg64(c, 0), abi::arg64(c, 1));
    static_init_destroy(c, initialize, priority);
    abi::ret(c);
}

// ---------------------------------------------------------------------------------------------
// The tables (generated from the old body's complete twin).

/// Vector and colour constants written without a call: `(address, words)` runs.
#[rustfmt::skip]
static VECTOR_RUNS: &[(u32, &[Word])] = &[
    (0x004c6888, &[
        I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f000000), L(-21672), I(0x3f800000),
        I(0x3f800000), I(0x00000000), L(-21668), I(0x3f800000), I(0x3f800000), I(0x00000000),
        L(-21664), L(-21632), L(-21628), L(-21660), L(-21656), L(-21624), L(-21620), I(0x00000000),
        L(-21652), I(0x3f800000), I(0x3f800000), I(0x00000000), L(-21648), L(-21616), L(-21612),
        L(-21644), L(-21640), L(-21608), I(0x3f800000), I(0x3f800000), L(-21636), L(-21604),
        L(-21588), I(0x00000000), L(-21600), L(-21584), L(-21580), L(-21596), I(0x3f800000),
        I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x00000000), I(0x00000000),
        I(0x00000000), I(0x3f800000), L(-21592), L(-21576), L(-21592), I(0x3f800000),
        I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000),
        I(0x3f800000), I(0x3f800000), I(0x00000000), I(0x00000000), I(0x00000000), I(0x3f800000),
        I(0x00000000), I(0x00000000), I(0x00000000), I(0x3f800000), I(0x3f800000), I(0x3f800000),
        I(0x3f800000), I(0x3f800000), I(0x3f000000), I(0x3f800000), I(0x3f000000), I(0x3f800000),
        I(0x3f000000), I(0x3f800000), I(0x3f000000), I(0x3f800000), I(0x3f000000), I(0x3f800000),
        I(0x3f000000), I(0x3f800000), L(-21564), L(-21560), L(-21572), I(0x3f800000),
        I(0x3f800000), L(-21556), I(0x00000000), L(-21568), L(-21552), L(-21548), I(0x00000000),
        I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000),
        L(-21536), I(0x00000000), I(0x3f800000), L(-21532), L(-21528), I(0x00000000),
        I(0x3f800000), L(-21524), L(-21520), L(-21544), I(0x3f800000), L(-21500), L(-21516),
        I(0x3f800000), I(0x3f800000), L(-21512), I(0x3f800000), L(-21540), I(0x3f800000),
        I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000),
        I(0x3f800000), I(0x3f800000), L(-21504), L(-21508), I(0x00000000), I(0x3f800000),
        I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000), L(-21480), I(0x3f800000),
        I(0x00000000), I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000),
        I(0x3f800000), I(0x00000000), I(0x00000000), L(-21496), I(0x00000000), I(0x00000000),
        I(0x00000000), I(0x3f800000), L(-21476), L(-21472), L(-21492), I(0x3f800000), L(-21468),
        I(0x3f800000), L(-21488), I(0x3f800000), I(0x3f800000), L(-21464), I(0x00000000),
        I(0x3f800000), L(-21460), I(0x3f800000), L(-21484), I(0x3f800000), I(0x3f800000),
        I(0x3f800000), I(0x3f800000), I(0x3f800000), L(-21500), I(0x3f800000), L(-21500),
        I(0x3f800000), I(0x3f800000), I(0x00000000), I(0x00000000), I(0x3f800000), I(0x3f800000),
        I(0x00000000), I(0x00000000), I(0x3f800000), I(0x3f800000), I(0x00000000), I(0x00000000),
        I(0x3f800000), L(-21448), I(0x3f800000), L(-21456), I(0x3f800000), I(0x3f800000),
        L(-21444), L(-21452), I(0x3f800000), I(0x3f800000), L(-21440), I(0x00000000),
        I(0x3f800000), L(-21436), L(-21432), I(0x00000000), I(0x3f800000), L(-21420), L(-21416),
        I(0x00000000), I(0x3f800000), L(-21412), L(-21408), L(-21428), I(0x3f800000), L(-21404),
        L(-21400), L(-21424), I(0x3f800000), I(0x00000000), I(0x3f800000), I(0x00000000),
        I(0x3f800000), I(0x3f800000), I(0x00000000), I(0x00000000),
    ]),
    (0x004c8408, &[
        I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000),
        I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000), L(-21536), I(0x00000000),
        I(0x3f800000), I(0x00000000), I(0x3f800000), I(0x3f800000), I(0x3f800000), L(-21532),
        L(-21528), I(0x00000000), I(0x3f800000), I(0x3f800000), I(0x00000000), I(0x00000000),
        I(0x3f800000), L(-21524), L(-21520), L(-21544), I(0x3f800000), L(-21388), L(-21392),
        I(0x3f800000), I(0x3f800000), L(-21500), L(-21516), I(0x3f800000), I(0x3f800000),
        I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000),
        I(0x3f800000), I(0x3f800000), I(0x00000000), I(0x3f800000), I(0x00000000), I(0x3f800000),
        I(0x3f800000), L(-21556), I(0x00000000), I(0x3f800000), I(0x3f800000), I(0x3f800000),
        I(0x00000000), L(-21568), L(-21552), L(-21548), I(0x00000000), I(0x3f800000),
        I(0x3f800000), I(0x00000000), I(0x00000000), I(0x3f800000), L(-21564), L(-21560),
        L(-21572), I(0x3f800000), L(-21384), I(0x3f800000), L(-21384), I(0x3f800000), L(-21448),
        I(0x3f800000), L(-21456), I(0x3f800000), I(0x3f800000), L(-21376), L(-21380),
        I(0x3f800000), I(0x3f800000), L(-21444), L(-21452), I(0x3f800000), I(0x3f800000),
        I(0x3f800000), I(0x00000000), I(0x3f800000), I(0x3f800000), L(-21440), I(0x00000000),
        I(0x3f800000), I(0x3f800000), L(-21388), I(0x00000000), I(0x3f800000), L(-21436),
        L(-21432), I(0x00000000), I(0x3f800000), I(0x3f800000), L(-21372), I(0x00000000),
        I(0x3f800000), L(-21420), L(-21416), I(0x00000000), I(0x3f800000), I(0x3f800000),
        L(-21368), I(0x00000000), I(0x3f800000), L(-21412), L(-21408), L(-21428), I(0x3f800000),
        I(0x3f800000), I(0x00000000), I(0x00000000), I(0x3f800000), L(-21404), L(-21400),
        L(-21424), I(0x3f800000), I(0x00000000), I(0x3f800000), I(0x00000000), I(0x3f800000),
        I(0x00000000), I(0x3f800000), I(0x00000000), I(0x3f800000), I(0x3f800000), I(0x00000000),
        I(0x00000000), I(0x3f800000), I(0x3f800000), I(0x00000000), I(0x00000000), I(0x3f800000),
        I(0x00000000), I(0x3f800000), I(0x3f800000), I(0x3f800000), L(-21512), I(0x3f800000),
        L(-21540), I(0x3f800000), I(0x3f800000), I(0x00000000), I(0x00000000), I(0x3f800000),
        I(0x3f800000), I(0x00000000), I(0x00000000), I(0x3f800000), I(0x3f800000), I(0x00000000),
        I(0x00000000), I(0x3f800000), I(0x3f800000), I(0x00000000), I(0x00000000), I(0x3f800000),
        I(0x3f800000), I(0x00000000), I(0x00000000), I(0x3f800000), I(0x00000000), I(0x00000000),
        I(0x00000000), I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000),
        I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000),
        I(0x3f800000), I(0x3f800000), I(0x00000000), I(0x00000000), I(0x00000000), I(0x3f800000),
        I(0x3f800000), I(0x00000000), I(0x00000000), I(0x3f800000), L(-21460), I(0x3f800000),
        L(-21484), I(0x3f800000), I(0x3f000000), I(0x3f800000), I(0x3f000000), I(0x3f800000),
        I(0x3f000000), I(0x3f800000), I(0x3f000000), I(0x3f800000), I(0x3f000000), I(0x3f800000),
        I(0x3f000000), I(0x3f800000), I(0x3f000000), I(0x3f800000), I(0x3f000000), I(0x3f800000),
        I(0x3f000000), I(0x3f800000), I(0x3f000000), I(0x3f800000), I(0x3f000000), I(0x3f800000),
        I(0x3f000000), I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000),
        I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000),
        I(0x00000000), I(0x3f800000), L(-21504), L(-21508), I(0x00000000), L(-21396),
        I(0x00000000), I(0x00000000), I(0x00000000), L(-21496), I(0x00000000), I(0x00000000),
        I(0x00000000), I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000),
        I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000),
        I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000),
        I(0x00000000), I(0x3f800000), I(0x00000000), I(0x3f800000), L(-21480), I(0x3f800000),
        I(0x00000000), I(0x3f800000), I(0x3f800000), I(0x00000000), I(0x00000000), I(0x3f800000),
        I(0x3f800000), I(0x00000000), I(0x00000000), I(0x3f800000), I(0x3f800000), I(0x3f800000),
        I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000),
        I(0x00000000), I(0x3f800000), I(0x00000000), I(0x3f800000), L(-21468), I(0x3f800000),
        L(-21488), I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x00000000), I(0x3f800000),
        I(0x3f800000), L(-21464), I(0x00000000), I(0x3f800000), I(0x3f800000), I(0x00000000),
        I(0x00000000), I(0x3f800000), L(-21476), L(-21472), L(-21492),
    ]),
    (0x004c8ac4, &[
        I(0x00000000), I(0x00000000), I(0x00000000), I(0x00000000), I(0x00000000), I(0x00000000),
        I(0x00000000), I(0x00000000), I(0x00000000), I(0x3f800000), L(-21364), L(-21364),
        L(-21364), I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000),
        L(-21360), L(-21360), L(-21360), I(0x3f800000), I(0x00000000), I(0x00000000),
        I(0x00000000), I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000),
        I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x00000000), I(0x00000000),
        I(0x00000000), I(0x3f800000), I(0x00000000), I(0x00000000), I(0x00000000), I(0x3f800000),
        I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000),
        I(0x3f800000), I(0x3f800000), L(-21356), I(0x3f800000), L(-21356), I(0x3f800000),
        L(-21500), I(0x3f800000), L(-21500), I(0x3f800000), I(0x3f800000), I(0x00000000),
        I(0x00000000), I(0x3f800000), I(0x3f800000), I(0x00000000), I(0x00000000),
    ]),
    (0x004c8d08, &[
        I(0x3f800000), I(0x3f800000), I(0x3f800000), I(0x3f800000),
    ]),
];

/// `gp`-relative words (`gp + offset`).
#[rustfmt::skip]
static GP_WORDS: &[(i16, Word)] = &[
    (0x1de0, I(0xffffffff)),
    (0x1de8, I(0x00000000)),
    (0x1dec, I(0x00000000)),
    (0x1df0, I(0x00000000)),
    (0x1df8, I(0x00000101)),
    (0x1e00, I(0x00000202)),
    (0x1e08, I(0x00000303)),
    (0x1e10, I(0x00000404)),
    (0x1e18, I(0x00000505)),
    (0x1e20, I(0x00000606)),
    (0x1e28, I(0x00000707)),
    (0x1e30, I(0x00000808)),
    (0x1e38, I(0x00000909)),
    (0x1e40, I(0x00000a0a)),
    (0x1e48, I(0x00000b0b)),
    (0x1e50, I(0x00000c0c)),
    (0x1e58, I(0x00000d0d)),
    (0x1e60, L(-21396)),
    (0x1e64, L(-21396)),
    (0x1e68, L(-21396)),
    (0x1e6c, L(-21396)),
];

/// `messageCenter_messageTable` (256 records of 0x18 bytes): the first four words, then the
/// addresses of the two names whose hashes fill `subject` and `body`.
#[rustfmt::skip]
static MESSAGES: [Message; 256] = [
    m([0x0, 0x1, 0x0, 0x3], 0x00474ee0, 0x00474ef8),
    m([0x1, 0x1, 0x0, 0x3], 0x00474ee0, 0x00474f10),
    m([0x2, 0x1, 0x0, 0x3], 0x00474ee0, 0x00474f28),
    m([0x3, 0x1, 0x0, 0x5], 0x00474ee0, 0x00474f40),
    m([0x4, 0x1, 0x0, 0x5], 0x00474ee0, 0x00474f58),
    m([0x5, 0x1, 0x0, 0x5], 0x00474ee0, 0x00474f70),
    m([0x6, 0x2, 0x0, 0x7], 0x00474ee0, 0x00474f88),
    m([0x7, 0x2, 0x0, 0x7], 0x00474ee0, 0x00474fa0),
    m([0x8, 0x2, 0x0, 0x7], 0x00474ee0, 0x00474fb8),
    m([0x9, 0x2, 0x0, 0x4], 0x00474ee0, 0x00474fd0),
    m([0xa, 0x2, 0x0, 0x4], 0x00474ee0, 0x00474fe8),
    m([0xb, 0x2, 0x0, 0x4], 0x00474ee0, 0x00475000),
    m([0xc, 0x3, 0x0, 0x8], 0x00474ee0, 0x00475018),
    m([0xd, 0x3, 0x0, 0x8], 0x00474ee0, 0x00475030),
    m([0xe, 0x3, 0x0, 0x8], 0x00474ee0, 0x00475048),
    m([0xf, 0x3, 0x0, 0x6], 0x00474ee0, 0x00475060),
    m([0x10, 0x3, 0x0, 0x6], 0x00474ee0, 0x00475078),
    m([0x11, 0x3, 0x0, 0x6], 0x00474ee0, 0x00475090),
    m([0x12, 0x4, 0x0, 0x3], 0x00474ee0, 0x00474ef8),
    m([0x13, 0x4, 0x0, 0x3], 0x00474ee0, 0x00474f10),
    m([0x14, 0x4, 0x0, 0x3], 0x00474ee0, 0x00474f28),
    m([0x15, 0x4, 0x0, 0x5], 0x00474ee0, 0x00474f40),
    m([0x16, 0x4, 0x0, 0x5], 0x00474ee0, 0x00474f58),
    m([0x17, 0x4, 0x0, 0x5], 0x00474ee0, 0x00474f70),
    m([0x18, 0x5, 0x0, 0x7], 0x00474ee0, 0x00474f88),
    m([0x19, 0x5, 0x0, 0x7], 0x00474ee0, 0x00474fa0),
    m([0x1a, 0x5, 0x0, 0x7], 0x00474ee0, 0x00474fb8),
    m([0x1b, 0x5, 0x0, 0x4], 0x00474ee0, 0x00474fd0),
    m([0x1c, 0x5, 0x0, 0x4], 0x00474ee0, 0x00474fe8),
    m([0x1d, 0x5, 0x0, 0x4], 0x00474ee0, 0x00475000),
    m([0x1e, 0x6, 0x0, 0x8], 0x00474ee0, 0x00475018),
    m([0x1f, 0x6, 0x0, 0x8], 0x00474ee0, 0x00475030),
    m([0x20, 0x6, 0x0, 0x8], 0x00474ee0, 0x00475048),
    m([0x21, 0x6, 0x0, 0x6], 0x00474ee0, 0x00475060),
    m([0x22, 0x6, 0x0, 0x6], 0x00474ee0, 0x00475078),
    m([0x23, 0x6, 0x0, 0x6], 0x00474ee0, 0x00475090),
    m([0x24, 0x7, 0x0, 0xc], 0x004750a8, 0x004750a8),
    m([0x25, 0x7, 0x0, 0xa], 0x004750c0, 0x004750d8),
    m([0x26, 0x7, 0x0, 0xa], 0x004750f0, 0x00475108),
    m([0x27, 0x7, 0x0, 0xa], 0x00475120, 0x00475130),
    m([0x28, 0x7, 0x0, 0xa], 0x00475140, 0x00475158),
    m([0x29, 0x7, 0x0, 0xa], 0x00475170, 0x00475188),
    m([0x2a, 0x7, 0x0, 0xa], 0x004751a0, 0x004751b8),
    m([0x2b, 0x7, 0x0, 0xa], 0x004751d0, 0x004751e0),
    m([0x2c, 0x7, 0x0, 0xa], 0x004751f0, 0x00475200),
    m([0x2d, 0x7, 0x0, 0xa], 0x00475210, 0x00475220),
    m([0x2e, 0x7, 0x0, 0xa], 0x00475230, 0x00475248),
    m([0x2f, 0x8, 0x0, 0xc], 0x00475260, 0x00475260),
    m([0x30, 0x8, 0x0, 0xa], 0x00475278, 0x00475288),
    m([0x31, 0x8, 0x0, 0xa], 0x00475298, 0x004752a8),
    m([0x32, 0x8, 0x0, 0xa], 0x004752b8, 0x004752d0),
    m([0x33, 0x8, 0x0, 0xa], 0x004752e8, 0x00475300),
    m([0x34, 0x8, 0x0, 0xa], 0x00475318, 0x00475330),
    m([0x35, 0x8, 0x0, 0xa], 0x00475348, 0x00475358),
    m([0x36, 0x8, 0x0, 0xa], 0x00475368, 0x00475378),
    m([0x37, 0x8, 0x0, 0xa], 0x00475388, 0x00475398),
    m([0x38, 0x8, 0x0, 0xa], 0x004753a8, 0x004753c0),
    m([0x39, 0x8, 0x0, 0xa], 0x004753d8, 0x004753e8),
    m([0x3a, 0x8, 0x0, 0xa], 0x004753f8, 0x00475408),
    m([0x3b, 0x8, 0x0, 0xa], 0x00475418, 0x00475428),
    m([0x3c, 0x8, 0x0, 0xa], 0x00475438, 0x00475450),
    m([0x3d, 0x8, 0x0, 0xa], 0x00475468, 0x00475480),
    m([0x3e, 0x8, 0x0, 0xa], 0x00475498, 0x004754b0),
    m([0x3f, 0x8, 0x0, 0xa], 0x004754c8, 0x004754d8),
    m([0x40, 0x9, 0x0, 0xc], 0x004754e8, 0x004754e8),
    m([0x41, 0x9, 0x0, 0xa], 0x00475500, 0x00475510),
    m([0x42, 0x9, 0x0, 0xa], 0x00475520, 0x00475538),
    m([0x43, 0x9, 0x0, 0xa], 0x00475550, 0x00475560),
    m([0x44, 0x9, 0x0, 0xa], 0x00475570, 0x00475588),
    m([0x45, 0x9, 0x0, 0xa], 0x004755a0, 0x004755b0),
    m([0x46, 0x9, 0x0, 0xa], 0x004755c0, 0x004755d0),
    m([0x47, 0xa, 0x0, 0xc], 0x004755e0, 0x004755e0),
    m([0x48, 0xa, 0x0, 0xa], 0x00475600, 0x00475610),
    m([0x49, 0xa, 0x0, 0xa], 0x00475620, 0x00475630),
    m([0x4a, 0xa, 0x0, 0xa], 0x00475640, 0x00475658),
    m([0x4b, 0xa, 0x0, 0xa], 0x00475670, 0x00475680),
    m([0x4c, 0xa, 0x0, 0xa], 0x00475690, 0x004756a8),
    m([0x4d, 0xb, 0x0, 0xc], 0x004756c0, 0x004756c0),
    m([0x4e, 0xb, 0x0, 0xa], 0x004756d0, 0x004756e0),
    m([0x4f, 0xb, 0x0, 0xa], 0x004756f0, 0x00475700),
    m([0x50, 0xb, 0x0, 0xa], 0x00475710, 0x00475720),
    m([0x51, 0xb, 0x0, 0xa], 0x00475730, 0x00475740),
    m([0x52, 0xb, 0x0, 0xa], 0x00475750, 0x00475760),
    m([0x53, 0xb, 0x0, 0xa], 0x00475770, 0x00475780),
    m([0x54, 0xb, 0x0, 0xa], 0x00475790, 0x004757a8),
    m([0x55, 0xc, 0x1, 0x0], 0x004757c0, 0x004757d8),
    m([0x56, 0xc, 0x1, 0x0], 0x004757c0, 0x004757e8),
    m([0x57, 0xc, 0x1, 0x0], 0x004757c0, 0x004757f8),
    m([0x58, 0xd, 0x1, 0x1], 0x004757c0, 0x00475808),
    m([0x59, 0xd, 0x1, 0x1], 0x004757c0, 0x00475818),
    m([0x5a, 0xd, 0x1, 0x1], 0x004757c0, 0x00475828),
    m([0x5b, 0xe, 0x1, 0x2], 0x004757c0, 0x00475838),
    m([0x5c, 0xe, 0x1, 0x2], 0x004757c0, 0x00475850),
    m([0x5d, 0xe, 0x1, 0x2], 0x004757c0, 0x00475868),
    m([0x5e, 0xf, 0x1, 0x3], 0x004757c0, 0x00475880),
    m([0x5f, 0xf, 0x1, 0x3], 0x004757c0, 0x00475890),
    m([0x60, 0xf, 0x1, 0x3], 0x004757c0, 0x004758a0),
    m([0x61, 0x10, 0x1, 0x4], 0x004757c0, 0x004758b0),
    m([0x62, 0x10, 0x1, 0x4], 0x004757c0, 0x004758c0),
    m([0x63, 0x10, 0x1, 0x4], 0x004757c0, 0x004758d0),
    m([0x64, 0x11, 0x1, 0x5], 0x004757c0, 0x004758e0),
    m([0x65, 0x11, 0x1, 0x5], 0x004757c0, 0x004758f0),
    m([0x66, 0x11, 0x1, 0x5], 0x004757c0, 0x00475900),
    m([0x67, 0x12, 0x1, 0x6], 0x004757c0, 0x00475910),
    m([0x68, 0x12, 0x1, 0x6], 0x004757c0, 0x00475920),
    m([0x69, 0x12, 0x1, 0x6], 0x004757c0, 0x00475930),
    m([0x6a, 0x13, 0x1, 0x7], 0x004757c0, 0x00475940),
    m([0x6b, 0x13, 0x1, 0x7], 0x004757c0, 0x00475950),
    m([0x6c, 0x13, 0x1, 0x7], 0x004757c0, 0x00475960),
    m([0x6d, 0x14, 0x1, 0x8], 0x004757c0, 0x00475970),
    m([0x6e, 0x14, 0x1, 0x8], 0x004757c0, 0x00475980),
    m([0x6f, 0x14, 0x1, 0x8], 0x004757c0, 0x00475990),
    m([0x70, 0x15, 0x1, 0x9], 0x004757c0, 0x004759a0),
    m([0x71, 0x15, 0x1, 0x9], 0x004757c0, 0x004759b0),
    m([0x72, 0x15, 0x1, 0x9], 0x004757c0, 0x004759c0),
    m([0x73, 0x16, 0x1, 0x3], 0x004759d0, 0x004759e8),
    m([0x74, 0x16, 0x1, 0x3], 0x004759d0, 0x00475a00),
    m([0x75, 0x16, 0x1, 0x5], 0x004759d0, 0x00475a10),
    m([0x76, 0x16, 0x1, 0x5], 0x004759d0, 0x00475a28),
    m([0x77, 0x17, 0x1, 0x7], 0x004759d0, 0x00475a40),
    m([0x78, 0x17, 0x1, 0x7], 0x004759d0, 0x00475a58),
    m([0x79, 0x17, 0x1, 0x4], 0x004759d0, 0x00475a70),
    m([0x7a, 0x17, 0x1, 0x4], 0x004759d0, 0x00475a88),
    m([0x7b, 0x18, 0x1, 0x8], 0x004759d0, 0x00475a98),
    m([0x7c, 0x18, 0x1, 0x8], 0x004759d0, 0x00475ab0),
    m([0x7d, 0x18, 0x1, 0x6], 0x004759d0, 0x00475ac0),
    m([0x7e, 0x18, 0x1, 0x6], 0x004759d0, 0x00475ad8),
    m([0x7f, 0x19, 0x1, 0x3], 0x004759d0, 0x004759e8),
    m([0x80, 0x19, 0x1, 0x3], 0x004759d0, 0x00475a00),
    m([0x81, 0x19, 0x1, 0x5], 0x004759d0, 0x00475a10),
    m([0x82, 0x19, 0x1, 0x5], 0x004759d0, 0x00475a28),
    m([0x83, 0x1a, 0x1, 0x7], 0x004759d0, 0x00475a40),
    m([0x84, 0x1a, 0x1, 0x7], 0x004759d0, 0x00475a58),
    m([0x85, 0x1a, 0x1, 0x4], 0x004759d0, 0x00475a70),
    m([0x86, 0x1a, 0x1, 0x4], 0x004759d0, 0x00475a88),
    m([0x87, 0x1b, 0x1, 0x8], 0x004759d0, 0x00475a98),
    m([0x88, 0x1b, 0x1, 0x8], 0x004759d0, 0x00475ab0),
    m([0x89, 0x1b, 0x1, 0x6], 0x004759d0, 0x00475ac0),
    m([0x8a, 0x1b, 0x1, 0x6], 0x004759d0, 0x00475ad8),
    m([0x8b, 0x1c, 0x1, 0x4], 0x0046e5f0, 0x00475af0),
    m([0x8c, 0x1c, 0x1, 0x4], 0x0046e5f0, 0x00475b08),
    m([0x8d, 0x1c, 0x1, 0x9], 0x0046e5f0, 0x00475b20),
    m([0x8e, 0x1c, 0x1, 0x9], 0x0046e5f0, 0x00475b38),
    m([0x8f, 0x1c, 0x1, 0x8], 0x0046e5f0, 0x00475b50),
    m([0x90, 0x1c, 0x1, 0x8], 0x0046e5f0, 0x00475b68),
    m([0x91, 0x1c, 0x1, 0x7], 0x0046e5f0, 0x00475b80),
    m([0x92, 0x1c, 0x1, 0x7], 0x0046e5f0, 0x00475b98),
    m([0x93, 0x1c, 0x1, 0x0], 0x0046e5f0, 0x00475bb0),
    m([0x94, 0x1c, 0x1, 0x0], 0x0046e5f0, 0x00475bc8),
    m([0x95, 0x1c, 0x1, 0x1], 0x0046e5f0, 0x00475be0),
    m([0x96, 0x1c, 0x1, 0x1], 0x0046e5f0, 0x00475bf8),
    m([0x97, 0x1c, 0x1, 0x6], 0x0046e5f0, 0x00475c10),
    m([0x98, 0x1c, 0x1, 0x6], 0x0046e5f0, 0x00475c28),
    m([0x99, 0x1c, 0x1, 0x2], 0x0046e5f0, 0x00475c40),
    m([0x9a, 0x1c, 0x1, 0x2], 0x0046e5f0, 0x00475c58),
    m([0x9b, 0x1d, 0x1, 0x2], 0x0046e5f0, 0x00475c70),
    m([0x9c, 0x1d, 0x1, 0x2], 0x0046e5f0, 0x00475c88),
    m([0x9d, 0x1d, 0x1, 0x6], 0x0046e5f0, 0x00475ca0),
    m([0x9e, 0x1d, 0x1, 0x6], 0x0046e5f0, 0x00475cb8),
    m([0x9f, 0x1d, 0x1, 0x1], 0x0046e5f0, 0x00475cd0),
    m([0xa0, 0x1d, 0x1, 0x1], 0x0046e5f0, 0x00475ce8),
    m([0xa1, 0x1d, 0x1, 0x0], 0x0046e5f0, 0x00475d00),
    m([0xa2, 0x1d, 0x1, 0x0], 0x0046e5f0, 0x00475d18),
    m([0xa3, 0x1d, 0x1, 0x7], 0x0046e5f0, 0x00475d30),
    m([0xa4, 0x1d, 0x1, 0x7], 0x0046e5f0, 0x00475d48),
    m([0xa5, 0x1d, 0x1, 0x8], 0x0046e5f0, 0x00475d60),
    m([0xa6, 0x1d, 0x1, 0x8], 0x0046e5f0, 0x00475d78),
    m([0xa7, 0x1d, 0x1, 0x9], 0x0046e5f0, 0x00475d90),
    m([0xa8, 0x1d, 0x1, 0x9], 0x0046e5f0, 0x00475da8),
    m([0xa9, 0x1d, 0x1, 0x4], 0x0046e5f0, 0x00475dc0),
    m([0xaa, 0x1d, 0x1, 0x4], 0x0046e5f0, 0x00475dd8),
    m([0xab, 0x1e, 0x1, 0x2], 0x0046e5f0, 0x00475df0),
    m([0xac, 0x1e, 0x1, 0x2], 0x0046e5f0, 0x00475e08),
    m([0xad, 0x1e, 0x1, 0x6], 0x0046e5f0, 0x00475e20),
    m([0xae, 0x1e, 0x1, 0x6], 0x0046e5f0, 0x00475e38),
    m([0xaf, 0x1e, 0x1, 0x5], 0x0046e5f0, 0x00475e50),
    m([0xb0, 0x1e, 0x1, 0x5], 0x0046e5f0, 0x00475e68),
    m([0xb1, 0x1e, 0x1, 0x1], 0x0046e5f0, 0x00475e80),
    m([0xb2, 0x1e, 0x1, 0x1], 0x0046e5f0, 0x00475e98),
    m([0xb3, 0x1e, 0x1, 0x3], 0x0046e5f0, 0x00475eb0),
    m([0xb4, 0x1e, 0x1, 0x3], 0x0046e5f0, 0x00475ec8),
    m([0xb5, 0x1e, 0x1, 0x0], 0x0046e5f0, 0x00475ee0),
    m([0xb6, 0x1e, 0x1, 0x0], 0x0046e5f0, 0x00475ef8),
    m([0xb7, 0x1e, 0x1, 0x8], 0x0046e5f0, 0x00475f10),
    m([0xb8, 0x1e, 0x1, 0x8], 0x0046e5f0, 0x00475f28),
    m([0xb9, 0x1e, 0x1, 0x9], 0x0046e5f0, 0x00475f40),
    m([0xba, 0x1e, 0x1, 0x9], 0x0046e5f0, 0x00475f58),
    m([0xbb, 0x1f, 0x1, 0x2], 0x0046e5f0, 0x00475f70),
    m([0xbc, 0x1f, 0x1, 0x2], 0x0046e5f0, 0x00475f88),
    m([0xbd, 0x1f, 0x1, 0x6], 0x0046e5f0, 0x00475fa0),
    m([0xbe, 0x1f, 0x1, 0x6], 0x0046e5f0, 0x00475fb8),
    m([0xbf, 0x1f, 0x1, 0x5], 0x0046e5f0, 0x00475fd0),
    m([0xc0, 0x1f, 0x1, 0x5], 0x0046e5f0, 0x00475fe8),
    m([0xc1, 0x1f, 0x1, 0x1], 0x0046e5f0, 0x00476000),
    m([0xc2, 0x1f, 0x1, 0x1], 0x0046e5f0, 0x00476018),
    m([0xc3, 0x1f, 0x1, 0x3], 0x0046e5f0, 0x00476030),
    m([0xc4, 0x1f, 0x1, 0x3], 0x0046e5f0, 0x00476048),
    m([0xc5, 0x1f, 0x1, 0x0], 0x0046e5f0, 0x00476060),
    m([0xc6, 0x1f, 0x1, 0x0], 0x0046e5f0, 0x00476078),
    m([0xc7, 0x1f, 0x1, 0x8], 0x0046e5f0, 0x00476090),
    m([0xc8, 0x1f, 0x1, 0x8], 0x0046e5f0, 0x004760a8),
    m([0xc9, 0x1f, 0x1, 0x9], 0x0046e5f0, 0x004760c0),
    m([0xca, 0x1f, 0x1, 0x9], 0x0046e5f0, 0x004760d8),
    m([0xcb, 0x20, 0x1, 0x2], 0x0046e5f0, 0x004760f0),
    m([0xcc, 0x20, 0x1, 0x2], 0x0046e5f0, 0x00476108),
    m([0xcd, 0x20, 0x1, 0x5], 0x0046e5f0, 0x00476120),
    m([0xce, 0x20, 0x1, 0x5], 0x0046e5f0, 0x00476138),
    m([0xcf, 0x20, 0x1, 0x1], 0x0046e5f0, 0x00476150),
    m([0xd0, 0x20, 0x1, 0x1], 0x0046e5f0, 0x00476168),
    m([0xd1, 0x20, 0x1, 0x3], 0x0046e5f0, 0x00476180),
    m([0xd2, 0x20, 0x1, 0x3], 0x0046e5f0, 0x00476198),
    m([0xd3, 0x20, 0x1, 0x0], 0x0046e5f0, 0x004761b0),
    m([0xd4, 0x20, 0x1, 0x0], 0x0046e5f0, 0x004761c8),
    m([0xd5, 0x20, 0x1, 0x7], 0x0046e5f0, 0x004761e0),
    m([0xd6, 0x20, 0x1, 0x7], 0x0046e5f0, 0x004761f8),
    m([0xd7, 0x20, 0x1, 0x9], 0x0046e5f0, 0x00476210),
    m([0xd8, 0x20, 0x1, 0x9], 0x0046e5f0, 0x00476228),
    m([0xd9, 0x20, 0x1, 0x4], 0x0046e5f0, 0x00476240),
    m([0xda, 0x20, 0x1, 0x4], 0x0046e5f0, 0x00476258),
    m([0xdb, 0x21, 0x1, 0x2], 0x0046e5f0, 0x00476270),
    m([0xdc, 0x21, 0x1, 0x2], 0x0046e5f0, 0x00476288),
    m([0xdd, 0x21, 0x1, 0x5], 0x0046e5f0, 0x004762a0),
    m([0xde, 0x21, 0x1, 0x5], 0x0046e5f0, 0x004762b8),
    m([0xdf, 0x21, 0x1, 0x1], 0x0046e5f0, 0x004762d0),
    m([0xe0, 0x21, 0x1, 0x1], 0x0046e5f0, 0x004762e8),
    m([0xe1, 0x21, 0x1, 0x3], 0x0046e5f0, 0x00476300),
    m([0xe2, 0x21, 0x1, 0x3], 0x0046e5f0, 0x00476318),
    m([0xe3, 0x21, 0x1, 0x0], 0x0046e5f0, 0x00476330),
    m([0xe4, 0x21, 0x1, 0x0], 0x0046e5f0, 0x00476348),
    m([0xe5, 0x21, 0x1, 0x7], 0x0046e5f0, 0x00476360),
    m([0xe6, 0x21, 0x1, 0x7], 0x0046e5f0, 0x00476378),
    m([0xe7, 0x21, 0x1, 0x9], 0x0046e5f0, 0x00476390),
    m([0xe8, 0x21, 0x1, 0x9], 0x0046e5f0, 0x004763a8),
    m([0xe9, 0x21, 0x1, 0x4], 0x0046e5f0, 0x004763c0),
    m([0xea, 0x21, 0x1, 0x4], 0x0046e5f0, 0x004763d8),
    m([0xeb, 0x22, 0x0, 0xb], 0x004763f0, 0x00476410),
    m([0xec, 0x22, 0x0, 0xb], 0x004763f0, 0x00476428),
    m([0xed, 0x23, 0x0, 0xb], 0x004763f0, 0x00476440),
    m([0xee, 0x23, 0x0, 0xb], 0x004763f0, 0x00476458),
    m([0xef, 0x24, 0x0, 0xb], 0x004763f0, 0x00476470),
    m([0xf0, 0x24, 0x0, 0xb], 0x004763f0, 0x00476488),
    m([0xf1, 0x25, 0x0, 0xb], 0x004763f0, 0x004764a0),
    m([0xf2, 0x25, 0x0, 0xb], 0x004763f0, 0x004764b8),
    m([0xf3, 0x26, 0x0, 0xb], 0x004763f0, 0x004764d0),
    m([0xf4, 0x26, 0x0, 0xb], 0x004763f0, 0x004764e8),
    m([0xf5, 0x27, 0x0, 0xb], 0x004763f0, 0x00476500),
    m([0xf6, 0x27, 0x0, 0xb], 0x004763f0, 0x00476518),
    m([0xf7, 0x34, 0x1, 0xb], 0x00476530, 0x00476548),
    m([0xf8, 0x35, 0x1, 0xb], 0x00476530, 0x00476548),
    m([0xf9, 0x36, 0x1, 0xb], 0x00476530, 0x00476568),
    m([0xfa, 0x37, 0x1, 0xb], 0x00476530, 0x00476568),
    m([0xfb, 0x38, 0x1, 0xb], 0x00476530, 0x00476588),
    m([0xfc, 0x39, 0x1, 0xb], 0x00476530, 0x00476598),
    m([0xfd, 0x3a, 0x1, 0xb], 0x00476530, 0x004765a8),
    m([0xfe, 0x3b, 0x1, 0xb], 0x00476530, 0x004765b8),
    m([0xff, 0x3c, 0x1, 0xb], 0x00476530, 0x004765c8),
];

/// The 41 name strings whose hashes fill the word table at `HASH_WORDS`.
#[rustfmt::skip]
static HASH_NAMES: [u32; 41] = [
    0x004765d8, 0x004a2778, 0x004a2780, 0x004a2788, 0x004765e8, 0x004765f8, 0x004a2790, 0x004a2798,
    0x004a27a0, 0x004a27a8, 0x004a27b0, 0x004a27b8, 0x004a27c0, 0x004a27c8, 0x004a27d0, 0x00476610,
    0x00476620, 0x00476630, 0x00476640, 0x00476640, 0x00476650, 0x004a27d8, 0x00476660, 0x00476670,
    0x00476680, 0x00476690, 0x004766a0, 0x004766b0, 0x004766c8, 0x004766e0, 0x004766f8, 0x00476718,
    0x00476730, 0x00476740, 0x00476758, 0x00476770, 0x00476788, 0x004767a8, 0x004767c0, 0x004767d8,
    0x004767f8,
];

/// `gTextPictDB` (nine records of 0x24 bytes): `(ident name, texture name, remaining seven words)`.
#[rustfmt::skip]
static TEXT_PICTS: [TextPict; 9] = [
    TextPict { ident: 0x004a27e0, texture: 0x004a27e8, rest: [0x0, 0x41a80000, 0x41a00000, 0x0, 0x0, 0x0, 0x0] },
    TextPict { ident: 0x004a27f0, texture: 0x00476640, rest: [0x0, 0x41a80000, 0x41a00000, 0x0, 0x0, 0x0, 0x0] },
    TextPict { ident: 0x004a27f8, texture: 0x00476810, rest: [0x0, 0x41a00000, 0x41a00000, 0x0, 0x0, 0x0, 0x0] },
    TextPict { ident: 0x004a2800, texture: 0x00476820, rest: [0x0, 0x41a80000, 0x41a00000, 0x0, 0x0, 0x0, 0x0] },
    TextPict { ident: 0x004a2808, texture: 0x004a2810, rest: [0x0, 0x41e00000, 0x41800000, 0x0, 0x0, 0x0, 0x0] },
    TextPict { ident: 0x004a2818, texture: 0x004a2820, rest: [0x0, 0x41e00000, 0x41800000, 0x0, 0x0, 0x0, 0x0] },
    TextPict { ident: 0x004a2828, texture: 0x004a2830, rest: [0x0, 0x41e00000, 0x41800000, 0x0, 0x0, 0x0, 0x0] },
    TextPict { ident: 0x004a2838, texture: 0x004a2840, rest: [0x0, 0x41e00000, 0x41800000, 0x0, 0x0, 0x0, 0x0] },
    TextPict { ident: 0x004a2848, texture: 0x004a27e8, rest: [0x0, 0x41a80000, 0x41a00000, 0x0, 0x0, 0x0, 0x0] },
];

/// `cHUDRadar_textureTable` (eleven records of 0x10 bytes): `(name, width, height, 0)`.
#[rustfmt::skip]
static TEXTURES: [Texture; 11] = [
    Texture { name: 0x00476830, rest: [0x41000000, 0x41000000, 0x0] },
    Texture { name: 0x00476840, rest: [0x422c0000, 0x41b80000, 0x0] },
    Texture { name: 0x00476850, rest: [0x41f00000, 0x41900000, 0x0] },
    Texture { name: 0x00476860, rest: [0x41c00000, 0x41700000, 0x0] },
    Texture { name: 0x004a2850, rest: [0x41a00000, 0x41400000, 0x0] },
    Texture { name: 0x00476870, rest: [0x42200000, 0x41000000, 0x0] },
    Texture { name: 0x004a2858, rest: [0x42200000, 0x41000000, 0x0] },
    Texture { name: 0x00476870, rest: [0x42200000, 0x41000000, 0x0] },
    Texture { name: 0x00476880, rest: [0x41880000, 0x41c00000, 0x0] },
    Texture { name: 0x00476890, rest: [0x41600000, 0x41980000, 0x0] },
    Texture { name: 0x004768a0, rest: [0x41600000, 0x41980000, 0x0] },
];

// ---------------------------------------------------------------------------------------------
// Candidates.

/// Nothing is installed yet: the orchestrator registers the entries of `CANDIDATES` after
/// qualification.
pub const TYPED: &[(u32, GuestFn, &'static str)] = &[
    (
        0x0020_e8e0,
        ov_state_overlay_render_a,
        "cOVStateOverlay_Render",
    ),
    (
        0x0020_e900,
        ov_state_overlay_update_a,
        "cOVStateOverlay_Update",
    ),
    (
        0x0021_27e8,
        static_init_destroy_a,
        "cOVStateOverlay_StaticInitDestroy",
    ),
    (0x0021_c640, ov_state_overlay_ctor_a, "cOVStateOverlay_ctor"),
    (
        0x0021_c678,
        ov_state_overlay_ctor_2_a,
        "cOVStateOverlay_ctor_2",
    ),
    (0x0021_c6d8, ov_state_overlay_dtor_a, "cOVStateOverlay_dtor"),
    (0x0021_c700, ov_state_overlay_v25_a, "cOVStateOverlay_v25"),
    (
        0x0022_2428,
        ov_state_overlay_global_ctors_a,
        "cOVStateOverlay_GlobalCtors",
    ),
];

/// The authored adapters (address, adapter, name): every one has a boundary test below.
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &'static str)] = &[
    (
        0x0020_e8e0,
        ov_state_overlay_render_a,
        "cOVStateOverlay_Render",
    ),
    (
        0x0020_e900,
        ov_state_overlay_update_a,
        "cOVStateOverlay_Update",
    ),
    (
        0x0021_27e8,
        static_init_destroy_a,
        "cOVStateOverlay_StaticInitDestroy",
    ),
    (0x0021_c640, ov_state_overlay_ctor_a, "cOVStateOverlay_ctor"),
    (
        0x0021_c678,
        ov_state_overlay_ctor_2_a,
        "cOVStateOverlay_ctor_2",
    ),
    (0x0021_c6d8, ov_state_overlay_dtor_a, "cOVStateOverlay_dtor"),
    (0x0021_c700, ov_state_overlay_v25_a, "cOVStateOverlay_v25"),
    (
        0x0022_2428,
        ov_state_overlay_global_ctors_a,
        "cOVStateOverlay_GlobalCtors",
    ),
];

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes};
    use ssx3_ee as ee;
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3};
    use std::ptr::addr_of_mut;

    // This module's private data range, gate word and magic (assignments.json, writer 1).
    const DATA: u32 = 0x0140_0000;
    const GATE: u32 = 0x0140_f000;
    const MAGIC: u32 = 0x4e31_3701;
    /// The state object (random contents) and the objects its fields point to.
    const THIS: u32 = DATA;
    const APP_OBJ: u32 = DATA + 0x1000;
    const GAME_OBJ: u32 = DATA + 0x1100;
    const ANSWERS: u32 = DATA + 0x2000;
    const COUNT: u32 = DATA + 0x2800;
    const UNWIND_AT: u32 = DATA + 0x2804;
    const RESULT: u32 = DATA + 0x2810;
    const GAME_GP: u32 = crate::difftest::GAME_GP;

    /// A pointer with its upper half as compiled 64-bit code could leave it.
    fn wide(pointer: u32, seed: u32) -> u64 {
        match seed % 3 {
            0 => pointer as u64,
            1 => 0x1234_5678_0000_0000 | pointer as u64,
            _ => 0xffff_ffff_0000_0000 | pointer as u64,
        }
    }

    /// The test's `map`: every call is compared as it is.
    fn keep(_c: &mut Cpu, _call: &[u64; 7]) -> fakes::Map {
        fakes::Map::Keep
    }

    macro_rules! fake_slots {
        ($(($name:ident, $module:ident, $slot:ident, $old:ident, $target:expr)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($name), ee::$module::$old);
                    }
                    fake(c, $target);
                }
            )*

            fn install_fakes() {
                $(fakes::hook(
                    addr_of_mut!(ee::$module::$slot), $name, fakes::prev_cell($name),
                );)*
            }
        };
    }

    // Every guest callee of the candidates: the callees answer from a per-seed table.
    fake_slots!(
        (
            fake_0039e2a0,
            s13,
            OVERRIDE_0039E2A0,
            f_0039e2a0__generated,
            UI_STATE_CTOR
        ),
        (
            fake_0039e390,
            s13,
            OVERRIDE_0039E390,
            f_0039e390__generated,
            UI_STATE_DTOR
        ),
        (
            fake_0039e510,
            s13,
            OVERRIDE_0039E510,
            f_0039e510__generated,
            UI_STATE_UPDATE
        ),
        (
            fake_0039e6b8,
            s13,
            OVERRIDE_0039E6B8,
            f_0039e6b8__generated,
            UI_STATE_RENDER
        ),
        (
            fake_00231840,
            s06,
            OVERRIDE_00231840,
            f_00231840__generated,
            ACTIVATE_PAUSE_MENU
        ),
        (
            fake_002127e8,
            s05,
            OVERRIDE_002127E8,
            f_002127e8__generated,
            STATIC_INIT_DESTROY
        ),
    );

    fn fake(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(COUNT);
        assert!(n < 64, "unbounded fixture");
        c.bus.write32(COUNT, n + 1);
        fakes::fake_call(c, target);
        c.g[ssx3_ee_rt::cpu::reg::V0][0] = c.bus.read64(ANSWERS + 8 * n);
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    fn fill_random(c: &mut Cpu, rng: &mut difftest::Rng, base: u32, bytes: u32) {
        for offset in (0..bytes).step_by(4) {
            c.bus.write32(base + offset, rng.next_u32());
        }
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut rng = fakes::machine(c, seed, 0x4e31_3701_0000_0000 ^ entry as u64, 0);
        difftest::elf_image(c);
        install_fakes();
        c.bus.write32(GATE, MAGIC);
        c.pc = entry;
        c.bus.write32(COUNT, 0);
        c.bus
            .write32(UNWIND_AT, if seed < 16 { u32::MAX } else { seed % 3 });
        // Random contents, then the structure the candidates read.
        fill_random(c, &mut rng, THIS, 0x1000);
        fill_random(c, &mut rng, APP_OBJ, 0x100);
        fill_random(c, &mut rng, GAME_OBJ, 0x100);
        // The callee answers: zero, one, pointers, wide and negative words.
        for n in 0..64u32 {
            let value: u64 = match rng.next_u32() % 8 {
                0 | 1 => 0,
                2 => 1,
                3 | 4 => wide(THIS, rng.next_u32()),
                5 => u64::MAX,
                6 => 0x1_0000_0000 | rng.next_u32() as u64,
                _ => rng.next_u32() as u64,
            };
            c.bus.write64(ANSWERS + 8 * n, value);
        }
        // `SSXApp` and its `Game`: a pointer, a null and a word with the top bit set (`lw`
        // sign-extends it into the argument).
        c.bus.write32(GAME_GP.wrapping_sub(0x848), APP_OBJ);
        c.bus.write32(
            APP_OBJ + APP_GAME,
            [GAME_OBJ, 0, 0x8000_1230, 0xffff_ffff][seed as usize % 4],
        );
        // The chat buffer's source halfword.
        c.bus.write16(STR_SP_B, rng.next_u32() as u16);
        // The state's `mAllowPauseMenu` word: boolean-looking and not.
        c.bus.write32(
            THIS + STATE_ALLOW_PAUSE_MENU,
            [0u32, 1, 0xffff_ffff, 0x8000_0000, 0x7fff_ffff, 2][seed as usize % 6],
        );
        // Argument lanes: whole random registers, the first a (wide) state pointer.
        let random = (rng.next_u32() as u64) << 32 | rng.next_u32() as u64;
        c.g[A0][0] = wide(THIS, seed);
        c.g[A1][0] = random;
        c.g[A2][0] = random.rotate_left(17);
        c.g[A3][0] = random.rotate_left(33);
        c.f[12] = rng.next_u32();
        c.f[13] = rng.next_u32();
    }

    macro_rules! boundary_test {
        ($name:ident, $entry:expr, $old:path, $new:path, $seeds:expr) => {
            #[test]
            fn $name() {
                fn old(c: &mut Cpu) {
                    $old(c);
                    c.bus.write64(RESULT, c.g[ssx3_ee_rt::cpu::reg::V0][0]);
                }
                fn new(c: &mut Cpu) {
                    $new(c);
                    c.bus.write64(RESULT, c.g[ssx3_ee_rt::cpu::reg::V0][0]);
                }
                fakes::boundary_mapped(
                    old,
                    new,
                    $seeds,
                    &|c, seed| setup(c, seed, $entry),
                    keep,
                    &[],
                );
            }
        };
    }

    // Branch coverage: the wrappers and constructors have no branches; the fixture varies the
    // argument lanes (whole 64-bit random words and wide pointers), the `Game` pointer (a
    // pointer, null, a word with the top bit set), the callee answers (zero, one, pointers,
    // wide and negative words) and, from seed 16 on, unwinds the first, second or third call.
    boundary_test!(
        ov_state_overlay_render_boundary,
        0x0020_e8e0,
        ee::s05::f_0020e8e0__generated,
        ov_state_overlay_render_a,
        24
    );
    boundary_test!(
        ov_state_overlay_update_boundary,
        0x0020_e900,
        ee::s05::f_0020e900__generated,
        ov_state_overlay_update_a,
        48
    );
    boundary_test!(
        ov_state_overlay_ctor_boundary,
        0x0021_c640,
        ee::s05::f_0021c640__generated,
        ov_state_overlay_ctor_a,
        32
    );
    boundary_test!(
        ov_state_overlay_ctor_2_boundary,
        0x0021_c678,
        ee::s05::f_0021c678__generated,
        ov_state_overlay_ctor_2_a,
        48
    );
    boundary_test!(
        ov_state_overlay_dtor_boundary,
        0x0021_c6d8,
        ee::s05::f_0021c6d8__generated,
        ov_state_overlay_dtor_a,
        32
    );
    boundary_test!(
        ov_state_overlay_v25_boundary,
        0x0021_c700,
        ee::s05::f_0021c700__generated,
        ov_state_overlay_v25_a,
        24
    );
    boundary_test!(
        ov_state_overlay_global_ctors_boundary,
        0x0022_2428,
        ee::s05::f_00222428__generated,
        ov_state_overlay_global_ctors_a,
        24
    );

    // -----------------------------------------------------------------------------------------
    // cOVStateOverlay_StaticInitDestroy: the real generated body against the typed one, with
    // the real callees (`StrHash` with its `StrHashElf` leaf, `memset`,
    // `OVStateStatic_InitRecord`) running on the old side.
    // The typed body folds those three calls away (a hash and a six-word reset are native Rust,
    // the `memset` cleared a dead stack temporary), so the map drops their records from the old
    // body's log; nothing else is called, so the logs are empty and the RAM carries the test.

    /// `StrHash` (0x317670) and its internal leaf `StrHashElf` (0x317618, the real call the
    /// trace records inside it; `ui_boundaries::str_hash_boundary` maps the same pair),
    /// `memset` and `OVStateStatic_InitRecord`: internal to the typed body. Their RAM effect is
    /// compared (the hashes and the rider-slot words land in the tables), only the call records
    /// are dropped.
    fn drop_internal(_c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        match call[0] as u32 {
            0x0031_7670 | 0x0031_7618 | 0x0041_6210 | 0x0021_cb70 => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    /// The RAM the old body writes: the vector words and tables from `0x4c6888` to `0x4c8d18`.
    const TABLES: u32 = 0x004c_6800;
    const TABLES_BYTES: u32 = 0x4c8d40 - 0x4c6800;
    /// The `.lit4`/`.sdata` constants (`gp - 0x5600` ..) the body copies, and the `gp`-relative
    /// words it writes (`gp + 0x1de0` ..).
    const LIT_FROM: i32 = -0x5600;
    const LIT_BYTES: u32 = 0x400;
    const GP_FROM: i32 = 0x1dc0;
    const GP_BYTES: u32 = 0xc0;

    /// `(initialize, priority)` per seed: the full path with different argument words (a whole
    /// register, a nonzero value whose low word is zero), and every way to skip.
    fn static_arguments(seed: u32) -> (u64, u64) {
        match seed % 10 {
            0 | 1 | 8 => (1, 0xffff),
            2 => (5, 0xffff),
            3 => (0x1_0000_0000, 0xffff),
            4 => (u64::MAX, 0xffff),
            5 => (0, 0xffff),
            6 => (1, 0xfffe),
            7 => (1, 0x1_0000_ffff),
            _ => (0xffff_ffff, 0xffff),
        }
    }

    fn static_setup(c: &mut Cpu, seed: u32) {
        let mut rng = fakes::machine(c, seed, 0x4e31_3701_0000_0000 ^ 0x0021_27e8, 0);
        difftest::elf_image(c);
        // Random garbage where the body writes and in the constants it copies: a word the typed
        // body forgets or takes from the wrong `gp` offset shows in the RAM diff.
        fill_random(c, &mut rng, TABLES, TABLES_BYTES);
        let lit = gp_at(c, LIT_FROM);
        fill_random(c, &mut rng, lit, LIT_BYTES);
        let sdata = gp_at(c, GP_FROM);
        fill_random(c, &mut rng, sdata, GP_BYTES);
        let (initialize, priority) = static_arguments(seed);
        c.g[A0][0] = initialize;
        c.g[A1][0] = priority;
        c.pc = 0x0021_27e8;
    }

    #[test]
    fn static_init_destroy_boundary() {
        fn old(c: &mut Cpu) {
            let (initialize, priority) = (c.g[A0][0], c.g[A1][0]);
            ee::s05::f_002127e8__generated(c);
            // The full path really ran on the old side (message 0's `groupIndex`).
            let ran = initialize != 0 && priority == 0xffff;
            assert_eq!(
                c.bus.read32(MESSAGE_TABLE + 4) == 1,
                ran,
                "old body path for {initialize:#x}, {priority:#x}"
            );
        }
        fn new(c: &mut Cpu) {
            static_init_destroy_a(c);
        }
        fakes::boundary_mapped(
            old,
            new,
            40,
            &|c, seed| static_setup(c, seed),
            drop_internal,
            &[],
        );
    }

    /// The word counts and table addresses the typed body relies on.
    #[test]
    fn static_tables_are_consistent() {
        assert_eq!(MESSAGES.len(), 256);
        assert_eq!(MESSAGE_TABLE + MESSAGE_RECORD * 256, 0x004c_8408);
        assert_eq!(HASH_NAMES.len(), 41);
        assert_eq!(TEXT_PICT_DB + TEXT_PICT_RECORD * 9, 0x004c_8ac4);
        assert_eq!(
            RIDER_SLOTS + RIDER_SLOT_BYTES * RIDER_SLOT_COUNT,
            TEXTURE_TABLE
        );
        assert_eq!(TEXTURE_TABLE + TEXTURE_RECORD * 11, 0x004c_8d08);
        let words: usize = VECTOR_RUNS.iter().map(|(_, words)| words.len()).sum();
        assert_eq!(words, 601);
        assert_eq!(GP_WORDS.len(), 21);
    }
}
