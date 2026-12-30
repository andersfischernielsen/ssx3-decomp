//! n18 writer 6: the `cFEStateTrophyRoom` and `MemCardStateBase` families, the
//! `OVScreenPauseFreeride` and `OVScreenBCFail` screens, `cOVStateOverlay`, the `GameUI_*`
//! screen openers and `GameStateFinish_Update`.
//!
//! Persistent guest layouts (the state and screen objects, the widgets, the global words) keep
//! their addresses and field offsets and are reached through named offsets; every temporary is a
//! Rust local. Calls into code that is not typed here stay address bridges that prepare the
//! argument lanes the old body had defined (a forwarded `a0`, the widget a vtable call was made
//! on, a value loaded from a state field); lanes the old body only left stale are not
//! reproduced (the boundary oracle accepts that and the argument audit lists them). Nothing here
//! charges cycles, opens guest stack frames or services kernel objects.
//!
//! Left legacy (exact reasons in `target/gate/native/n18/festatesmisc_6/report.txt`): the three text
//! producers `SetEventName`, `SetEventStatText` and `InstallCallbacks` (callee-written stack scratch
//! read back across calls), `GameStateFinish_Update` (VU0 macro instructions) and, not attempted,
//! `OnWidgetCreated`, `OVScreenPauseFreeride_OnWidgetAction` and `GameUI_PushPopupScreen`.
//! `OVScreenPauseFreeride_OnActivate` and `_Init` format and hash their row names natively (the old
//! bodies used `sprintf`/`memset` on a private stack buffer for one `StrHash`).
//!
//! `TYPED` lists the installed entries; every authored adapter is also in the test-only
//! `CANDIDATES`.

use crate::abi;
use crate::call::Unwound;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::{A0, T0};
use ssx3_ee_rt::cpu::reg::{GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::gamemode::read_game_mode_man;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::GameModule;
use ssx3_game_base::replay::replay_state;
use ssx3_game_base::scratch::lend;
use ssx3_game_base::wscript_state::with_wscript_man;

type R<T> = Result<T, Unwound>;

// ---------------------------------------------------------------------------------------------
// Shared helpers.

/// `base + field` as a guest address.
fn at(base: u64, field: u32) -> u32 {
    (base as u32).wrapping_add(field)
}

/// `addiu`: `base + imm`, sign-extended into a whole register.
fn addi(base: u64, imm: i32) -> u64 {
    sx((base as u32).wrapping_add(imm as u32))
}

/// `addu`: the low words added, sign-extended.
fn add32(a: u64, b: u32) -> u64 {
    sx((a as u32).wrapping_add(b))
}

/// `lui hi; addiu lo`: the address a pair of instructions builds.
const fn la(hi: u32, lo: i32) -> u32 {
    hi.wrapping_add(lo as u32)
}

/// A typed word of the game module at `module` (what `lw` of the field would give: sign-extended).
fn game_module_word(c: &mut Cpu, module: u64, f: impl FnOnce(&GameModule) -> u32) -> u64 {
    sx(c.read_object::<GameModule, _>(module as u32, f))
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
    Ok(icall(c, target, &Args::whole_zeroed(args, 4))?.v0)
}

/// The `{ i16 delta; i16; u32 fn }` slot at byte offset `slot` of the table at
/// `object + vtable_field`: the adjusted `this` and the target (table, delta, target read in the
/// order the compiled code reads them).
fn vslot(c: &mut Cpu, object: u64, vtable_field: u32, slot: u32) -> (u64, u32) {
    let table = rd(c, object, vtable_field) as u32;
    let delta = c.lh(table.wrapping_add(slot));
    let target = c.lw(table.wrapping_add(slot + 4)) as u32;
    (sx((object as u32).wrapping_add(delta as u32)), target)
}

/// Call the virtual method at byte offset `slot` of `object`'s table (`this = object + delta`,
/// the table pointer at `object + vtable_field`); `args` follow `this` in a1...
fn vcall(c: &mut Cpu, object: u64, vtable_field: u32, slot: u32, args: &[u64]) -> R<u64> {
    let (receiver, target) = vslot(c, object, vtable_field, slot);
    let mut full = [0u64; 8];
    full[0] = receiver;
    full[1..=args.len()].copy_from_slice(args);
    call(c, target, &full[..=args.len()])
}

/// A virtual call on a UI widget (the vtable pointer sits at `+8`).
fn wcall(c: &mut Cpu, widget: u64, slot: u32, args: &[u64]) -> R<u64> {
    vcall(c, widget, VTABLE, slot, args)
}

// Adapters: read the registers, run the typed function, write `v0` and return.

// ---------------------------------------------------------------------------------------------
// Addresses and layouts shared by several functions.

/// Object layout shared by the UI states, screens and widgets: the vtable pointer at `+8`.
const VTABLE: u32 = 0x08;
/// The UI state's engine/factory (`+0x10`) and screen (`+0x40`).
const ENGINE: u32 = 0x10;
const SCREEN: u32 = 0x40;
/// Widget slot: `SetVisible(widget, flag)` (delta at `+0x48`, target at `+0x4c`).
const WIDGET_SET_VISIBLE: u32 = 0x48;

const STR_HASH: u32 = 0x0031_7670;
const CREATE_SCREEN: u32 = 0x0039_7cc0;
const START_SCREEN: u32 = 0x0039_c870;
const UISTATE_CTOR: u32 = 0x0039_e2a0;
const UISTATE_ON_ACTIVATE: u32 = 0x0039_e4c0;
const UISTATE_UPDATE: u32 = 0x0039_e510;
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;

// ---------------------------------------------------------------------------------------------
// cFEStateTrophyRoom (festatetrophyroom.cpp): the screen, the selection and the trophy images.

/// The trophy room state's fields: the player byte, the profile byte, the image and info widgets,
/// the character, peak and kind words, the pending-request count, the five texture handles, the
/// five image-request handles and the selected row.
const TR_PLAYER: u32 = 0x15;
const TR_PROFILE: u32 = 0x44;
const TR_IMAGE: u32 = 0x48;
const TR_INFO: u32 = 0x4c;
const TR_CHARACTER: u32 = 0x50;
const TR_PEAK: u32 = 0x54;
const TR_KIND: u32 = 0x58;
const TR_PENDING: u32 = 0x5c;
const TR_TEXTURES: u32 = 0x60;
const TR_REQUESTS: u32 = 0x74;
const TR_SELECTION: u32 = 0x9c;
/// The widget field the list rows keep their row number in.
const WIDGET_DATA: u32 = 0x18;
/// The widget the image texture is stored in: the texture handle and a cleared word.
const IMAGE_TEXTURE: u32 = 0x78;
const IMAGE_TEXTURE_AUX: u32 = 0x7c;
/// `gp - 0x848`: the application object, whose `+0x7c` module holds the image banks at `+0x1a70`.
const GP_APP: i32 = -0x848;
const APP_MODULE: u32 = 0x7c;
const MODULE_BANKS: u32 = 0x1a70;
/// `gp - 0x854`: the graphics object, whose `+0x10d8` table has the texture import (`+0x170`) and
/// release (`+0x190`) slots.
const GP_GRAPHICS: i32 = -0x854;
const GFX_VTABLE: u32 = 0x10d8;
const GFX_IMPORT_TEXTURE: u32 = 0x170;
/// The name the imported trophy texture gets.
const STR_TROPHY_TEXTURE: u64 = 0x004a_1ff8;
/// The state manager of the engine.
const ENGINE_STATE_MANAGER: u32 = 0x18;
/// The `"..."` screen name the trophy room opens.
const STR_TROPHY_SCREEN: u64 = 0x0046_76c8;
/// The BELibrary interface the trophy queries go through.
const BE_TROPHY_INTERFACE: u64 = 0x0d;

const TROPHY_LOAD_TEXTURES: u32 = 0x001d_4a20;
const TROPHY_SHOW_IMAGE: u32 = 0x001d_47a0;
const TROPHY_REQUEST_IMAGES: u32 = 0x001d_4918;
const TROPHY_SET_EVENT_STAT_TEXT: u32 = 0x001c_e9e0;
const TROPHY_QUERY_REWARD: u32 = 0x001c_ed90;
const PEAK_MEDAL: u32 = 0x0015_7bf0;
const RELEASE_IMAGE: u32 = 0x0019_dc20;
const IMAGE_READY: u32 = 0x0019_e238;
const IMAGE_DATA: u32 = 0x0019_e2b0;

/// `cFEStateTrophyRoom_Init` (0x1d4368): creates the trophy room's screen on the state's engine
/// (the engine word is read before the hash call) and starts it. Returns the last call's `v0`
/// (the zero screen when it could not be created).
pub fn trophy_init(c: &mut Cpu, this: u64) -> R<Option<u64>> {
    let engine = rd(c, this, ENGINE);
    let name = call(c, STR_HASH, &[STR_TROPHY_SCREEN])?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, name, 0])?;
    wr(c, this, SCREEN, screen);
    if screen == 0 {
        return Ok(Some(screen));
    }
    Ok(Some(call(c, START_SCREEN, &[screen, 0, 0])?))
}
pub fn trophy_init_a(c: &mut Cpu) {
    adapt(c, trophy_init_a_entry)
}

fn trophy_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(trophy_init(c, this)?.map_or(Out::VOID, Out::raw))
}

/// `cFEStateTrophyRoom_OnActivate` (0x1d43d0): `cUIState_OnActivate(this)` and its answer.
pub fn trophy_on_activate(c: &mut Cpu, this: u64) -> R<u64> {
    call(c, UISTATE_ON_ACTIVATE, &[this])
}
pub fn trophy_on_activate_a(c: &mut Cpu) {
    adapt(c, trophy_on_activate_a_entry)
}

fn trophy_on_activate_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(trophy_on_activate(c, this)?))
}

/// `cFEStateTrophyRoom_Update` (0x1d4760): loads the pending trophy textures while any image
/// request is outstanding, then `cUIState_Update(this)`.
pub fn trophy_update(c: &mut Cpu, this: u64) -> R<u64> {
    if (rd(c, this, TR_PENDING) as i64) > 0 {
        call(c, TROPHY_LOAD_TEXTURES, &[this])?;
    }
    call(c, UISTATE_UPDATE, &[this])
}
pub fn trophy_update_a(c: &mut Cpu) {
    adapt(c, trophy_update_a_entry)
}

fn trophy_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(trophy_update(c, this)?))
}

/// `cFEStateTrophyRoom_ShowTrophyInfo` (0x1d4890): without an info widget `v0` is left alone;
/// with one, a zero selection hides it and any other shows it and fills in the event's stat text
/// for row `selection - 1`.
pub fn trophy_show_info(c: &mut Cpu, this: u64, selection: u64) -> R<Option<u64>> {
    let info = rd(c, this, TR_INFO);
    if info == 0 {
        return Ok(None);
    }
    if selection == 0 {
        return Ok(Some(wcall(c, info, WIDGET_SET_VISIBLE, &[0, info])?));
    }
    wcall(c, info, WIDGET_SET_VISIBLE, &[1, info])?;
    let kind = rd(c, this, TR_KIND);
    let profile = c.lb(at(this, TR_PROFILE));
    let character = rd(c, this, TR_CHARACTER);
    let peak = rd(c, this, TR_PEAK);
    let info = rd(c, this, TR_INFO);
    Ok(Some(call(
        c,
        TROPHY_SET_EVENT_STAT_TEXT,
        &[
            info,
            profile,
            character,
            peak,
            kind,
            add32(selection, u32::MAX),
        ],
    )?))
}
pub fn trophy_show_info_a(c: &mut Cpu) {
    adapt(c, trophy_show_info_a_entry)
}

fn trophy_show_info_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let selection = a.d(1);
    Ok(trophy_show_info(c, this, selection)?.map_or(Out::VOID, Out::raw))
}

/// `cFEStateTrophyRoom_ShowTrophyImage` (0x1d47a0): picks the texture handle for `selection` (a
/// negative one or an unavailable one hides the image widget; a zero one asks the peak's medal
/// query and uses texture 0, a positive one asks the event's reward and uses its texture), then
/// shows or hides the image widget, storing the handle in it when shown.
pub fn trophy_show_image(c: &mut Cpu, this: u64, selection: u64) -> R<Option<u64>> {
    let mut texture = u64::MAX;
    if (selection as i64) >= 0 {
        if selection != 0 {
            let profile = c.lb(at(this, TR_PROFILE));
            let character = rd(c, this, TR_CHARACTER);
            let peak = rd(c, this, TR_PEAK);
            let kind = rd(c, this, TR_KIND);
            let reward = call(
                c,
                TROPHY_QUERY_REWARD,
                &[profile, character, peak, kind, add32(selection, u32::MAX)],
            )?;
            let index = (reward as u32).wrapping_add(1);
            if reward != u64::MAX {
                texture = c.lw(at(this, TR_TEXTURES).wrapping_add(index << 2));
            }
        } else {
            let backend = call(c, BE_GET_INSTANCE, &[])?;
            let interface = call(c, BE_GET_INTERFACE, &[backend, BE_TROPHY_INTERFACE])?;
            let profile = c.lb(at(this, TR_PROFILE));
            let character = rd(c, this, TR_CHARACTER);
            let peak = rd(c, this, TR_PEAK);
            let kind = rd(c, this, TR_KIND);
            let medal = call(c, PEAK_MEDAL, &[interface, profile, character, peak, kind])?;
            if medal != 0 {
                texture = rd(c, this, TR_TEXTURES);
            }
        }
    }
    if (texture as i64) >= 0 {
        let image = rd(c, this, TR_IMAGE);
        wcall(c, image, WIDGET_SET_VISIBLE, &[1, image])?;
        let image = rd(c, this, TR_IMAGE);
        wr(c, image, IMAGE_TEXTURE, texture);
        wr(c, image, IMAGE_TEXTURE_AUX, 0);
        return Ok(Some(image));
    }
    let image = rd(c, this, TR_IMAGE);
    Ok(Some(wcall(c, image, WIDGET_SET_VISIBLE, &[0, image])?))
}
pub fn trophy_show_image_a(c: &mut Cpu) {
    adapt(c, trophy_show_image_a_entry)
}

fn trophy_show_image_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let selection = a.d(1);
    Ok(trophy_show_image(c, this, selection)?.map_or(Out::VOID, Out::raw))
}

/// `cFEStateTrophyRoom_LoadTrophyTextures` (0x1d4a20): for each of the five image requests that is
/// outstanding (non-negative) and ready, imports the image into a texture, stores the texture
/// handle, releases the request, counts it done and refreshes the shown image. Leaves the last
/// request's final `v0`.
pub fn trophy_load_textures(c: &mut Cpu, this: u64) -> R<Option<u64>> {
    let app = gpw(c, GP_APP);
    let module = rd(c, app, APP_MODULE);
    let banks = add32(module, MODULE_BANKS);
    let mut result = 0u64;
    for k in 0..5u32 {
        let request = at(this, TR_REQUESTS).wrapping_add(4 * k);
        let handle = c.lw(request);
        result = handle;
        if (handle as i64) >= 0 {
            let character = rd(c, this, TR_CHARACTER);
            let ready = call(c, IMAGE_READY, &[banks, character, handle])?;
            result = ready;
            if ready != 0 {
                let character = rd(c, this, TR_CHARACTER);
                let handle = c.lw(request);
                let data = call(c, IMAGE_DATA, &[banks, character, handle])?;
                let offset = rd(c, data, 0x14);
                let graphics = gpw(c, GP_GRAPHICS);
                let pixels = add32(data, offset as u32);
                let texture = vcall(
                    c,
                    graphics,
                    GFX_VTABLE,
                    GFX_IMPORT_TEXTURE,
                    &[pixels, STR_TROPHY_TEXTURE, 0, 1, u64::MAX],
                )?;
                c.sw(request.wrapping_sub(0x14), texture);
                let character = rd(c, this, TR_CHARACTER);
                let handle = c.lw(request);
                call(c, RELEASE_IMAGE, &[banks, character, handle])?;
                c.sw(request, u64::MAX);
                let pending = rd(c, this, TR_PENDING);
                let selection = rd(c, this, TR_SELECTION);
                wr(c, this, TR_PENDING, add32(pending, u32::MAX));
                result = call(c, TROPHY_SHOW_IMAGE, &[this, selection])?;
            }
        }
    }
    Ok(Some(result))
}
pub fn trophy_load_textures_a(c: &mut Cpu) {
    adapt(c, trophy_load_textures_a_entry)
}

fn trophy_load_textures_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(trophy_load_textures(c, this)?.map_or(Out::VOID, Out::raw))
}

/// The trophy room's state id word (`+0xc`) and the vtable its constructor stores.
const STATE_ID: u32 = 0x0c;
const TROPHY_STATE_ID: u64 = 0x2d;
const TROPHY_VTABLE: u32 = la(0x0047_0000, -0x6948);
/// The custom object's player lookup (`GetPlayerForProfile(custom, profile)`) and the BELibrary
/// interface-1 character lookup (`GetCharacter(interface, profile)`), whose interface has a
/// notification slot at `+0x10` of the table at `+0xc`.
const GET_PLAYER: u32 = 0x001a_1cd0;
const GET_CHARACTER: u32 = 0x0014_7488;
const BE_CHARACTER_INTERFACE: u64 = 0x01;
const INTERFACE_VTABLE: u32 = 0x0c;
const INTERFACE_NOTIFY: u32 = 0x10;
/// The medal queries `QueryEventReward` dispatches to, and the table of medal bytes it reads
/// (two per event, ten per kind, forty per peak).
const COLLECTIBLES_MEDAL: u32 = 0x0015_89b0;
const MISSION_MEDAL: u32 = 0x0015_8a50;
const EARNINGS_MEDAL: u32 = 0x0015_8af0;
const TRACK_MEDAL: u32 = 0x0015_8910;
const MEDAL_TABLE: u32 = la(0x0046_0000, -0x5528);

/// `cFEStateTrophyRoom_ctor` (0x1d4268): the `cUIState` constructor with the caller's lanes, the
/// state id and vtable, the profile byte (the low byte of `a2`, sign-extended), the player and
/// character lookups, a notification on the character interface, the peak (`a3`) and kind
/// (`t0`), every texture and image-request slot free (-1) and no selection, then the first
/// image requests. Returns `this`.
pub fn trophy_ctor(c: &mut Cpu, this: u64, engine: u64, a2: u64, a3: u64, t0: u64) -> R<u64> {
    let profile = sx((((a2 as u32) << 24) as i32 >> 24) as u32);
    call(c, UISTATE_CTOR, &[this, engine, a2, a3])?;
    wr(c, this, STATE_ID, TROPHY_STATE_ID);
    wr(c, this, VTABLE, TROPHY_VTABLE as u64);
    c.sb(at(this, TR_PROFILE), profile);
    let engine = rd(c, this, ENGINE);
    let custom = rd(c, engine, 0);
    let player = call(c, GET_PLAYER, &[custom, profile])?;
    wr(c, this, TR_IMAGE, 0);
    c.sb(at(this, TR_PLAYER), player);
    let backend = call(c, BE_GET_INSTANCE, &[])?;
    let interface = call(c, BE_GET_INTERFACE, &[backend, BE_CHARACTER_INTERFACE])?;
    let profile_byte = c.lb(at(this, TR_PROFILE));
    let character = call(c, GET_CHARACTER, &[interface, profile_byte])?;
    wr(c, this, TR_CHARACTER, character);
    vcall(c, interface, INTERFACE_VTABLE, INTERFACE_NOTIFY, &[])?;
    wr(c, this, TR_PEAK, a3);
    wr(c, this, TR_KIND, t0);
    wr(c, this, TR_PENDING, 0);
    for k in 0..5u32 {
        c.sw(at(this, TR_TEXTURES + 4 * k), u64::MAX);
        c.sw(at(this, TR_REQUESTS + 4 * k), u64::MAX);
    }
    wr(c, this, TR_SELECTION, u64::MAX);
    call(c, TROPHY_REQUEST_IMAGES, &[this])?;
    Ok(this)
}
pub fn trophy_ctor_a(c: &mut Cpu) {
    adapt(c, trophy_ctor_a_entry)
}

fn trophy_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let engine = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    let t0 = a.d(4);
    Ok(Out::raw(trophy_ctor(c, this, engine, a2, a3, t0)?))
}

/// `cFEStateTrophyRoom_QueryEventReward` (0x1ced90): the medal answer for one event of one peak
/// and kind on the character interface. Kind 2 asks the collectibles query for event 0 and the
/// mission query otherwise, kind 3 the earnings query, any other kind the track query with the
/// two medal bytes of the event, kind and peak at `MEDAL_TABLE`. Returns the query's answer.
pub fn trophy_query_reward(
    c: &mut Cpu,
    profile: u64,
    character: u64,
    peak: u64,
    kind: u64,
    event: u64,
) -> R<u64> {
    let backend = call(c, BE_GET_INSTANCE, &[])?;
    let interface = call(c, BE_GET_INTERFACE, &[backend, BE_TROPHY_INTERFACE])?;
    if kind == 2 {
        let target = if event != 0 {
            MISSION_MEDAL
        } else {
            COLLECTIBLES_MEDAL
        };
        return call(c, target, &[interface, profile, character, peak]);
    }
    if kind == 3 {
        return call(c, EARNINGS_MEDAL, &[interface, profile, character, peak]);
    }
    let per_kind = sx((kind as u32 as i32).wrapping_mul(10) as u32);
    let per_peak = sx((peak as u32 as i32).wrapping_mul(0x28) as u32);
    let index = add32(sx((event as u32) << 1), per_kind as u32);
    let index = add32(index, per_peak as u32);
    let medal = (index as u32).wrapping_add(MEDAL_TABLE);
    let first = c.lb(medal);
    let second = c.lb(medal.wrapping_add(1));
    call(
        c,
        TRACK_MEDAL,
        &[interface, profile, character, first, second, per_peak],
    )
}
pub fn trophy_query_reward_a(c: &mut Cpu) {
    adapt(c, trophy_query_reward_a_entry)
}

fn trophy_query_reward_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let profile = a.d(0);
    let character = a.d(1);
    let peak = a.d(2);
    let kind = a.d(3);
    let event = a.d(4);
    Ok(Out::raw(trophy_query_reward(
        c, profile, character, peak, kind, event,
    )?))
}

// ---------------------------------------------------------------------------------------------
// MemCardStateBase (festatetrophyroom.cpp): the base of the memory-card screens.

/// The memory-card state's fields: the context word, the three cleared words, the title flags
/// halfword, the card error, the card type, the cursor and buffer of the loaded data and the
/// buffer state (1: allocated, 2: owned by the replay save interface).
const MC_CONTEXT: u32 = 0x98;
const MC_IMAGE: u32 = 0x48;
const MC_INFO: u32 = 0x4c;
const MC_PEAK: u32 = 0x54;
const MC_TITLE_FLAGS: u32 = 0x58;
const MC_ERROR: u32 = 0x1b4;
const MC_TYPE: u32 = 0x1bc;
const MC_CURSOR: u32 = 0x1d0;
const MC_BUFFER: u32 = 0x1d4;
const MC_BUFFER_STATE: u32 = 0x228;
/// The vtable the base constructor leaves while it initializes, the memory-card vtable it ends
/// with, the global word (`gp - 0x10c8`) that points at the live card state, and the title
/// flags the constructor copies (`0x4a1390`).
const MC_BASE_VTABLE: u64 = la(0x0047_0000, 0x4e08) as u64;
const MC_VTABLE: u64 = la(0x0047_0000, -0x3680) as u64;
const GP_MEMCARD: i32 = -0x10c8;
const MC_TITLE_FLAGS_SOURCE: u32 = 0x004a_1390;
/// The constant the constructors pass in `a2` (the string base `InstallCallbacks` ignores).
const MC_STRING_BASE: u64 = 0x004a_0000;
/// The replay-save interface (BELibrary interface 5) and the card manager lookup.
const BE_SAVE_INTERFACE: u64 = 0x05;
const MC_CARD_TYPE_REPLAY: u64 = 1;
const MC_BUFFER_STATE_OWNED: u64 = 2;
const MC_BUFFER_STATE_ALLOCATED: u64 = 1;
const MC_INSTALL_CALLBACKS: u32 = 0x001d_5488;
const MC_UISTATE_DTOR: u32 = 0x0039_e390;
const SAVE_RELEASE_REPLAY: u32 = 0x0015_2728;
const SAVE_CLOSE: u32 = 0x0015_2700;
const GET_MANAGER: u32 = 0x0022_7f80;
/// The manager's active word and the three calls that wind an active manager down.
const MANAGER_ACTIVE: u32 = 0x434;
const MANAGER_STOP: u32 = 0x0024_10a0;
const MANAGER_LOSE: u32 = 0x0023_d5e8;
const MANAGER_RELEASE: u32 = 0x0023_c860;
const FREE: u32 = 0x0031_7e98;
const OVERLAY_SHUTDOWN: u32 = 0x0020_a430;

/// The `MemCardStateBase` constructor body both constructors share: the `cUIState` constructor
/// with `a2` = the mode and `a3` = the context lane, the context, the cleared image/info/peak
/// words, the base vtable and then the memory-card vtable, the title flags, and the callback
/// installation (`this, mode`, the string base and the context lane).
fn memcard_construct(c: &mut Cpu, this: u64, engine: u64, mode: u64, context: u64) -> R<u64> {
    call(c, UISTATE_CTOR, &[this, engine, mode, context])?;
    wr(c, this, MC_CONTEXT, context);
    wr(c, this, MC_IMAGE, 0);
    wr(c, this, VTABLE, MC_BASE_VTABLE);
    wr(c, this, MC_INFO, 0);
    wr(c, this, MC_PEAK, 0);
    let flags = c.lhu(MC_TITLE_FLAGS_SOURCE);
    wr(c, this, VTABLE, MC_VTABLE);
    c.sh(at(this, MC_TITLE_FLAGS), flags);
    call(
        c,
        MC_INSTALL_CALLBACKS,
        &[this, mode, MC_STRING_BASE, context],
    )?;
    Ok(this)
}

/// `MemCardStateBase_ctor_2` (0x1d5330): `this, engine, mode, context`; the `cUIState`
/// constructor gets all four lanes and `InstallCallbacks` the mode, the string base and the
/// context. Returns `this`.
pub fn memcard_ctor_2(c: &mut Cpu, this: u64, engine: u64, mode: u64, context: u64) -> R<u64> {
    memcard_construct(c, this, engine, mode, context)
}
pub fn memcard_ctor_2_a(c: &mut Cpu) {
    adapt(c, memcard_ctor_2_a_entry)
}

fn memcard_ctor_2_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let engine = a.d(1);
    let mode = a.d(2);
    let context = a.d(3);
    Ok(Out::raw(memcard_ctor_2(c, this, engine, mode, context)?))
}

/// `MemCardStateBase_ctor` (0x1d53b0): as `ctor_2` with no context (the context word is cleared,
/// the third lane of both calls is zero). Returns `this`.
pub fn memcard_ctor(c: &mut Cpu, this: u64, engine: u64, mode: u64) -> R<u64> {
    memcard_construct(c, this, engine, mode, 0)
}
pub fn memcard_ctor_a(c: &mut Cpu) {
    adapt(c, memcard_ctor_a_entry)
}

fn memcard_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let engine = a.d(1);
    let mode = a.d(2);
    Ok(Out::raw(memcard_ctor(c, this, engine, mode)?))
}

/// `MemCardStateBase_dtor` (0x1d5428): leaves the base vtables, clears the live-card global and
/// runs the `cUIState` destructor with the deletion flags. Returns its answer.
pub fn memcard_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<u64> {
    wr(c, this, VTABLE, MC_VTABLE);
    let address = gp_at(c, GP_MEMCARD);
    c.sw(address, 0);
    wr(c, this, VTABLE, MC_BASE_VTABLE);
    call(c, MC_UISTATE_DTOR, &[this, flags, this])
}
pub fn memcard_dtor_a(c: &mut Cpu) {
    adapt(c, memcard_dtor_a_entry)
}

fn memcard_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    Ok(Out::raw(memcard_dtor(c, this, flags)?))
}

/// `MemCardStateBase_Shutdown` (0x1d58b8): hands a replay buffer the save interface owns back to
/// it, closes the save interface, winds the card manager down when it is active, frees an
/// allocated buffer and runs the overlay shutdown. Returns its answer.
pub fn memcard_shutdown(c: &mut Cpu, this: u64) -> R<u64> {
    let backend = call(c, BE_GET_INSTANCE, &[])?;
    let save = call(c, BE_GET_INTERFACE, &[backend, BE_SAVE_INTERFACE])?;
    if rd(c, this, MC_TYPE) == MC_CARD_TYPE_REPLAY
        && rd(c, this, MC_BUFFER_STATE) == MC_BUFFER_STATE_OWNED
        && rd(c, this, MC_ERROR) == 0
    {
        call(c, SAVE_RELEASE_REPLAY, &[save])?;
        wr(c, this, MC_BUFFER, 0);
        wr(c, this, MC_CURSOR, 0);
        wr(c, this, MC_BUFFER_STATE, 0);
    }
    call(c, SAVE_CLOSE, &[save])?;
    let app = gpw(c, GP_APP);
    let manager = call(c, GET_MANAGER, &[app])?;
    if rd(c, manager, MANAGER_ACTIVE) != 0 {
        call(c, MANAGER_STOP, &[manager])?;
        call(c, MANAGER_LOSE, &[manager])?;
        call(c, MANAGER_RELEASE, &[manager])?;
    }
    if rd(c, this, MC_BUFFER_STATE) == MC_BUFFER_STATE_ALLOCATED {
        let buffer = rd(c, this, MC_BUFFER);
        wr(c, this, MC_BUFFER_STATE, 0);
        if buffer != 0 {
            call(c, FREE, &[buffer])?;
        }
        wr(c, this, MC_BUFFER, 0);
        wr(c, this, MC_CURSOR, 0);
    }
    call(c, OVERLAY_SHUTDOWN, &[this])
}
pub fn memcard_shutdown_a(c: &mut Cpu) {
    adapt(c, memcard_shutdown_a_entry)
}

fn memcard_shutdown_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(memcard_shutdown(c, this)?))
}

// ---------------------------------------------------------------------------------------------
// cOVStateOverlay and the OVScreenPauseFreeride shutdown (ovstatemap.cpp, ovtemplatepausemenu.cpp).

/// The overlay state's fields: the held-cutscene word (`+0x50`) and the PDA-template-open word
/// (`+0x54`).
const OV_CUTSCENE_HELD: u32 = 0x50;
const OV_PDA_OPEN: u32 = 0x54;
/// The word the application's game UI object (`app + 0x84`) hands `ForceOn` (`+0x64`), and the
/// widget-event target it keeps at `+0x200`.
#[cfg(test)]
const TRANSITION_EVENT_TARGET: u32 = 0x200;
/// The state manager inside the engine (`engine + 0x18`) and the name of the overlay state in it.
const STR_OVERLAY_STATE: u64 = la(0x004a_0000, 0x20d0) as u64;
/// The slot of the state found by name that closes it (`SetActive(state, 4, 0)`).
const OVERLAY_STATE_CLOSE: u32 = 0xc0;
/// The target the transition manager's event object takes widget events at (table at `+0xc`).
const EVENT_TARGET_VTABLE: u32 = 0x0c;
const EVENT_TARGET_SLOT: u32 = 0x48;
const TRANSITION_FORCE_ON: u32 = 0x002e_a860;
const FIND_STATE: u32 = 0x0039_f9d8;
const PDA_TEMPLATE_CLOSE: u32 = 0x0020_d190;
const UISTATE_SHUTDOWN: u32 = 0x0039_e4a0;

/// `cOVStateOverlay_Shutdown` (0x20a430): forces the cutscene transition on when the state held
/// one (clearing the held word), closes the overlay state registered under its name, closes
/// the PDA template when it is open, and runs `cUIState_Shutdown(this)`. Returns its answer.
pub fn overlay_shutdown(c: &mut Cpu, this: u64) -> R<u64> {
    let held = rd(c, this, OV_CUTSCENE_HELD);
    let app = gpw(c, GP_APP);
    if held != 0 {
        let transition = rd(c, app, APP_GAME_UI);
        if transition != 0 {
            let argument = game_module_word(c, transition, |g| g.cut_scene_transition_man);
            call(c, TRANSITION_FORCE_ON, &[argument])?;
            wr(c, this, OV_CUTSCENE_HELD, 0);
        }
    }
    let engine = rd(c, this, ENGINE);
    let states = addi(engine, ENGINE_STATE_MANAGER as i32);
    let name = call(c, STR_HASH, &[STR_OVERLAY_STATE])?;
    let state = call(c, FIND_STATE, &[states, name])?;
    if state != 0 {
        wcall(c, state, OVERLAY_STATE_CLOSE, &[4, 0, state])?;
    }
    if rd(c, this, OV_PDA_OPEN) != 0 {
        call(c, PDA_TEMPLATE_CLOSE, &[])?;
    }
    call(c, UISTATE_SHUTDOWN, &[this])
}
pub fn overlay_shutdown_a(c: &mut Cpu) {
    adapt(c, overlay_shutdown_a_entry)
}

fn overlay_shutdown_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(overlay_shutdown(c, this)?))
}

/// `OVScreenPauseFreeride_Shutdown` (0x1f88e8): clears the screen's `+0xc4` word and runs the
/// overlay shutdown with the same `this`. Returns its answer.
pub fn pause_freeride_shutdown(c: &mut Cpu, this: u64) -> R<u64> {
    wr(c, this, PAUSE_FREERIDE_WORD, 0);
    call(c, OVERLAY_SHUTDOWN, &[this])
}
pub fn pause_freeride_shutdown_a(c: &mut Cpu) {
    adapt(c, pause_freeride_shutdown_a_entry)
}

fn pause_freeride_shutdown_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(pause_freeride_shutdown(c, this)?))
}

/// The pause-freeride screen's cleared word.
const PAUSE_FREERIDE_WORD: u32 = 0xc4;

/// `cOVStateOverlay_OnWidgetAction` (0x20a6a8): forwards the widget event (`a1`, `a2`) to the
/// transition manager's event target when both exist (the target also in `a3`, as the old body's
/// register held it) and answers that call; otherwise leaves the application word the lookup
/// loaded in `v0`.
pub fn overlay_on_widget_action(c: &mut Cpu, widget: u64, event: u64) -> R<u64> {
    let app = gpw(c, GP_APP);
    let transition = rd(c, app, APP_GAME_UI);
    if transition == 0 {
        return Ok(app);
    }
    let target = game_module_word(c, transition, |g| g.current_state);
    if target == 0 {
        return Ok(app);
    }
    vcall(
        c,
        target,
        EVENT_TARGET_VTABLE,
        EVENT_TARGET_SLOT,
        &[widget, event, target],
    )
}
pub fn overlay_on_widget_action_a(c: &mut Cpu) {
    adapt(c, overlay_on_widget_action_a_entry)
}

fn overlay_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let widget = a.d(1);
    let event = a.d(2);
    Ok(Out::raw(overlay_on_widget_action(c, widget, event)?))
}

/// The object of the screen the overlay plays animations on (`+0x40`) and the engine's animation
/// set (`engine + 0x50`).
const ENGINE_ANIM_SET: u32 = 0x50;
const FIND_OBJECT: u32 = 0x0039_d860;
const CREATE_ANIM: u32 = 0x0039_7140;
const SET_ANIM: u32 = 0x0039_fcc8;

/// `cOVStateOverlay_PlayObjectAnim` (0x20a6f0): finds the object named `object` on the screen
/// and, when it exists and the engine's animation set can create the animation named `anim`,
/// plays it on the object (mode 3). Returns the last call's answer.
pub fn overlay_play_object_anim(c: &mut Cpu, this: u64, object: u64, anim: u64) -> R<u64> {
    let name = call(c, STR_HASH, &[object])?;
    let screen = rd(c, this, SCREEN);
    let found = call(c, FIND_OBJECT, &[screen, name])?;
    if found == 0 {
        return Ok(found);
    }
    let engine = rd(c, this, ENGINE);
    let set = addi(engine, ENGINE_ANIM_SET as i32);
    let anim_name = call(c, STR_HASH, &[anim])?;
    let created = call(c, CREATE_ANIM, &[set, anim_name])?;
    if created == 0 {
        return Ok(created);
    }
    call(c, SET_ANIM, &[found, created, 3, 0, 0])
}
pub fn overlay_play_object_anim_a(c: &mut Cpu) {
    adapt(c, overlay_play_object_anim_a_entry)
}

fn overlay_play_object_anim_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let object = a.d(1);
    let anim = a.d(2);
    Ok(Out::raw(overlay_play_object_anim(c, this, object, anim)?))
}

/// `GameUI_GetResultsScreenId` (0x20a8b0): the results screen id for state `a0` and sub-state
/// `a1`: 0x16 for states 6 to 11, 0xb for states 4, 5 and 0 and for sub-state 3, else 0xa.
pub fn game_ui_results_screen_id(a0: u64, a1: u64) -> u64 {
    if (a0 as u32).wrapping_sub(6) < 6 {
        return 0x16;
    }
    if (a0 as u32).wrapping_sub(4) < 2 || a0 == 0 || a1 == 3 {
        return 0xb;
    }
    0xa
}

/// Adapter of [`game_ui_results_screen_id`]: a leaf that answers in `v0`.
pub fn game_ui_results_screen_id_a(c: &mut Cpu) {
    let a0 = abi::arg64(c, 0);
    let a1 = abi::arg64(c, 1);
    c.g[V0][0] = game_ui_results_screen_id(a0, a1);
    abi::ret(c);
}

// ---------------------------------------------------------------------------------------------
// GameUI_* (ovtemplatedialog.cpp, cOVStateManager): the in-game overlay manager.

/// The application's game UI object (`app + 0x84`), whose `+0x48` is the UI engine (the state
/// stack sits at `engine + 0x18`), `+0x28` the replay object (its first word the replay mode),
/// `+0x200` the transition event target and `+0x214` the game flow state.
const APP_GAME_UI: u32 = 0x84;
#[cfg(test)]
const GAME_UI_ENGINE: u32 = 0x48;
#[cfg(test)]
const GAME_UI_REPLAY: u32 = 0x28;
#[cfg(test)]
const GAME_UI_FLOW_STATE: u32 = 0x214;
/// The application words the screen openers read: the BE interface owner (`+0x78`), the game
/// mode manager holder (`+0xc0`) and the flow state's event slot.
const APP_BE_OWNER: u32 = 0x78;
const APP_MODE_HOLDER: u32 = 0xc0;
/// `gp`-relative overlay-manager words (`cOVStateManager`): the status (`-0x9f4`), the misc
/// data (`-0x9f0`), the show-peak-pass flag (`-0x9ec`), the do-replay flag (`-0x1ec8`) and the
/// game comm object (`-0x204`, whose `+0x64` is the overlay timeout).
const GP_OV_STATUS: i32 = -0x9f4;
const GP_OV_MISC_DATA: i32 = -0x9f0;
const GP_OV_SHOW_PEAK_PASS: i32 = -0x9ec;
const GP_DO_REPLAY: i32 = -0x1ec8;
const GP_GAME_COMM: i32 = -0x204;
const GAME_COMM_OVERLAY_TIMEOUT: u32 = 0x64;
/// The status values the manager stores: exit, and the timeout an online game uses.
const OV_STATUS_EXIT: u64 = 2;
const ONLINE_OVERLAY_TIMEOUT: u64 = 36000;
/// The new-race record (`0x535bc8`): `+0x48` the game mode, `+0x49` the path, `+0x4a` the event;
/// and the network-options word whose non-zero value marks an online game.
const NEW_RACE: u32 = 0x0053_5bc8;
const NEW_RACE_MODE: u32 = 0x48;
const NEW_RACE_PATH: u32 = 0x49;
const NEW_RACE_EVENT: u32 = 0x4a;
const NET_OPTIONS: u32 = 0x0053_4b30;
/// The state names the menu queries look up in the state stack.
const STR_REPLAY_STATE: u64 = la(0x0047_0000, 0x1a40) as u64;
const STR_PAUSE_STATE: u64 = la(0x0047_0000, -0x7e8) as u64;
const GET_CURRENT_STATE: u32 = 0x0039_fa88;
const PURGE_STATES: u32 = 0x0039_f840;
const OPEN_SCREEN: u32 = 0x0020_ab50;
const IS_PAUSE_MENU_OPEN: u32 = 0x0020_cba0;
const HANDLE_MENU_RESULT: u32 = 0x0020_ccf8;
const GET_RESULTS_SCREEN_ID: u32 = 0x0020_a8b0;
const START_AUTO_REPLAY: u32 = 0x0027_06b8;
const TOTAL_USER_AWARDS: u32 = 0x0015_8f30;
const SET_GAME_STATE: u32 = 0x0023_1250;
const GAME_REMOVE_PDA: u32 = 0x0027_06f0;
const SEND_UNPLUG: u32 = 0x0025_8c00;
const SEND_PAUSE: u32 = 0x0025_8790;
const LOCAL_MISSION_ACTIVE: u32 = 0x0030_b8c0;

/// `(0 < state)` as the `sltu` the old body ends with: 1 when the named state exists.
fn state_open(c: &mut Cpu, name: u64) -> R<u64> {
    let app = gpw(c, GP_APP);
    let game_ui = rd(c, app, APP_GAME_UI);
    let engine = game_module_word(c, game_ui, |g| g.ui_engine);
    let states = addi(engine, ENGINE_STATE_MANAGER as i32);
    let hash = call(c, STR_HASH, &[name])?;
    let state = call(c, FIND_STATE, &[states, hash])?;
    Ok((0 < state) as u64)
}

/// `GameUI_IsReplayMenuOpen` (0x20cb58): 1 when the replay menu state is on the stack.
pub fn game_ui_is_replay_menu_open(c: &mut Cpu) -> R<u64> {
    state_open(c, STR_REPLAY_STATE)
}
pub fn game_ui_is_replay_menu_open_a(c: &mut Cpu) {
    adapt(c, game_ui_is_replay_menu_open_a_entry)
}

fn game_ui_is_replay_menu_open_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(game_ui_is_replay_menu_open(c)?))
}

/// `GameUI_IsPauseMenuOpen` (0x20cba0): 1 when the pause menu state is on the stack.
pub fn game_ui_is_pause_menu_open(c: &mut Cpu) -> R<u64> {
    state_open(c, STR_PAUSE_STATE)
}
pub fn game_ui_is_pause_menu_open_a(c: &mut Cpu) {
    adapt(c, game_ui_is_pause_menu_open_a_entry)
}

fn game_ui_is_pause_menu_open_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(game_ui_is_pause_menu_open(c)?))
}

/// The slot of the current state that asks whether the pause menu may open, and the flag word
/// (`+0x1c`, bit 0) that forbids it.
const STATE_ALLOWS_PAUSE: u32 = 0xc8;
const STATE_FLAGS: u32 = 0x1c;

/// `GameUI_CanOpenPauseMenu` (0x20cbe8): 0 when the pause menu is already open; 1 when no state
/// is current; 0 when the current state's flag bit 0 is set; otherwise the current state's own
/// answer.
pub fn game_ui_can_open_pause_menu(c: &mut Cpu) -> R<u64> {
    let app = gpw(c, GP_APP);
    let game_ui = rd(c, app, APP_GAME_UI);
    let engine = game_module_word(c, game_ui, |g| g.ui_engine);
    if call(c, IS_PAUSE_MENU_OPEN, &[])? != 0 {
        return Ok(0);
    }
    let states = addi(engine, ENGINE_STATE_MANAGER as i32);
    let state = call(c, GET_CURRENT_STATE, &[states])?;
    if state == 0 {
        return Ok(1);
    }
    if rd(c, state, STATE_FLAGS) & 1 != 0 {
        return Ok(0);
    }
    wcall(c, state, STATE_ALLOWS_PAUSE, &[state])
}
pub fn game_ui_can_open_pause_menu_a(c: &mut Cpu) {
    adapt(c, game_ui_can_open_pause_menu_a_entry)
}

fn game_ui_can_open_pause_menu_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(game_ui_can_open_pause_menu(c)?))
}

/// The finish-screen state words in the new-race record's neighbour (`0x535bc8` again): the
/// finish screens `GameUI_OpenFinishScreen` picks and the status word it sets for kind 4.
const FINISH_SCREEN_A: u64 = 0x0c;
const FINISH_SCREEN_B: u64 = 0x0d;

/// `GameUI_OpenFinishScreen` (0x20cc60): looks the BE interface up (the answer is unused), then
/// picks the finish screen from the new-race record's mode (`+0x48`) and path (`+0x49`): screen
/// 0xc when the mode is 0 or the path is 2 or the mode is neither 1..3, 6 nor 4; 0xd for modes
/// 1, 2, 3 and 6; mode 4 only sets the status word to 2 and leaves 4 in `v0`.
pub fn game_ui_open_finish_screen(c: &mut Cpu) -> R<u64> {
    let backend = call(c, BE_GET_INSTANCE, &[])?;
    call(c, BE_GET_INTERFACE, &[backend, 0])?;
    let path = c.lb(NEW_RACE + NEW_RACE_PATH);
    let mode = c.lb(NEW_RACE + NEW_RACE_MODE);
    let screen = if mode == 0 || path == 2 {
        FINISH_SCREEN_A
    } else if sx((mode as u32).wrapping_sub(1)) < 3 || mode == 6 {
        FINISH_SCREEN_B
    } else if mode != 4 {
        FINISH_SCREEN_A
    } else {
        let address = gp_at(c, GP_OV_STATUS);
        c.sw(address, 2);
        return Ok(4);
    };
    call(c, OPEN_SCREEN, &[screen])
}
pub fn game_ui_open_finish_screen_a(c: &mut Cpu) {
    adapt(c, game_ui_open_finish_screen_a_entry)
}

fn game_ui_open_finish_screen_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(game_ui_open_finish_screen(c)?))
}

/// The lobby object the online pause menu holds (`gp - 0x204`) and the values it sets: the
/// time-out (`+0x64`, `+0x68`) the pause menu shows.
const LOBBY_PAUSE_TIMEOUT: u64 = 0x708;
const LOBBY_PAUSE_TIMEOUT_MAX: u64 = 0xe10;
const BE_PAUSE_INTERFACE: u64 = 0x07;
#[cfg(test)]
const GAME_UI_NET_FLAG: u32 = 0x224;
/// `TheWScriptMan` (`gp + 0xce8`).
const GP_WSCRIPT_MAN: i32 = 0xce8;
const GP_PAUSE_BUSY: i32 = -0xc88;

/// `GameUI_OpenPauseMenu` (0x20ca10): picks the pause screen. Online (the network word set) it
/// pauses the game comm (when one exists, unplugging first when the game UI's flag is set),
/// resets its time-outs and opens screen 6; offline it opens screen 2 while a local mission is
/// active, screen 1 outside a challenge, and otherwise 4, 5 or 3 by the flow state and mode.
/// Every path then clears the pause-busy byte. Returns the opener's answer.
pub fn game_ui_open_pause_menu(c: &mut Cpu) -> R<u64> {
    let backend = call(c, BE_GET_INSTANCE, &[])?;
    call(c, BE_GET_INTERFACE, &[backend, 0])?;
    let app = gpw(c, GP_APP);
    let owner = rd(c, app, APP_BE_OWNER);
    call(c, BE_GET_INTERFACE, &[owner, BE_PAUSE_INTERFACE])?;
    let online = c.lw(NET_OPTIONS);
    let mut comm = gpw(c, GP_GAME_COMM);
    let screen;
    if online != 0 {
        if comm != 0 {
            let app = gpw(c, GP_APP);
            let game_ui = rd(c, app, APP_GAME_UI);
            if game_ui != 0 && game_module_word(c, game_ui, |g| g.controller_unplugged as u32) != 0
            {
                call(c, SEND_UNPLUG, &[comm])?;
                comm = gpw(c, GP_GAME_COMM);
            }
            call(c, SEND_PAUSE, &[comm, 1])?;
            let comm = gpw(c, GP_GAME_COMM);
            wr(c, comm, 0x64, LOBBY_PAUSE_TIMEOUT);
            wr(c, comm, 0x68, LOBBY_PAUSE_TIMEOUT_MAX);
        }
        screen = 6;
    } else {
        let owner = gpw(c, GP_WSCRIPT_MAN);
        if call(c, LOCAL_MISSION_ACTIVE, &[owner])? != 0 {
            screen = 2;
        } else {
            let path = c.lb(NEW_RACE + NEW_RACE_PATH);
            let app = gpw(c, GP_APP);
            let mut flow_screen = None;
            if path == 0 {
                let mode = c.lb(NEW_RACE + NEW_RACE_MODE);
                if mode ^ 4 != 0 {
                    flow_screen = Some(1);
                }
            }
            screen = match flow_screen {
                Some(screen) => screen,
                None => {
                    let game_ui = rd(c, app, APP_GAME_UI);
                    let flow = game_module_word(c, game_ui, |g| g.current_state_id as u32);
                    if flow == 0x0b {
                        4
                    } else if c.lb(NEW_RACE + NEW_RACE_MODE) != 4 {
                        5
                    } else {
                        3
                    }
                }
            };
        }
    }
    let answer = call(c, OPEN_SCREEN, &[screen])?;
    let address = gp_at(c, GP_PAUSE_BUSY);
    c.sb(address, 0);
    Ok(answer)
}
pub fn game_ui_open_pause_menu_a(c: &mut Cpu) {
    adapt(c, game_ui_open_pause_menu_a_entry)
}

fn game_ui_open_pause_menu_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(game_ui_open_pause_menu(c)?))
}

/// The game UI's `+0x28` replay object's first word (the replay mode) and the cutoff below which
/// a running replay blocks the overlays.
const REPLAY_MODE_BUSY_BELOW: i64 = 10;
/// The flow states `GameUI_OpenScreenForState` handles: the pre-event and the post-event one.
const FLOW_PRE_EVENT: u64 = 2;
const FLOW_POST_EVENT: u64 = 7;
/// The game mode that means a free ride, and the overlay screens the states pick.
const MODE_FREERIDE: u64 = 4;
const SCREEN_REPLAY: u64 = 0x11;
const SCREEN_HEAT_PREEVENT: u64 = 8;
const SCREEN_MULTI_PREEVENT: u64 = 0x15;
const SCREEN_FREESTYLE_PREEVENT: u64 = 9;
const SCREEN_CHALLENGE_PREEVENT: u64 = 0x14;
const SCREEN_TOP_TIMES: u64 = 0x0f;
const SCREEN_REWARDS: u64 = 0x10;
/// The BE interfaces the post-event flow asks for (score and reward) and the score interface's
/// two new-high-score indices; the reward interface's last cash reward.
const BE_SCORE_INTERFACE: u64 = 0x08;
const BE_REWARD_INTERFACE: u64 = 0x0d;
const SCORE_HIGH_INDEX_0: u32 = 0x18;
const SCORE_HIGH_INDEX_1: u32 = 0x1c;
const REWARD_LAST_CASH: u32 = 0x10;

/// The game-mode manager's `heat_num` (the typed manager at `app + 0xc0`), as the sign-extended
/// word the old `lw` gave.
fn heat_num(c: &mut Cpu, manager: u32) -> u64 {
    sx(read_game_mode_man(c, manager, |m| m.heat_num) as u32)
}

/// `GameUI_OpenScreenForState` (0x20a8f8): opens the overlay screen of a game flow state. A
/// replay running below mode 10 does nothing (`v0` stays the application word). The pre-event
/// state (2) picks the replay screen, a heat/multiplayer/challenge/freestyle pre-event screen or
/// (free ride) only the status word; the post-event state (7) asks the score and reward
/// interfaces and picks top times, rewards or the results screen for the event, starts the auto
/// replay unless the event is one of 6..11 and, online, sets the comm's overlay time-out. With
/// no screen chosen the status becomes "exit" (2). Returns the last call's `v0`.
pub fn game_ui_open_screen_for_state(c: &mut Cpu, mode: u64) -> R<u64> {
    let app = gpw(c, GP_APP);
    let game_ui = rd(c, app, APP_GAME_UI);
    let replay = game_module_word(c, game_ui, |g| g.replay);
    let replay_mode = replay_state(c, replay as u32) as i32 as i64 as u64;
    if replay_mode != 0 && (replay_mode as i64) < REPLAY_MODE_BUSY_BELOW {
        return Ok(app);
    }
    let backend = call(c, BE_GET_INSTANCE, &[])?;
    call(c, BE_GET_INTERFACE, &[backend, 0])?;
    let app = gpw(c, GP_APP);
    let manager = rd(c, app, APP_MODE_HOLDER) as u32;
    let event = c.lb(NEW_RACE + NEW_RACE_EVENT);
    let game_type = heat_num(c, manager);
    let race_mode = c.lb(NEW_RACE + NEW_RACE_MODE);
    let path = c.lb(NEW_RACE + NEW_RACE_PATH);
    let mut screen = 0u64;
    if mode == FLOW_PRE_EVENT {
        let address = gp_at(c, GP_DO_REPLAY);
        let do_replay = c.lw(address);
        let address = gp_at(c, GP_OV_SHOW_PEAK_PASS);
        c.sw(address, 0);
        if do_replay != 0 {
            screen = SCREEN_REPLAY;
        } else if race_mode == MODE_FREERIDE {
            let address = gp_at(c, GP_OV_STATUS);
            c.sw(address, mode);
        } else {
            let address = gp_at(c, GP_OV_STATUS);
            c.sw(address, 0);
            screen = if event == 0 {
                SCREEN_HEAT_PREEVENT
            } else if path == mode {
                SCREEN_MULTI_PREEVENT
            } else if 7 < sx((event as u32).wrapping_sub(4)) {
                SCREEN_FREESTYLE_PREEVENT
            } else {
                SCREEN_CHALLENGE_PREEVENT
            };
        }
    } else if mode == FLOW_POST_EVENT {
        let owner = rd(c, app, APP_BE_OWNER);
        let interface = call(c, BE_GET_INTERFACE, &[owner, BE_PAUSE_INTERFACE])?;
        if race_mode == MODE_FREERIDE {
            let address = gp_at(c, GP_OV_STATUS);
            c.sw(address, race_mode);
            return Ok(interface);
        }
        let address = gp_at(c, GP_OV_STATUS);
        c.sw(address, 0);
        let backend = call(c, BE_GET_INSTANCE, &[])?;
        let score = call(c, BE_GET_INTERFACE, &[backend, BE_SCORE_INTERFACE])?;
        let backend = call(c, BE_GET_INSTANCE, &[])?;
        let reward = call(c, BE_GET_INTERFACE, &[backend, BE_REWARD_INTERFACE])?;
        let new_record = (rd(c, score, SCORE_HIGH_INDEX_0) as i64) >= 0
            || (rd(c, score, SCORE_HIGH_INDEX_1) as i64) >= 0;
        if new_record {
            if c.lw(NET_OPTIONS) == 0 {
                let address = gp_at(c, GP_OV_MISC_DATA);
                c.sw(address, 0);
                screen = SCREEN_TOP_TIMES;
            } else {
                screen = call(c, GET_RESULTS_SCREEN_ID, &[event, game_type])?;
            }
        } else {
            let awards = call(c, TOTAL_USER_AWARDS, &[reward])?;
            screen = SCREEN_REWARDS;
            if (awards as i64) <= 0 && rd(c, reward, REWARD_LAST_CASH) == 0 {
                screen = call(c, GET_RESULTS_SCREEN_ID, &[event, game_type])?;
            }
        }
        // The auto replay starts for every event but the six peak/rival challenge events 6..11.
        if !(6..=11).contains(&(event as i64)) {
            let app = gpw(c, GP_APP);
            let game_ui = rd(c, app, APP_GAME_UI);
            let replay = game_module_word(c, game_ui, |g| g.replay);
            call(c, START_AUTO_REPLAY, &[replay])?;
        }
        let online = c.lw(NET_OPTIONS);
        let comm = gpw(c, GP_GAME_COMM);
        if online != 0 {
            wr(c, comm, GAME_COMM_OVERLAY_TIMEOUT, ONLINE_OVERLAY_TIMEOUT);
        }
    }
    if screen != 0 {
        return call(c, OPEN_SCREEN, &[screen]);
    }
    let address = gp_at(c, GP_OV_STATUS);
    c.sw(address, OV_STATUS_EXIT);
    Ok(OV_STATUS_EXIT)
}
pub fn game_ui_open_screen_for_state_a(c: &mut Cpu) {
    adapt(c, game_ui_open_screen_for_state_a_entry)
}

fn game_ui_open_screen_for_state_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let mode = a.d(0);
    Ok(Out::raw(game_ui_open_screen_for_state(c, mode)?))
}

/// The game UI's `+0x28` object the update calls the game's PDA removal with, the PDA-template
/// close and the flow-state / current-state fields the post-pause check reads.
const STATE_ID_FIELD: u32 = 0x98;
const STATE_ID_RESULTS: u64 = 8;
const FLOW_STATE_PAUSED: u64 = 2;
const GAME_PHASE_RESUME: u64 = 0x0e;

/// `GameUI_Update` (0x20cfd0): acts on the pending menu result word (`gp - 0x9f4`, a jump table
/// of five entries). 0: nothing (leaves the table address 0x471ae0 in `v0`); 1: the menu result
/// handler; 2: clears the word, removes the PDA, marks the event target running and, in the
/// paused flow state with the results state current and an online game, purges the normal
/// states; 3: clears the word, closes the PDA template and purges the normal states; 4: clears
/// the word and sets the game phase to 0xe; anything else: nothing (leaves 0x470000 in `v0`).
/// Returns the last call's `v0`.
pub fn game_ui_update(c: &mut Cpu) -> R<u64> {
    let app = gpw(c, GP_APP);
    let game_ui = rd(c, app, APP_GAME_UI);
    let engine = game_module_word(c, game_ui, |g| g.ui_engine);
    let states = addi(engine, ENGINE_STATE_MANAGER as i32);
    let mut current = 0u64;
    if states != 0 {
        current = call(c, GET_CURRENT_STATE, &[states])?;
    }
    let result = gpw(c, GP_OV_STATUS);
    if result >= 5 {
        return Ok(0x0047_0000);
    }
    match result {
        0 => Ok(0x0047_1ae0),
        1 => call(c, HANDLE_MENU_RESULT, &[]),
        2 => {
            let app = gpw(c, GP_APP);
            let address = gp_at(c, GP_OV_STATUS);
            c.sw(address, 0);
            let game_ui = rd(c, app, APP_GAME_UI);
            let replay = game_module_word(c, game_ui, |g| g.replay);
            call(c, GAME_REMOVE_PDA, &[replay])?;
            let app = gpw(c, GP_APP);
            let game_ui = rd(c, app, APP_GAME_UI);
            let target = game_module_word(c, game_ui, |g| g.current_state);
            wr(c, target, 8, 1);
            if current == 0 {
                return Ok(game_ui);
            }
            let game_ui = rd(c, app, APP_GAME_UI);
            if game_module_word(c, game_ui, |g| g.current_state_id as u32) != FLOW_STATE_PAUSED {
                return Ok(game_ui);
            }
            if rd(c, current, STATE_ID_FIELD) != STATE_ID_RESULTS {
                return Ok(STATE_ID_RESULTS);
            }
            let owner = rd(c, app, APP_BE_OWNER);
            call(c, BE_GET_INTERFACE, &[owner, BE_PAUSE_INTERFACE])?;
            let online = c.lw(NET_OPTIONS);
            if online == 0 {
                return Ok(online);
            }
            call(
                c,
                PURGE_STATES,
                &[addi(engine, ENGINE_STATE_MANAGER as i32)],
            )
        }
        3 => {
            let address = gp_at(c, GP_OV_STATUS);
            c.sw(address, 0);
            call(c, PDA_TEMPLATE_CLOSE, &[])?;
            let app = gpw(c, GP_APP);
            let game_ui = rd(c, app, APP_GAME_UI);
            let engine = game_module_word(c, game_ui, |g| g.ui_engine);
            call(
                c,
                PURGE_STATES,
                &[addi(engine, ENGINE_STATE_MANAGER as i32)],
            )
        }
        _ => {
            let app = gpw(c, GP_APP);
            let address = gp_at(c, GP_OV_STATUS);
            c.sw(address, 0);
            let game_ui = rd(c, app, APP_GAME_UI);
            call(
                c,
                SET_GAME_STATE,
                &[game_ui, GAME_PHASE_RESUME, FLOW_STATE_PAUSED, 0],
            )
        }
    }
}
pub fn game_ui_update_a(c: &mut Cpu) {
    adapt(c, game_ui_update_a_entry)
}

fn game_ui_update_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(game_ui_update(c)?))
}

// ---------------------------------------------------------------------------------------------
// GameUI_HandleMenuResult (ovtemplatedialog.cpp, cOVStateManager::gotoNextOverlay).

/// The new-race record's results kind (`0x535c12`), the state's id word (`+0x98`) the first jump
/// table is indexed by (`id - 8`, 28 entries at `0x471a50`) and the misc word (`gp - 0x9f0`) the
/// second table is indexed by (`misc - 1`, 8 entries at `0x471ac0`).
const RESULTS_KIND: u32 = 0x0053_5c12;
const STATE_JUMP_TABLE_END: u64 = 0x0047_1a50;
const MISC_JUMP_TABLE_END: u64 = 0x0047_0000;
const GP_NEW_STATE_FLAG: i32 = -0xb5c;
const GP_OV_PEAK_FLAG: i32 = -0x9e8;
const REPLAY_START: u32 = 0x0026_f8a0;
const LOCAL_DISCONNECTED: u32 = 0x0025_7610;
const GAME_EXIT: u32 = 0x0023_0488;

/// `GameUI_OpenScreen(GameUI_GetResultsScreenId(kind, type))`.
fn open_results_screen(c: &mut Cpu, kind: u64, game_type: u64) -> R<u64> {
    let screen = call(c, GET_RESULTS_SCREEN_ID, &[kind, game_type])?;
    call(c, OPEN_SCREEN, &[screen])
}

/// `app->gameUI->replay` removed from the PDA (`GameUI_RemovePDA(replay)`), the first step of the
/// screens that start a new game flow.
fn remove_replay_pda(c: &mut Cpu) -> R<u64> {
    let app = gpw(c, GP_APP);
    let game_ui = rd(c, app, APP_GAME_UI);
    let replay = game_module_word(c, game_ui, |g| g.replay);
    call(c, GAME_REMOVE_PDA, &[replay])
}

/// The misc word's own dispatch for state 22: 5 opens screen 0x17, 2 removes the PDA and sets the
/// status to 4, 8 opens screen 0x18, any other value is left in `v0` (2 below six, else 8).
fn menu_misc_state_22(c: &mut Cpu) -> R<u64> {
    let address = gp_at(c, GP_OV_MISC_DATA);
    let misc = c.lw(address);
    if misc == 5 {
        let address = gp_at(c, GP_OV_PEAK_FLAG);
        c.sw(address, 0);
        return call(c, OPEN_SCREEN, &[0x17]);
    }
    if (misc as i64) < 6 {
        if misc != 2 {
            return Ok(2);
        }
        remove_replay_pda(c)?;
        let address = gp_at(c, GP_OV_STATUS);
        c.sw(address, 4);
        return Ok(4);
    }
    if misc != 8 {
        return Ok(8);
    }
    call(c, OPEN_SCREEN, &[0x18])
}

/// The screen a misc word of 1 to 8 opens (second jump table), `kind` and `game_type` being the
/// results kind and the game type the first lookups loaded.
fn menu_misc_dispatch(c: &mut Cpu, misc: u64) -> R<u64> {
    match misc {
        1 => {
            remove_replay_pda(c)?;
            let app = gpw(c, GP_APP);
            let game_ui = rd(c, app, APP_GAME_UI);
            call(c, SET_GAME_STATE, &[game_ui, 0x0d, 0, 1])
        }
        2 => {
            remove_replay_pda(c)?;
            let address = gp_at(c, GP_OV_STATUS);
            c.sw(address, 4);
            Ok(4)
        }
        3 => {
            remove_replay_pda(c)?;
            let address = gp_at(c, GP_NEW_STATE_FLAG);
            c.sw(address, 1);
            call(c, OPEN_SCREEN, &[0x21])
        }
        4 => call(c, OPEN_SCREEN, &[0x23]),
        5 => {
            let address = gp_at(c, GP_OV_PEAK_FLAG);
            c.sw(address, 0);
            call(c, OPEN_SCREEN, &[0x17])
        }
        6 => {
            remove_replay_pda(c)?;
            call(c, OPEN_SCREEN, &[0x11])?;
            let app = gpw(c, GP_APP);
            let game_ui = rd(c, app, APP_GAME_UI);
            let replay = game_module_word(c, game_ui, |g| g.replay);
            call(c, REPLAY_START, &[replay, 0, 0, 0])
        }
        7 => {
            let address = gp_at(c, GP_OV_MISC_DATA);
            c.sw(address, 1);
            call(c, OPEN_SCREEN, &[0x0f])
        }
        _ => {
            let app = gpw(c, GP_APP);
            let owner = rd(c, app, APP_BE_OWNER);
            call(c, BE_GET_INTERFACE, &[owner, BE_PAUSE_INTERFACE])?;
            let online = c.lw(NET_OPTIONS);
            let comm = gpw(c, GP_GAME_COMM);
            if online == 0 {
                return call(c, OPEN_SCREEN, &[0x18]);
            }
            let mut app = gpw(c, GP_APP);
            if comm != 0 {
                call(c, LOCAL_DISCONNECTED, &[comm, 0])?;
                app = gpw(c, GP_APP);
            }
            let game_ui = rd(c, app, APP_GAME_UI);
            call(c, GAME_EXIT, &[game_ui, 0])
        }
    }
}

/// `GameUI_HandleMenuResult` (0x20ccf8): clears the status word, finds the current state and
/// opens the follow-up overlay for its id (a 28-entry jump table over `id - 8`): ids 8, 9, 20
/// and 21 set the status to 2; 10 and 11 pick a screen by the misc word (8 entries); 15 opens
/// screen 0x13 for misc 0x13, else the rewards screen (0x10) when there are awards or cash, else
/// the results screen; 16 opens the results screen; 22 dispatches on the misc word again; other
/// ids and out-of-range ids do nothing (leaving the jump table address, or 0, in `v0`).
pub fn game_ui_handle_menu_result(c: &mut Cpu) -> R<u64> {
    let app = gpw(c, GP_APP);
    let address = gp_at(c, GP_OV_STATUS);
    c.sw(address, 0);
    let game_ui = rd(c, app, APP_GAME_UI);
    let engine = game_module_word(c, game_ui, |g| g.ui_engine);
    let state = call(
        c,
        GET_CURRENT_STATE,
        &[addi(engine, ENGINE_STATE_MANAGER as i32)],
    )?;
    let backend = call(c, BE_GET_INSTANCE, &[])?;
    call(c, BE_GET_INTERFACE, &[backend, 0])?;
    let app = gpw(c, GP_APP);
    let id = rd(c, state, STATE_ID_FIELD);
    let manager = rd(c, app, APP_MODE_HOLDER) as u32;
    let index = sx((id as u32).wrapping_sub(8));
    let kind = c.lb(RESULTS_KIND);
    let game_type = heat_num(c, manager);
    if index >= 0x1c {
        return Ok(0);
    }
    match index {
        0 | 1 | 12 | 13 => {
            let address = gp_at(c, GP_OV_STATUS);
            c.sw(address, OV_STATUS_EXIT);
            Ok(OV_STATUS_EXIT)
        }
        2 | 3 => {
            let address = gp_at(c, GP_OV_MISC_DATA);
            let misc = c.lw(address);
            let slot = sx((misc as u32).wrapping_sub(1));
            if slot >= 8 {
                return Ok(MISC_JUMP_TABLE_END);
            }
            menu_misc_dispatch(c, misc)
        }
        7 => {
            let address = gp_at(c, GP_OV_MISC_DATA);
            if c.lw(address) == 0x13 {
                return call(c, OPEN_SCREEN, &[0x13]);
            }
            let backend = call(c, BE_GET_INSTANCE, &[])?;
            let rewards = call(c, BE_GET_INTERFACE, &[backend, BE_REWARD_INTERFACE])?;
            let awards = call(c, TOTAL_USER_AWARDS, &[rewards])?;
            if (awards as i64) > 0 || rd(c, rewards, REWARD_LAST_CASH) != 0 {
                return call(c, OPEN_SCREEN, &[0x10]);
            }
            open_results_screen(c, kind, game_type)
        }
        8 => open_results_screen(c, kind, game_type),
        14 => menu_misc_state_22(c),
        _ => Ok(STATE_JUMP_TABLE_END),
    }
}
pub fn game_ui_handle_menu_result_a(c: &mut Cpu) {
    adapt(c, game_ui_handle_menu_result_a_entry)
}

fn game_ui_handle_menu_result_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(game_ui_handle_menu_result(c)?))
}

// ---------------------------------------------------------------------------------------------
// OVScreenBCFail and OVScreenPauseFreeride (ovstateenterlodge.cpp, ovtemplatepausemenu.cpp).

/// The depth of the overlay state chain (`gp - 0x69c`), the table of next-state indices
/// (`0x5366e8`) and of the values they select (`0x4428f0`), and the word the chosen value goes
/// into (`gp - 0x6a0`).
const GP_STATE_DEPTH: i32 = -0x69c;
const GP_NEXT_STATE: i32 = -0x6a0;
const STATE_INDEX_TABLE: u32 = 0x0053_66e8;
const STATE_VALUE_TABLE: u32 = 0x0044_28f0;
const STACK_POP: u32 = 0x0039_f190;
const FIND_ANIM: u32 = 0x0039_c778;

/// The tail the big-challenge and pause screens share: pops the engine's current state, steps
/// the state chain back one level and stores the value its index table selects. Returns the
/// address of that value (what the old body left in `v0`).
fn pop_state_and_select_next(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = rd(c, this, ENGINE);
    call(
        c,
        STACK_POP,
        &[addi(engine, ENGINE_STATE_MANAGER as i32), 1],
    )?;
    let depth = add32(gpw(c, GP_STATE_DEPTH), u32::MAX);
    let address = gp_at(c, GP_STATE_DEPTH);
    c.sw(address, depth);
    let index = c.lw(((depth as u32) << 2).wrapping_add(STATE_INDEX_TABLE));
    let value_at = ((index as u32) << 2).wrapping_add(STATE_VALUE_TABLE);
    let value = c.lw(value_at);
    let address = gp_at(c, GP_NEXT_STATE);
    c.sw(address, value);
    Ok(sx(value_at))
}

/// The big-challenge fail screen's fields and callees: the mission (`+0x9c`) the world-script
/// manager takes as its `LocalMissionId` before the restart request, the animation it starts on
/// event 6, and the audio play on a zero row.
const BC_STATE: u32 = 0x9c;
const STR_BC_FAIL_ANIM: u64 = la(0x0047_0000, -0x1fb0) as u64;
const BC_FAIL_SCREEN: u64 = 0x1d;
/// `WScriptMan_RequestMissionRestart` and `WScriptMan_RequestMissionCancel`.
const MISSION_RESTART: u32 = 0x0030_b6f8;
const MISSION_CANCEL: u32 = 0x0030_b658;
const GET_AUDIO: u32 = 0x0028_b180;
const AUDIO_PLAY: u32 = 0x0029_d6d0;
const ANIM_NONE: u64 = 0xffff;

/// `OVScreenBCFail_OnWidgetAction` (0x1f7800): no widget leaves `v0` alone. Event 5: a row of 0
/// copies the state word into the comm object, pops the state and plays an audio cue; a row of 2
/// opens screen 0x1d; any other row clears the comm's state and pops the state. Event 6 starts
/// the fail animation (when it exists), clears the comm's state and pops the state. Any other
/// event leaves 6 in `v0`.
pub fn bc_fail_on_widget_action(c: &mut Cpu, this: u64, widget: u64, event: u64) -> R<Option<u64>> {
    if widget == 0 {
        return Ok(None);
    }
    if event == 5 {
        let row = rd(c, widget, WIDGET_DATA);
        if row == 0 {
            let manager = gpw(c, GP_WSCRIPT_MAN);
            let mission = rd(c, this, BC_STATE);
            with_wscript_man(c, manager as u32, |m| m.local_mission_id = mission as u32);
            call(c, MISSION_RESTART, &[manager])?;
            pop_state_and_select_next(c, this)?;
            let audio = call(c, GET_AUDIO, &[])?;
            return Ok(Some(call(c, AUDIO_PLAY, &[audio])?));
        }
        if row == 2 {
            return Ok(Some(call(c, OPEN_SCREEN, &[BC_FAIL_SCREEN])?));
        }
    } else if event == 6 {
        let name = call(c, STR_HASH, &[STR_BC_FAIL_ANIM])?;
        let screen = rd(c, this, SCREEN);
        let anim = call(c, FIND_ANIM, &[screen, name])?;
        if anim != ANIM_NONE {
            let screen = rd(c, this, SCREEN);
            call(c, START_SCREEN, &[screen, anim & 0xffff, 1])?;
        }
    } else {
        return Ok(Some(6));
    }
    let manager = gpw(c, GP_WSCRIPT_MAN);
    call(c, MISSION_CANCEL, &[manager])?;
    Ok(Some(pop_state_and_select_next(c, this)?))
}
pub fn bc_fail_on_widget_action_a(c: &mut Cpu) {
    adapt(c, bc_fail_on_widget_action_a_entry)
}

fn bc_fail_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let event = a.d(2);
    Ok(bc_fail_on_widget_action(c, this, widget, event)?.map_or(Out::VOID, Out::raw))
}

/// The pause-freeride screen's fields: the group (`+0xc0`), the item count (`+0xbc`), the item
/// words (`+0x9c`, eight of them) indexing the entry table at `+0xd8`, the fade alpha (`+0xc8`)
/// and speed (`+0xcc`), the state (`+0x110`), the title-pending word (`+0xd0`).
const PF_ITEM_COUNT: u32 = 0xbc;
const PF_GROUP: u32 = 0xc0;
const PF_ITEMS: u32 = 0x9c;
const PF_ENTRIES: u32 = 0xd8;
const PF_ALPHA: u32 = 0xc8;
const PF_ALPHA_SPEED: u32 = 0xcc;
const PF_TITLE_PENDING: u32 = 0xd0;
const PF_STATE: u32 = 0x110;
/// The widget slot that sets an animation name (`+0x58`) or a colour (the same slot with a
/// vec4 pointer).
const WIDGET_SET_ANIM: u32 = 0x58;
/// The names the pause rows play: held with an entry, held without, other with, other without.
const STR_ROW_HELD: u64 = la(0x004d_0000, -0x7508) as u64;
const STR_ROW_HELD_EMPTY: u64 = la(0x004d_0000, -0x7518) as u64;
const STR_ROW_OTHER_EMPTY: u64 = la(0x004d_0000, -0x74f8) as u64;
const STR_ROW_OTHER: u64 = la(0x004d_0000, -0x74e8) as u64;
const PF_ROWS: u32 = 8;
/// The byte the pause-busy flag lives in (`gp - 0xc88`).
const GP_PAUSE_BUSY_BYTE: i32 = -0xc88;

/// `OVScreenPauseFreeride_OnActivate` (0x1f85c0): for each of the (at most eight, and at most
/// `+0xbc`) rows, finds the row's widget by its decimal name and sets its animation name: one
/// name for the row the pause-busy byte selects and another for the rest, each with a variant
/// for an empty entry (`+0xd8 + item * 4`). Then `cUIState_OnActivate(this, a1)`. The decimal
/// name is built natively (the old body formatted it with `sprintf` into a stack buffer).
pub fn pause_freeride_on_activate(c: &mut Cpu, this: u64, a1: u64) -> R<u64> {
    let mut item = addi(this, PF_ITEMS as i32);
    let entries = addi(this, PF_ENTRIES as i32);
    for row in 0..PF_ROWS {
        let name = crate::ui_boundaries::str_hash_bytes(row.to_string().as_bytes());
        let group = rd(c, this, PF_GROUP);
        let widget = call(c, FIND_OBJECT, &[group, sx(name)])?;
        if (row as i64) >= (rd(c, this, PF_ITEM_COUNT) as i64) {
            break;
        }
        if widget != 0 {
            let busy = c.lbu(gp_at(c, GP_PAUSE_BUSY_BYTE));
            let slot = c.lw(item as u32);
            let entry = c.lw(add32(entries, (slot as u32) << 2) as u32);
            let name = match (row as u64 == busy, entry == 0) {
                (true, false) => STR_ROW_HELD,
                (true, true) => STR_ROW_HELD_EMPTY,
                (false, true) => STR_ROW_OTHER_EMPTY,
                (false, false) => STR_ROW_OTHER,
            };
            wcall(c, widget, WIDGET_SET_ANIM, &[name, widget])?;
        }
        item = add32(item, 4);
    }
    call(c, UISTATE_ON_ACTIVATE, &[this, a1])
}
pub fn pause_freeride_on_activate_a(c: &mut Cpu) {
    adapt(c, pause_freeride_on_activate_a_entry)
}

fn pause_freeride_on_activate_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    Ok(Out::raw(pause_freeride_on_activate(c, this, a1)?))
}

/// The fade update's message-center callee, the unread-count query that gates it.
const MESSAGE_UNREAD_COUNT: u32 = 0x001e_3408;
const SCREEN_UPDATE: u32 = 0x0020_e900;
/// The widget the fade colours (`"..."`) and the animation started when the comm times out.
const STR_PF_FADE_WIDGET: u64 = la(0x004a_0000, 0x2478) as u64;
const STR_PF_TIMEOUT_ANIM: u64 = la(0x0047_0000, -0x7b0) as u64;
/// The widget's colour (four floats at `+0x1c`) copied into the vec4 the colour slot takes.
const WIDGET_COLOUR: u32 = 0x1c;
/// Pause-freeride states that fade the title (1, 2 and 4).
const PF_FADE_STATE_MAX_FROM_1: u64 = 2;
const PF_FADE_STATE_EXTRA: u64 = 4;
const COMM_TIMEOUT: u32 = 0x64;
const COMM_TIMEOUT_MAX: u32 = 0x68;

/// The title fade of `OVScreenPauseFreeride_Update`: bounces the alpha (`+0xc8`) between 0 and 1
/// by the speed (`+0xcc`), then sets the title widget's colour (its own colour with the alpha
/// as first word) through a read-only vec4 lent below the stack pointer.
fn pause_freeride_fade(c: &mut Cpu, this: u64) -> R<()> {
    let alpha = FpuF32(c.lw(at(this, PF_ALPHA)) as u32);
    let speed = FpuF32(c.lw(at(this, PF_ALPHA_SPEED)) as u32);
    let one = FpuF32(0x3f80_0000);
    let sum = alpha + speed;
    c.sw(at(this, PF_ALPHA), sum.0 as u64);
    if one.le(sum) {
        c.sw(at(this, PF_ALPHA), one.0 as u64);
        c.sw(at(this, PF_ALPHA_SPEED), (-speed).0 as u64);
    } else if sum.lt(FpuF32(0)) {
        c.sw(at(this, PF_ALPHA), 0);
        c.sw(at(this, PF_ALPHA_SPEED), (-speed).0 as u64);
    }
    let name = call(c, STR_HASH, &[STR_PF_FADE_WIDGET])?;
    let group = rd(c, this, PF_GROUP);
    let widget = call(c, FIND_OBJECT, &[group, name])?;
    if widget == 0 {
        return Ok(());
    }
    let alpha = c.lw(at(this, PF_ALPHA));
    lend(c, 0x10, |c, buffer| {
        for i in 0..0x10 {
            let byte = c.lbu(at(widget, WIDGET_COLOUR + i));
            c.sb(buffer + i, byte);
        }
        c.sw(buffer, alpha);
        wcall(c, widget, WIDGET_SET_ANIM, &[buffer as u64, widget])
    })?;
    Ok(())
}

/// `OVScreenPauseFreeride_Update` (0x1f8728): in states 1, 2 and 4 with unread messages fades the
/// title; then the screen update; then, when the comm object's two time-outs are not both set,
/// resumes: unpauses the comm, resets the time-outs to -1, starts the timeout animation, marks
/// the title pending, closes the PDA template and pops the state. Returns the old body's `v0`.
pub fn pause_freeride_update(c: &mut Cpu, this: u64) -> R<u64> {
    let state = rd(c, this, PF_STATE);
    if sx((state as u32).wrapping_sub(1)) < PF_FADE_STATE_MAX_FROM_1 || state == PF_FADE_STATE_EXTRA
    {
        let unread = call(c, MESSAGE_UNREAD_COUNT, &[])?;
        if (unread as i64) > 0 {
            pause_freeride_fade(c, this)?;
        }
    }
    let answer = call(c, SCREEN_UPDATE, &[this])?;
    let comm = gpw(c, GP_GAME_COMM);
    if comm == 0 {
        return Ok(answer);
    }
    let timeout_max = rd(c, comm, COMM_TIMEOUT_MAX);
    let (expired, last) = if timeout_max == 0 {
        (true, timeout_max)
    } else {
        let timeout = rd(c, comm, COMM_TIMEOUT);
        (timeout == 0, timeout)
    };
    if !expired {
        return Ok(last);
    }
    let comm = gpw(c, GP_GAME_COMM);
    call(c, SEND_PAUSE, &[comm, 0])?;
    let comm = gpw(c, GP_GAME_COMM);
    wr(c, comm, COMM_TIMEOUT, u64::MAX);
    wr(c, comm, COMM_TIMEOUT_MAX, u64::MAX);
    let name = call(c, STR_HASH, &[STR_PF_TIMEOUT_ANIM])?;
    let group = rd(c, this, PF_GROUP);
    let anim = call(c, FIND_ANIM, &[group, name])?;
    let group = rd(c, this, PF_GROUP);
    call(c, START_SCREEN, &[group, anim & 0xffff, 1])?;
    wr(c, this, PF_TITLE_PENDING, 1);
    call(c, PDA_TEMPLATE_CLOSE, &[])?;
    pop_state_and_select_next(c, this)
}
pub fn pause_freeride_update_a(c: &mut Cpu) {
    adapt(c, pause_freeride_update_a_entry)
}

fn pause_freeride_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(pause_freeride_update(c, this)?))
}

/// The pause-freeride screen's setup constants: the screen name, the animation state flags and
/// speed, the label table (`0x441bc0`, one string pointer per item), the locale's `HasString`
/// slot (the locale object is `engine + 0x10`, its table at `+4`) and the callees of the init.
const STR_PF_SCREEN_NAME: u64 = la(0x0047_0000, -0x7d0) as u64;
const STR_PF_SELECT_WIDGET: u64 = la(0x004a_0000, 0x2470) as u64;
const PF_LABEL_TABLE: u32 = la(0x0044_0000, 0x1bc0);
const PF_ROW_COUNT_MAX: u32 = 8;
const PF_ENTRY_COUNT: u32 = 14;
const PF_ID_WORD: u32 = 0x0c;
const PF_STATE_FLAG: u32 = 0xd4;
const PF_RESUME_FLAG: u32 = 0xf0;
const WIDGET_HIDE_SLOT: u32 = 0x40;
const LOCALE_FIELD: u32 = 0x10;
const LOCALE_VTABLE: u32 = 4;
const LOCALE_HAS_STRING: u32 = 0x20;
const GP_PF_FADE_SPEED: i32 = -0x5544;
const ADD_PDA_TEMPLATE: u32 = 0x0020_d110;
const SCREEN_INIT: u32 = 0x0020_a380;
const GAME_CAN_PAUSE: u32 = 0x0023_1ab8;
const SET_SELECTION: u32 = 0x0039_b960;
const AUDIO_START: u32 = 0x0028_9b70;
const SET_TEXT: u32 = 0x003a_0c50;
const SET_TEXT_ID: u32 = 0x003a_1000;
#[cfg(test)]
const GAME_UI_PDA_FLAG: u32 = 0x224;

/// `OVScreenPauseFreeride_Init` (0x1f8168): creates the screen, adds the PDA template, and fills
/// the (up to eight) row widgets named "0".."7": the first `+0xbc` get their label (the localized
/// string when the locale has one, else the table's text) and the row word, the rest are hidden.
/// Then sets the fade state, marks the 14 entries on, clears them (except the second) offline
/// when the game can not pause or the game UI flag is set, selects the title widget and starts
/// the audio. The row names are built natively (the old body formatted each one into a stack
/// buffer). Returns the last call's `v0`.
pub fn pause_freeride_init(c: &mut Cpu, this: u64) -> R<u64> {
    let state_name = call(c, STR_HASH, &[STR_PAUSE_STATE])?;
    let engine = rd(c, this, ENGINE);
    wr(c, this, PF_ID_WORD, state_name);
    let screen_name = call(c, STR_HASH, &[STR_PF_SCREEN_NAME])?;
    let screen = call(c, CREATE_SCREEN, &[engine, this, screen_name, 0])?;
    wr(c, this, PF_GROUP, screen);
    if screen != 0 {
        call(c, START_SCREEN, &[screen, 0, 0])?;
    }
    call(c, ADD_PDA_TEMPLATE, &[])?;
    call(c, SCREEN_INIT, &[this])?;
    let items = addi(this, PF_ITEMS as i32);
    for row in 0..PF_ROW_COUNT_MAX {
        let name = crate::ui_boundaries::str_hash_bytes(&[b'0' + row as u8]);
        let group = rd(c, this, PF_GROUP);
        let widget = call(c, FIND_OBJECT, &[group, sx(name)])?;
        if widget != 0 {
            if (row as i64) < (rd(c, this, PF_ITEM_COUNT) as i64) {
                let item_at = add32(items, row << 2);
                let item = c.lw(item_at as u32);
                let label_at = add32(sx(PF_LABEL_TABLE), (item as u32) << 2);
                let text = c.lw(label_at as u32);
                let label = call(c, STR_HASH, &[text])?;
                let engine = rd(c, this, ENGINE);
                let locale = rd(c, engine, LOCALE_FIELD);
                let has_string = vcall(
                    c,
                    locale,
                    LOCALE_VTABLE,
                    LOCALE_HAS_STRING,
                    &[label, locale],
                )?;
                if has_string == 0 {
                    let item = c.lw(item_at as u32);
                    let label_at = add32(sx(PF_LABEL_TABLE), (item as u32) << 2);
                    let text = c.lw(label_at as u32);
                    call(c, SET_TEXT, &[widget, text])?;
                } else {
                    call(c, SET_TEXT_ID, &[widget, label])?;
                }
                let row_word = c.lw(item_at as u32);
                wr(c, widget, WIDGET_DATA, row_word);
            } else {
                wcall(c, widget, WIDGET_SET_VISIBLE, &[0])?;
                wcall(c, widget, WIDGET_HIDE_SLOT, &[1])?;
            }
        }
    }
    let address = gp_at(c, GP_PF_FADE_SPEED);
    let speed = c.lw(address);
    wr(c, this, PF_STATE_FLAG, 1);
    wr(c, this, PF_ALPHA_SPEED, speed);
    wr(c, this, PF_ALPHA, 0);
    wr(c, this, PF_TITLE_PENDING, 0);
    for entry in 0..PF_ENTRY_COUNT {
        c.sw(at(this, PF_ENTRIES + 4 * entry), 1);
    }
    let app = gpw(c, GP_APP);
    let game_ui = rd(c, app, APP_GAME_UI);
    if game_module_word(c, game_ui, |g| g.current_state_id as u32) == 0x0b {
        wr(c, this, PF_RESUME_FLAG, 0);
    }
    let app = gpw(c, GP_APP);
    let owner = rd(c, app, APP_BE_OWNER);
    call(c, BE_GET_INTERFACE, &[owner, BE_PAUSE_INTERFACE])?;
    if c.lw(NET_OPTIONS) == 0 {
        let app = gpw(c, GP_APP);
        let game_ui = rd(c, app, APP_GAME_UI);
        let can_pause = call(c, GAME_CAN_PAUSE, &[game_ui])?;
        let mut clear = can_pause == 0;
        if !clear {
            let app = gpw(c, GP_APP);
            let game_ui = rd(c, app, APP_GAME_UI);
            clear = game_module_word(c, game_ui, |g| g.controller_unplugged as u32) != 0;
        }
        if clear {
            for entry in 0..PF_ENTRY_COUNT {
                c.sw(at(this, PF_ENTRIES + 4 * entry), 0);
                if entry == 1 {
                    c.sw(at(this, PF_ENTRIES + 4), 1);
                }
            }
        }
    }
    let name = call(c, STR_HASH, &[STR_PF_SELECT_WIDGET])?;
    let group = rd(c, this, PF_GROUP);
    let title = call(c, FIND_OBJECT, &[group, name])?;
    let busy = c.lbu(gp_at(c, GP_PAUSE_BUSY_BYTE));
    if title != 0 {
        call(c, SET_SELECTION, &[title, busy])?;
    }
    let audio = call(c, GET_AUDIO, &[])?;
    call(c, AUDIO_START, &[audio])
}
pub fn pause_freeride_init_a(c: &mut Cpu) {
    adapt(c, pause_freeride_init_a_entry)
}

fn pause_freeride_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(pause_freeride_init(c, this)?))
}

// ---------------------------------------------------------------------------------------------
// Candidates.

/// The installed entries (the constructor `cFEStateTrophyRoom_ctor` calls `RequestTrophyImages`
/// by address, so its register-level body stays reachable until that one is installed).
/// GameUI_OpenPauseMenu called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_game_ui_open_pause_menu_a(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0020ca10;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(game_ui_open_pause_menu_a)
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

        if let Ok(value) = game_ui_open_pause_menu(c) {
            c.g[V0][0] = value;
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// GameUI_IsPauseMenuOpen called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_game_ui_is_pause_menu_open_a(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0020cba0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(game_ui_is_pause_menu_open_a)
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

        if let Ok(value) = game_ui_is_pause_menu_open(c) {
            c.g[V0][0] = value;
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// GameUI_CanOpenPauseMenu called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_game_ui_can_open_pause_menu_a(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0020cbe8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(game_ui_can_open_pause_menu_a)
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

        if let Ok(value) = game_ui_can_open_pause_menu(c) {
            c.g[V0][0] = value;
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// GameUI_Update called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_game_ui_update_a(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0020cfd0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(game_ui_update_a)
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

        if let Ok(value) = game_ui_update(c) {
            c.g[V0][0] = value;
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x001c_ed90,
        trophy_query_reward_a,
        "cFEStateTrophyRoom_QueryEventReward",
    ),
    (0x001d_4268, trophy_ctor_a, "cFEStateTrophyRoom_ctor"),
    (0x001d_4368, trophy_init_a, "cFEStateTrophyRoom_Init"),
    (
        0x001d_43d0,
        trophy_on_activate_a,
        "cFEStateTrophyRoom_OnActivate",
    ),
    (0x001d_4760, trophy_update_a, "cFEStateTrophyRoom_Update"),
    (
        0x001d_47a0,
        trophy_show_image_a,
        "cFEStateTrophyRoom_ShowTrophyImage",
    ),
    (
        0x001d_4890,
        trophy_show_info_a,
        "cFEStateTrophyRoom_ShowTrophyInfo",
    ),
    (
        0x001d_4a20,
        trophy_load_textures_a,
        "cFEStateTrophyRoom_LoadTrophyTextures",
    ),
    (0x001d_5330, memcard_ctor_2_a, "MemCardStateBase_ctor_2"),
    (0x001d_53b0, memcard_ctor_a, "MemCardStateBase_ctor"),
    (0x001d_5428, memcard_dtor_a, "MemCardStateBase_dtor"),
    (0x001d_58b8, memcard_shutdown_a, "MemCardStateBase_Shutdown"),
    (
        0x001f_7800,
        bc_fail_on_widget_action_a,
        "OVScreenBCFail_OnWidgetAction",
    ),
    (
        0x001f_8168,
        pause_freeride_init_a,
        "OVScreenPauseFreeride_Init",
    ),
    (
        0x001f_85c0,
        pause_freeride_on_activate_a,
        "OVScreenPauseFreeride_OnActivate",
    ),
    (
        0x001f_8728,
        pause_freeride_update_a,
        "OVScreenPauseFreeride_Update",
    ),
    (
        0x001f_88e8,
        pause_freeride_shutdown_a,
        "OVScreenPauseFreeride_Shutdown",
    ),
    (0x0020_a430, overlay_shutdown_a, "cOVStateOverlay_Shutdown"),
    (
        0x0020_a6a8,
        overlay_on_widget_action_a,
        "cOVStateOverlay_OnWidgetAction",
    ),
    (
        0x0020_a6f0,
        overlay_play_object_anim_a,
        "cOVStateOverlay_PlayObjectAnim",
    ),
    (
        0x0020_a8b0,
        game_ui_results_screen_id_a,
        "GameUI_GetResultsScreenId",
    ),
    (
        0x0020_a8f8,
        game_ui_open_screen_for_state_a,
        "GameUI_OpenScreenForState",
    ),
    (
        0x0020_ca10,
        game_ui_open_pause_menu_a,
        "GameUI_OpenPauseMenu",
    ),
    (
        0x0020_cb58,
        game_ui_is_replay_menu_open_a,
        "GameUI_IsReplayMenuOpen",
    ),
    (
        0x0020_cba0,
        game_ui_is_pause_menu_open_a,
        "GameUI_IsPauseMenuOpen",
    ),
    (
        0x0020_cbe8,
        game_ui_can_open_pause_menu_a,
        "GameUI_CanOpenPauseMenu",
    ),
    (
        0x0020_cc60,
        game_ui_open_finish_screen_a,
        "GameUI_OpenFinishScreen",
    ),
    (
        0x0020_ccf8,
        game_ui_handle_menu_result_a,
        "GameUI_HandleMenuResult",
    ),
    (0x0020_cfd0, game_ui_update_a, "GameUI_Update"),
];

/// The authored adapters (address, adapter, name): every one has a boundary test below.
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &'static str)] = &[
    (0x001d_4368, trophy_init_a, "cFEStateTrophyRoom_Init"),
    (
        0x001d_43d0,
        trophy_on_activate_a,
        "cFEStateTrophyRoom_OnActivate",
    ),
    (0x001d_4760, trophy_update_a, "cFEStateTrophyRoom_Update"),
    (
        0x001d_4890,
        trophy_show_info_a,
        "cFEStateTrophyRoom_ShowTrophyInfo",
    ),
    (
        0x001d_47a0,
        trophy_show_image_a,
        "cFEStateTrophyRoom_ShowTrophyImage",
    ),
    (
        0x001d_4a20,
        trophy_load_textures_a,
        "cFEStateTrophyRoom_LoadTrophyTextures",
    ),
    (0x001d_4268, trophy_ctor_a, "cFEStateTrophyRoom_ctor"),
    (
        0x001c_ed90,
        trophy_query_reward_a,
        "cFEStateTrophyRoom_QueryEventReward",
    ),
    (0x001d_5330, memcard_ctor_2_a, "MemCardStateBase_ctor_2"),
    (0x001d_53b0, memcard_ctor_a, "MemCardStateBase_ctor"),
    (0x001d_5428, memcard_dtor_a, "MemCardStateBase_dtor"),
    (0x001d_58b8, memcard_shutdown_a, "MemCardStateBase_Shutdown"),
    (0x0020_a430, overlay_shutdown_a, "cOVStateOverlay_Shutdown"),
    (
        0x001f_88e8,
        pause_freeride_shutdown_a,
        "OVScreenPauseFreeride_Shutdown",
    ),
    (
        0x0020_a6a8,
        overlay_on_widget_action_a,
        "cOVStateOverlay_OnWidgetAction",
    ),
    (
        0x0020_a6f0,
        overlay_play_object_anim_a,
        "cOVStateOverlay_PlayObjectAnim",
    ),
    (
        0x0020_a8b0,
        game_ui_results_screen_id_a,
        "GameUI_GetResultsScreenId",
    ),
    (
        0x0020_cb58,
        game_ui_is_replay_menu_open_a,
        "GameUI_IsReplayMenuOpen",
    ),
    (
        0x0020_cba0,
        game_ui_is_pause_menu_open_a,
        "GameUI_IsPauseMenuOpen",
    ),
    (
        0x0020_cbe8,
        game_ui_can_open_pause_menu_a,
        "GameUI_CanOpenPauseMenu",
    ),
    (
        0x0020_cc60,
        game_ui_open_finish_screen_a,
        "GameUI_OpenFinishScreen",
    ),
    (
        0x0020_ca10,
        game_ui_open_pause_menu_a,
        "GameUI_OpenPauseMenu",
    ),
    (0x0020_cfd0, game_ui_update_a, "GameUI_Update"),
    (
        0x0020_a8f8,
        game_ui_open_screen_for_state_a,
        "GameUI_OpenScreenForState",
    ),
    (
        0x001f_7800,
        bc_fail_on_widget_action_a,
        "OVScreenBCFail_OnWidgetAction",
    ),
    (
        0x001f_85c0,
        pause_freeride_on_activate_a,
        "OVScreenPauseFreeride_OnActivate",
    ),
    (
        0x001f_8728,
        pause_freeride_update_a,
        "OVScreenPauseFreeride_Update",
    ),
    (
        0x0020_ccf8,
        game_ui_handle_menu_result_a,
        "GameUI_HandleMenuResult",
    ),
    (
        0x001f_8168,
        pause_freeride_init_a,
        "OVScreenPauseFreeride_Init",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes};
    use crate::ui_boundaries::str_hash;
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T1, T2, T3};
    use ssx3_game_base::gamemode::GameModeMan;
    use ssx3_game_base::replay::adopt_replay;
    use ssx3_game_base::wscript_state::WScriptMan;

    // This module's private data range, gate word and magic (assignments.json, writer 6).
    const DATA: u32 = 0x0174_0000;
    const GATE: u32 = 0x0174_f000;
    const MAGIC: u32 = 0x4e31_3806;
    const GAME_GP: u32 = crate::difftest::GAME_GP;

    /// The state object under test (biased random contents) and the objects its fields point to.
    const THIS: u32 = DATA;
    const APP_OBJ: u32 = DATA + 0x1000;
    const CUSTOM_OBJ: u32 = DATA + 0x1100;
    const ENGINE_OBJ: u32 = DATA + 0x1200;
    const SCREEN_OBJ: u32 = DATA + 0x1300;
    const IFACE_OBJ: u32 = DATA + 0x1400;
    const BE_OBJ: u32 = DATA + 0x1500;
    /// The fake callees' answer table (one 64-bit word per call), the call counter, the call
    /// index that unwinds, the seed, the result word and the per-target answer scripts.
    const ANSWERS: u32 = DATA + 0x1800;
    const COUNT: u32 = DATA + 0x1c00;
    const UNWIND_AT: u32 = DATA + 0x1c04;
    const SEED: u32 = DATA + 0x1c08;
    const RESULT: u32 = DATA + 0x1c10;
    const SCRIPT: u32 = DATA + 0x1c40;
    const WIDGETS: u32 = DATA + 0x2000;
    /// The generic vtable: every 8-byte entry is `{ i16 delta; i16; u32 fake target }`.
    const GVT: u32 = DATA + 0x3000;
    const GVT_BYTES: u32 = 0x200;
    const STRINGS: u32 = DATA + 0x3200;
    const TRANSITION_OBJ: u32 = DATA + 0x4000;
    const EVENT_TARGET_OBJ: u32 = DATA + 0x4400;
    const MANAGER_OBJ: u32 = DATA + 0x4500;
    const GFX_OBJ: u32 = DATA + 0x5000;
    const AUX_OBJ: u32 = DATA + 0x6400;
    const REPLAY_OBJ: u32 = DATA + 0x6800;
    const COMM_OBJ: u32 = DATA + 0x9000;
    const HOLDER_OBJ: u32 = DATA + 0x9100;
    const STATE_OBJ: u32 = DATA + 0x9200;
    const LOBBY_OBJ: u32 = DATA + 0x7000;
    /// The journal of what the fake callees were handed behind a stack pointer (sixteen bytes).
    const JOURNAL: u32 = DATA + 0x8000;
    const SPRINTF: u32 = 0x0041_7828;
    const MEMSET: u32 = 0x0041_6210;

    fn widget(k: u32) -> u32 {
        WIDGETS + 0x100 * (k % 16)
    }

    /// A pointer with its upper half as compiled 64-bit code could leave it.
    fn wide(pointer: u32, seed: u32) -> u64 {
        match seed % 3 {
            0 => pointer as u64,
            1 => 0x1234_5678_0000_0000 | pointer as u64,
            _ => 0xffff_ffff_0000_0000 | pointer as u64,
        }
    }

    /// A word biased to the values the bodies compare with: zero, one, small counts, negative
    /// one and larger offsets (never a pointer: the fixtures link every pointer field).
    fn word(rng: &mut difftest::Rng) -> u32 {
        let r = rng.next_u32();
        match r % 16 {
            0..=3 => 0,
            4..=5 => 1,
            6..=9 => (r >> 8) % 16,
            10 => u32::MAX,
            11..=12 => 0x20 | (r >> 8) % 64,
            13 => (r >> 8) % 0x100 * 4,
            _ => (r >> 8) % 6,
        }
    }

    /// The `miss` hook's target of the generic table's slot at byte offset `slot`.
    fn vt_target(slot: u32) -> u32 {
        fakes::FAKE + 0x10 * ((slot / 8) % 0x100)
    }

    /// A private stack buffer the typed side folds into native Rust (a `sprintf` of a name and
    /// its `StrHash`): the old body's calls on it are internal, so the fake neither counts nor
    /// logs them and the map drops the entries the generated functions' own profiling recorded.
    fn on_stack(address: u32) -> bool {
        address >= difftest::SP - 0x4000 && address < difftest::SP
    }

    /// The test's `map`: every call is compared as it is, except the `sprintf` and `StrHash`
    /// calls on the old body's private stack buffers.
    fn keep(_c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        let target = call[0] as u32;
        if (target == STR_HASH || target == SPRINTF || target == MEMSET) && on_stack(call[1] as u32)
        {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    /// `sprintf(buffer, "%d", value)` as the C library does it, for the one conversion the
    /// private names use; returns the length.
    fn format_decimal(c: &mut Cpu, buffer: u32, format: u32, value: u32) -> u64 {
        let mut out = Vec::new();
        let mut at = format;
        loop {
            let byte = c.bus.read8(at);
            if byte == 0 {
                break;
            }
            if byte == b'%' && c.bus.read8(at + 1) == b'd' {
                out.extend((value as i32).to_string().bytes());
                at += 2;
            } else {
                out.push(byte);
                at += 1;
            }
        }
        for (i, byte) in out.iter().enumerate() {
            c.bus.write8(buffer + i as u32, *byte);
        }
        c.bus.write8(buffer + out.len() as u32, 0);
        out.len() as u64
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

    // Every guest callee of the candidates: the callees answer from a per-seed table, or from a
    // per-target script the test wrote.
    fake_slots!(
        (
            fake_00144c60,
            s01,
            OVERRIDE_00144C60,
            f_00144c60__generated,
            0x0014_4c60
        ),
        (
            fake_00147488,
            s01,
            OVERRIDE_00147488,
            f_00147488__generated,
            0x0014_7488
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
            fake_001509c0,
            s01,
            OVERRIDE_001509C0,
            f_001509c0__generated,
            0x0015_09c0
        ),
        (
            fake_00152700,
            s01,
            OVERRIDE_00152700,
            f_00152700__generated,
            0x0015_2700
        ),
        (
            fake_00152728,
            s01,
            OVERRIDE_00152728,
            f_00152728__generated,
            0x0015_2728
        ),
        (
            fake_00152948,
            s01,
            OVERRIDE_00152948,
            f_00152948__generated,
            0x0015_2948
        ),
        (
            fake_00152ba8,
            s01,
            OVERRIDE_00152BA8,
            f_00152ba8__generated,
            0x0015_2ba8
        ),
        (
            fake_00153390,
            s01,
            OVERRIDE_00153390,
            f_00153390__generated,
            0x0015_3390
        ),
        (
            fake_00153688,
            s01,
            OVERRIDE_00153688,
            f_00153688__generated,
            0x0015_3688
        ),
        (
            fake_00154368,
            s01,
            OVERRIDE_00154368,
            f_00154368__generated,
            0x0015_4368
        ),
        (
            fake_001544d0,
            s01,
            OVERRIDE_001544D0,
            f_001544d0__generated,
            0x0015_44d0
        ),
        (
            fake_00155a50,
            s01,
            OVERRIDE_00155A50,
            f_00155a50__generated,
            0x0015_5a50
        ),
        (
            fake_00155e58,
            s01,
            OVERRIDE_00155E58,
            f_00155e58__generated,
            0x0015_5e58
        ),
        (
            fake_00156a90,
            s01,
            OVERRIDE_00156A90,
            f_00156a90__generated,
            0x0015_6a90
        ),
        (
            fake_00156ae0,
            s01,
            OVERRIDE_00156AE0,
            f_00156ae0__generated,
            0x0015_6ae0
        ),
        (
            fake_00157bf0,
            s01,
            OVERRIDE_00157BF0,
            f_00157bf0__generated,
            0x0015_7bf0
        ),
        (
            fake_00158910,
            s01,
            OVERRIDE_00158910,
            f_00158910__generated,
            0x0015_8910
        ),
        (
            fake_00158960,
            s01,
            OVERRIDE_00158960,
            f_00158960__generated,
            0x0015_8960
        ),
        (
            fake_001589b0,
            s01,
            OVERRIDE_001589B0,
            f_001589b0__generated,
            0x0015_89b0
        ),
        (
            fake_00158a50,
            s01,
            OVERRIDE_00158A50,
            f_00158a50__generated,
            0x0015_8a50
        ),
        (
            fake_00158af0,
            s01,
            OVERRIDE_00158AF0,
            f_00158af0__generated,
            0x0015_8af0
        ),
        (
            fake_00158f30,
            s01,
            OVERRIDE_00158F30,
            f_00158f30__generated,
            0x0015_8f30
        ),
        (
            fake_00195ff0,
            s02,
            OVERRIDE_00195FF0,
            f_00195ff0__generated,
            0x0019_5ff0
        ),
        (
            fake_00198af0,
            s03,
            OVERRIDE_00198AF0,
            f_00198af0__generated,
            0x0019_8af0
        ),
        (
            fake_0019da10,
            s03,
            OVERRIDE_0019DA10,
            f_0019da10__generated,
            0x0019_da10
        ),
        (
            fake_0019dc20,
            s03,
            OVERRIDE_0019DC20,
            f_0019dc20__generated,
            0x0019_dc20
        ),
        (
            fake_0019e238,
            s03,
            OVERRIDE_0019E238,
            f_0019e238__generated,
            0x0019_e238
        ),
        (
            fake_0019e2b0,
            s03,
            OVERRIDE_0019E2B0,
            f_0019e2b0__generated,
            0x0019_e2b0
        ),
        (
            fake_001a1cd0,
            s03,
            OVERRIDE_001A1CD0,
            f_001a1cd0__generated,
            0x001a_1cd0
        ),
        (
            fake_001ce6f0,
            s04,
            OVERRIDE_001CE6F0,
            f_001ce6f0__generated,
            0x001c_e6f0
        ),
        (
            fake_001ce758,
            s04,
            OVERRIDE_001CE758,
            f_001ce758__generated,
            0x001c_e758
        ),
        (
            fake_001ce9e0,
            s04,
            OVERRIDE_001CE9E0,
            f_001ce9e0__generated,
            0x001c_e9e0
        ),
        (
            fake_001ced90,
            s04,
            OVERRIDE_001CED90,
            f_001ced90__generated,
            0x001c_ed90
        ),
        (
            fake_001d47a0,
            s04,
            OVERRIDE_001D47A0,
            f_001d47a0__generated,
            0x001d_47a0
        ),
        (
            fake_001d4890,
            s04,
            OVERRIDE_001D4890,
            f_001d4890__generated,
            0x001d_4890
        ),
        (
            fake_001d4918,
            s04,
            OVERRIDE_001D4918,
            f_001d4918__generated,
            0x001d_4918
        ),
        (
            fake_001d4a20,
            s04,
            OVERRIDE_001D4A20,
            f_001d4a20__generated,
            0x001d_4a20
        ),
        (
            fake_001d5488,
            s04,
            OVERRIDE_001D5488,
            f_001d5488__generated,
            0x001d_5488
        ),
        (
            fake_001e3408,
            s04,
            OVERRIDE_001E3408,
            f_001e3408__generated,
            0x001e_3408
        ),
        (
            fake_001e3c00,
            s04,
            OVERRIDE_001E3C00,
            f_001e3c00__generated,
            0x001e_3c00
        ),
        (
            fake_001f36d8,
            s04,
            OVERRIDE_001F36D8,
            f_001f36d8__generated,
            0x001f_36d8
        ),
        (
            fake_001f7548,
            s04,
            OVERRIDE_001F7548,
            f_001f7548__generated,
            0x001f_7548
        ),
        (
            fake_001f7738,
            s04,
            OVERRIDE_001F7738,
            f_001f7738__generated,
            0x001f_7738
        ),
        (
            fake_001f8df8,
            s04,
            OVERRIDE_001F8DF8,
            f_001f8df8__generated,
            0x001f_8df8
        ),
        (
            fake_001fdbf0,
            s05,
            OVERRIDE_001FDBF0,
            f_001fdbf0__generated,
            0x001f_dbf0
        ),
        (
            fake_001fe968,
            s05,
            OVERRIDE_001FE968,
            f_001fe968__generated,
            0x001f_e968
        ),
        (
            fake_002006b8,
            s05,
            OVERRIDE_002006B8,
            f_002006b8__generated,
            0x0020_06b8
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
            fake_0020a8b0,
            s05,
            OVERRIDE_0020A8B0,
            f_0020a8b0__generated,
            0x0020_a8b0
        ),
        (
            fake_0020ab50,
            s05,
            OVERRIDE_0020AB50,
            f_0020ab50__generated,
            0x0020_ab50
        ),
        (
            fake_0020cba0,
            s05,
            OVERRIDE_0020CBA0,
            f_0020cba0__generated,
            0x0020_cba0
        ),
        (
            fake_0020cc60,
            s05,
            OVERRIDE_0020CC60,
            f_0020cc60__generated,
            0x0020_cc60
        ),
        (
            fake_0020ccf8,
            s05,
            OVERRIDE_0020CCF8,
            f_0020ccf8__generated,
            0x0020_ccf8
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
            fake_00211088,
            s05,
            OVERRIDE_00211088,
            f_00211088__generated,
            0x0021_1088
        ),
        (
            fake_00212138,
            s05,
            OVERRIDE_00212138,
            f_00212138__generated,
            0x0021_2138
        ),
        (
            fake_00227f80,
            s05,
            OVERRIDE_00227F80,
            f_00227f80__generated,
            0x0022_7f80
        ),
        (
            fake_00230488,
            s06,
            OVERRIDE_00230488,
            f_00230488__generated,
            0x0023_0488
        ),
        (
            fake_00231250,
            s06,
            OVERRIDE_00231250,
            f_00231250__generated,
            0x0023_1250
        ),
        (
            fake_00231ab8,
            s06,
            OVERRIDE_00231AB8,
            f_00231ab8__generated,
            0x0023_1ab8
        ),
        (
            fake_00233aa0,
            s06,
            OVERRIDE_00233AA0,
            f_00233aa0__generated,
            0x0023_3aa0
        ),
        (
            fake_0023c860,
            s06,
            OVERRIDE_0023C860,
            f_0023c860__generated,
            0x0023_c860
        ),
        (
            fake_0023c8f0,
            s06,
            OVERRIDE_0023C8F0,
            f_0023c8f0__generated,
            0x0023_c8f0
        ),
        (
            fake_0023caa0,
            s06,
            OVERRIDE_0023CAA0,
            f_0023caa0__generated,
            0x0023_caa0
        ),
        (
            fake_0023cc58,
            s06,
            OVERRIDE_0023CC58,
            f_0023cc58__generated,
            0x0023_cc58
        ),
        (
            fake_0023d5a8,
            s06,
            OVERRIDE_0023D5A8,
            f_0023d5a8__generated,
            0x0023_d5a8
        ),
        (
            fake_0023d5e8,
            s06,
            OVERRIDE_0023D5E8,
            f_0023d5e8__generated,
            0x0023_d5e8
        ),
        (
            fake_002410a0,
            s06,
            OVERRIDE_002410A0,
            f_002410a0__generated,
            0x0024_10a0
        ),
        (
            fake_00241aa0,
            s06,
            OVERRIDE_00241AA0,
            f_00241aa0__generated,
            0x0024_1aa0
        ),
        (
            fake_00241d40,
            s06,
            OVERRIDE_00241D40,
            f_00241d40__generated,
            0x0024_1d40
        ),
        (
            fake_00257610,
            s06,
            OVERRIDE_00257610,
            f_00257610__generated,
            0x0025_7610
        ),
        (
            fake_00258790,
            s06,
            OVERRIDE_00258790,
            f_00258790__generated,
            0x0025_8790
        ),
        (
            fake_00258c00,
            s06,
            OVERRIDE_00258C00,
            f_00258c00__generated,
            0x0025_8c00
        ),
        (
            fake_0026f8a0,
            s07,
            OVERRIDE_0026F8A0,
            f_0026f8a0__generated,
            0x0026_f8a0
        ),
        (
            fake_002706b8,
            s07,
            OVERRIDE_002706B8,
            f_002706b8__generated,
            0x0027_06b8
        ),
        (
            fake_002706f0,
            s07,
            OVERRIDE_002706F0,
            f_002706f0__generated,
            0x0027_06f0
        ),
        (
            fake_00278f38,
            s07,
            OVERRIDE_00278F38,
            f_00278f38__generated,
            0x0027_8f38
        ),
        (
            fake_002790a0,
            s07,
            OVERRIDE_002790A0,
            f_002790a0__generated,
            0x0027_90a0
        ),
        (
            fake_002791d8,
            s07,
            OVERRIDE_002791D8,
            f_002791d8__generated,
            0x0027_91d8
        ),
        (
            fake_00279248,
            s07,
            OVERRIDE_00279248,
            f_00279248__generated,
            0x0027_9248
        ),
        (
            fake_0027ac60,
            s07,
            OVERRIDE_0027AC60,
            f_0027ac60__generated,
            0x0027_ac60
        ),
        (
            fake_00289b70,
            s07,
            OVERRIDE_00289B70,
            f_00289b70__generated,
            0x0028_9b70
        ),
        (
            fake_00289bb8,
            s07,
            OVERRIDE_00289BB8,
            f_00289bb8__generated,
            0x0028_9bb8
        ),
        (
            fake_0028b180,
            s07,
            OVERRIDE_0028B180,
            f_0028b180__generated,
            0x0028_b180
        ),
        (
            fake_0029d6d0,
            s08,
            OVERRIDE_0029D6D0,
            f_0029d6d0__generated,
            0x0029_d6d0
        ),
        (
            fake_002c2540,
            s08,
            OVERRIDE_002C2540,
            f_002c2540__generated,
            0x002c_2540
        ),
        (
            fake_002c26d0,
            s08,
            OVERRIDE_002C26D0,
            f_002c26d0__generated,
            0x002c_26d0
        ),
        (
            fake_002c27c0,
            s08,
            OVERRIDE_002C27C0,
            f_002c27c0__generated,
            0x002c_27c0
        ),
        (
            fake_002ea860,
            s09,
            OVERRIDE_002EA860,
            f_002ea860__generated,
            0x002e_a860
        ),
        (
            fake_0030b658,
            s10,
            OVERRIDE_0030B658,
            f_0030b658__generated,
            0x0030_b658
        ),
        (
            fake_0030b6f8,
            s10,
            OVERRIDE_0030B6F8,
            f_0030b6f8__generated,
            0x0030_b6f8
        ),
        (
            fake_0030b8c0,
            s10,
            OVERRIDE_0030B8C0,
            f_0030b8c0__generated,
            0x0030_b8c0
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
            fake_00317e98,
            s10,
            OVERRIDE_00317E98,
            f_00317e98__generated,
            0x0031_7e98
        ),
        (
            fake_00397140,
            s13,
            OVERRIDE_00397140,
            f_00397140__generated,
            0x0039_7140
        ),
        (
            fake_00397cc0,
            s13,
            OVERRIDE_00397CC0,
            f_00397cc0__generated,
            0x0039_7cc0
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
            fake_0039e390,
            s13,
            OVERRIDE_0039E390,
            f_0039e390__generated,
            0x0039_e390
        ),
        (
            fake_0039e4a0,
            s13,
            OVERRIDE_0039E4A0,
            f_0039e4a0__generated,
            0x0039_e4a0
        ),
        (
            fake_0039e4c0,
            s13,
            OVERRIDE_0039E4C0,
            f_0039e4c0__generated,
            0x0039_e4c0
        ),
        (
            fake_0039e510,
            s13,
            OVERRIDE_0039E510,
            f_0039e510__generated,
            0x0039_e510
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
            fake_0039f320,
            s13,
            OVERRIDE_0039F320,
            f_0039f320__generated,
            0x0039_f320
        ),
        (
            fake_0039f400,
            s13,
            OVERRIDE_0039F400,
            f_0039f400__generated,
            0x0039_f400
        ),
        (
            fake_0039f840,
            s13,
            OVERRIDE_0039F840,
            f_0039f840__generated,
            0x0039_f840
        ),
        (
            fake_0039f9d8,
            s13,
            OVERRIDE_0039F9D8,
            f_0039f9d8__generated,
            0x0039_f9d8
        ),
        (
            fake_0039fa88,
            s13,
            OVERRIDE_0039FA88,
            f_0039fa88__generated,
            0x0039_fa88
        ),
        (
            fake_0039fcc8,
            s13,
            OVERRIDE_0039FCC8,
            f_0039fcc8__generated,
            0x0039_fcc8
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
            fake_00413af8,
            s15,
            OVERRIDE_00413AF8,
            f_00413af8__generated,
            0x0041_3af8
        ),
        (
            fake_00416210,
            s15,
            OVERRIDE_00416210,
            f_00416210__generated,
            0x0041_6210
        ),
        (
            fake_00417828,
            s15,
            OVERRIDE_00417828,
            f_00417828__generated,
            0x0041_7828
        ),
    );

    /// Script the answers of `target`: its n-th call of the run answers `values[n % 3]`.
    fn script(c: &mut Cpu, target: u32, values: [u64; 3]) {
        for i in 0..16u32 {
            let at = SCRIPT + 32 * i;
            if c.bus.read32(at) == 0 {
                c.bus.write32(at, target);
                c.bus.write32(at + 4, 0);
                for (k, value) in values.iter().enumerate() {
                    c.bus.write64(at + 8 + 8 * k as u32, *value);
                }
                return;
            }
        }
        panic!("script table full");
    }

    fn scripted(c: &mut Cpu, target: u32) -> Option<u64> {
        for i in 0..16u32 {
            let at = SCRIPT + 32 * i;
            if c.bus.read32(at) == target {
                let n = c.bus.read32(at + 4);
                c.bus.write32(at + 4, n + 1);
                return Some(c.bus.read64(at + 8 + 8 * (n % 3)));
            }
        }
        None
    }

    fn fake_miss(c: &mut Cpu, target: u32) {
        fake(c, target);
    }

    fn fake(c: &mut Cpu, target: u32) {
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        if on_stack(a0 as u32) && (target == STR_HASH || target == SPRINTF || target == MEMSET) {
            let answer = if target == STR_HASH {
                sx(str_hash(c, a0 as u32))
            } else if target == MEMSET {
                for i in 0..a2 as u32 {
                    c.bus.write8(a0 as u32 + i, a1 as u8);
                }
                a0
            } else {
                format_decimal(c, a0 as u32, a1 as u32, a2 as u32)
            };
            c.g[V0][0] = answer;
            c.pc = c.g[RA][0] as u32;
            return;
        }
        let n = c.bus.read32(COUNT);
        assert!(n < 128, "unbounded fixture");
        c.bus.write32(COUNT, n + 1);
        let hash = if target == STR_HASH {
            sx(str_hash(c, a0 as u32))
        } else {
            0
        };
        // What the colour slot, the only callee that is lent a stack pointer (a1), reads there.
        // Later calls of the old body still carry that pointer in a stale a1: not journalled.
        if target == vt_target(WIDGET_SET_ANIM) && on_stack(a1 as u32) {
            for i in 0..4 {
                let word = c.bus.read32(a1 as u32 + 4 * i);
                c.bus.write32(JOURNAL + 0x10 * n + 4 * i, word);
            }
        }
        fakes::fake_call(c, target);
        let mut answer = c.bus.read64(ANSWERS + 8 * n);
        match target {
            STR_HASH => answer = hash,
            BE_GET_INSTANCE => answer = BE_OBJ as u64,
            BE_GET_INTERFACE => answer = IFACE_OBJ as u64,
            UISTATE_CTOR => c.bus.write32((a0 as u32).wrapping_add(ENGINE), a1 as u32),
            IMAGE_READY => answer = (a2 as u32 & 1 == 0) as u64,
            _ => {}
        }
        if let Some(value) = scripted(c, target) {
            answer = value;
        }
        c.g[V0][0] = answer;
        c.f[0] = difftest::fakes::mix((n as u64) << 8 ^ target as u64) as u32;
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    fn fill_words(c: &mut Cpu, rng: &mut difftest::Rng, base: u32, bytes: u32) {
        for offset in (0..bytes).step_by(4) {
            let value = word(rng);
            c.bus.write32(base + offset, value);
        }
    }

    /// The generic vtable: `{ delta, 0, FAKE + 0x10 * entry }` for every 8-byte entry.
    fn fill_vtable(c: &mut Cpu, rng: &mut difftest::Rng, base: u32) {
        for entry in 0..GVT_BYTES / 8 {
            let delta = (rng.next_u32() % 9) * 4;
            c.bus.write16(base + 8 * entry, delta as u16);
            c.bus.write16(base + 8 * entry + 2, 0);
            c.bus
                .write32(base + 8 * entry + 4, fakes::FAKE + 0x10 * (entry % 0x100));
        }
    }

    /// The machine every test starts from: the objects the bodies reach, biased random contents,
    /// the generic vtable behind every object that has one, the callee answers and the argument
    /// lanes (the first a wide state pointer). From seed 24 on, call `seed - 24` (mod 8) unwinds.
    fn setup(c: &mut Cpu, seed: u32, entry: u32) -> difftest::Rng {
        let mut rng = fakes::machine(c, seed, 0x4e31_3806_0000_0000 ^ entry as u64, 0);
        difftest::elf_image(c);
        install_fakes();
        c.hooks.miss = fake_miss;
        c.bus.write32(GATE, MAGIC);
        c.pc = entry;
        c.bus.write32(COUNT, 0);
        c.bus.write32(SEED, seed);
        c.bus.write32(
            UNWIND_AT,
            if seed >= 24 {
                (seed - 24) % 8
            } else {
                u32::MAX
            },
        );
        for (base, bytes) in [
            (THIS, 0x1000),
            (APP_OBJ, 0x100),
            (CUSTOM_OBJ, 0x100),
            (ENGINE_OBJ, 0x100),
            (SCREEN_OBJ, 0x100),
            (IFACE_OBJ, 0x100),
            (BE_OBJ, 0x100),
            (WIDGETS, 0x1000),
            (TRANSITION_OBJ, 0x400),
            (EVENT_TARGET_OBJ, 0x100),
            (MANAGER_OBJ, 0x500),
            (GFX_OBJ, 0x1200),
            (AUX_OBJ, 0x400),
            (REPLAY_OBJ, 0x100),
            (COMM_OBJ, 0x100),
            (HOLDER_OBJ, 0x100),
            (STATE_OBJ, 0x100),
            (LOBBY_OBJ, 0x400),
        ] {
            fill_words(c, &mut rng, base, bytes);
        }
        fill_vtable(c, &mut rng, GVT);
        // The object graph.
        c.bus.write32(GAME_GP.wrapping_sub(0x848), APP_OBJ);
        c.bus.write32(GAME_GP.wrapping_sub(0x854), GFX_OBJ);
        c.bus.write32(GFX_OBJ + GFX_VTABLE, GVT);
        c.bus.write32(APP_OBJ + APP_MODULE, AUX_OBJ);
        c.bus.write32(APP_OBJ + APP_GAME_UI, TRANSITION_OBJ);
        c.bus
            .write32(TRANSITION_OBJ + TRANSITION_EVENT_TARGET, EVENT_TARGET_OBJ);
        c.bus.write32(EVENT_TARGET_OBJ + EVENT_TARGET_VTABLE, GVT);
        c.bus.write32(EVENT_TARGET_OBJ + VTABLE, GVT);
        c.bus.write32(ENGINE_OBJ, CUSTOM_OBJ);
        c.bus.write32(CUSTOM_OBJ + VTABLE, GVT);
        c.bus.write32(THIS + VTABLE, GVT);
        c.bus.write32(THIS + ENGINE, ENGINE_OBJ);
        c.bus.write32(THIS + SCREEN, SCREEN_OBJ);
        c.bus.write32(IFACE_OBJ + INTERFACE_VTABLE, GVT);
        c.bus.write32(IFACE_OBJ + VTABLE, GVT);
        c.bus.write32(MANAGER_OBJ + MANAGER_ACTIVE, 0);
        c.bus.write32(TRANSITION_OBJ + GAME_UI_REPLAY, REPLAY_OBJ);
        c.bus.write32(TRANSITION_OBJ + GAME_UI_ENGINE, ENGINE_OBJ);
        c.bus.write32(APP_OBJ + APP_MODE_HOLDER, HOLDER_OBJ);
        c.bus.write32(APP_OBJ + APP_BE_OWNER, AUX_OBJ);
        c.bus.write32(GAME_GP.wrapping_sub(0x204), COMM_OBJ);
        c.bus.write32(GAME_GP + 0xce8, LOBBY_OBJ);
        c.bus.write32(STATE_OBJ + VTABLE, GVT);
        for k in 0..16 {
            c.bus.write32(widget(k) + VTABLE, GVT);
        }
        // Short, NUL-terminated names for the `StrHash` argument pointers.
        for (k, name) in [&b"alpha\0"[..], b"beta\0", b"gamma\0", b"delta\0"]
            .into_iter()
            .enumerate()
        {
            for (i, byte) in name.iter().enumerate() {
                c.bus.write8(STRINGS + 0x20 * k as u32 + i as u32, *byte);
            }
        }
        // The callee answers: zero, one, pointers, wide and negative words.
        for n in 0..128u32 {
            let value: u64 = match rng.next_u32() % 9 {
                0 | 1 => 0,
                2 => 1,
                3 | 4 => wide(widget(rng.next_u32()), rng.next_u32()),
                5 => u64::MAX,
                6 => 0x1_0000_0000 | rng.next_u32() as u64,
                7 => (rng.next_u32() % 16) as u64,
                _ => rng.next_u32() as u64,
            };
            c.bus.write64(ANSWERS + 8 * n, value);
        }
        // Argument lanes: whole registers, the first a (wide) state pointer.
        let random = (rng.next_u32() as u64) << 32 | rng.next_u32() as u64;
        c.g[A0][0] = wide(THIS, seed);
        c.g[A1][0] = wide(widget(rng.next_u32()), rng.next_u32());
        c.g[A2][0] = random.rotate_left(17);
        c.g[A3][0] = random.rotate_left(33);
        c.g[T0][0] = random.rotate_left(5);
        c.g[T1][0] = random.rotate_left(9);
        c.g[T2][0] = random.rotate_left(13);
        c.g[T3][0] = random.rotate_left(21);
        c.f[12] = rng.next_u32();
        c.f[13] = rng.next_u32();
        rng
    }

    macro_rules! boundary_test {
        ($name:ident, $entry:expr, $old:path, $new:path, $seeds:expr) => {
            boundary_test!($name, $entry, $old, $new, $seeds, |_c, _seed, _rng| {});
        };
        ($name:ident, $entry:expr, $old:path, $new:path, $seeds:expr, $tweak:expr) => {
            #[test]
            fn $name() {
                fn new(c: &mut Cpu) {
                    $new(c);
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
                let tweak: fn(&mut Cpu, u32, &mut difftest::Rng) = $tweak;
                fakes::boundary_mapped(
                    new,
                    $seeds,
                    &|c, seed| {
                        let mut rng = setup(c, seed, $entry);
                        tweak(c, seed, &mut rng);
                    },
                    keep,
                    &[],
                );
            }
        };
    }

    // -----------------------------------------------------------------------------------------
    // cFEStateTrophyRoom. Each test indexes a table of cases by `seed % len`, so every branch is
    // reached in the first 24 seeds; seeds 24..31 repeat the first cases with a call unwinding.

    /// The state's pointer fields the trophy functions read through.
    fn trophy_state(c: &mut Cpu, image: u32, info: u32) {
        c.bus.write32(THIS + TR_IMAGE, image);
        c.bus.write32(THIS + TR_INFO, info);
    }

    boundary_test!(
        trophy_init_boundary,
        0x001d_4368,
        ssx3_game_base::difftest::fakes::deleted_body,
        trophy_init_a,
        32,
        |c, seed, _rng| {
            // The screen: none, a pointer, a wide pointer.
            let screen = [
                0,
                SCREEN_OBJ as u64,
                wide(SCREEN_OBJ, 1),
                0,
                wide(SCREEN_OBJ, 2),
            ][seed as usize % 5];
            script(c, CREATE_SCREEN, [screen, screen, screen]);
        }
    );

    boundary_test!(
        trophy_on_activate_boundary,
        0x001d_43d0,
        ssx3_game_base::difftest::fakes::deleted_body,
        trophy_on_activate_a,
        8
    );

    boundary_test!(
        trophy_update_boundary,
        0x001d_4760,
        ssx3_game_base::difftest::fakes::deleted_body,
        trophy_update_a,
        16,
        |c, seed, _rng| {
            // The pending-request count: zero, one, several, negative, the extremes.
            let pending = [0, 1, 3, u32::MAX, 0x7fff_ffff, 0x8000_0000, 5, 0][seed as usize % 8];
            c.bus.write32(THIS + TR_PENDING, pending);
        }
    );

    /// (info, selection): the info widget missing or present with every selection arm.
    const INFO_CASES: [(bool, u64); 10] = [
        (false, 1),
        (false, 0),
        (true, 0),
        (true, 1),
        (true, 2),
        (true, 7),
        (true, 0x1_0000_0000),
        (true, u64::MAX),
        (true, 0x1_0000_0001),
        (true, 3),
    ];

    boundary_test!(
        trophy_show_info_boundary,
        0x001d_4890,
        ssx3_game_base::difftest::fakes::deleted_body,
        trophy_show_info_a,
        32,
        |c, seed, rng| {
            let (present, selection) = INFO_CASES[seed as usize % INFO_CASES.len()];
            trophy_state(c, widget(seed), if present { widget(seed + 3) } else { 0 });
            c.g[A1][0] = selection;
            c.bus.write8(
                THIS + TR_PROFILE,
                [0u8, 1, 0x7f, 0x80, 0xff][seed as usize % 5],
            );
            c.bus.write32(THIS + TR_KIND, word(rng));
        }
    );

    /// (selection, query answer, medal answer, texture word): negative, zero and positive
    /// selections with every query answer (-1, a valid index, a wide one) and texture handles
    /// that are non-negative or negative.
    const IMAGE_CASES: [(u64, u64, u64, u32); 20] = [
        (u64::MAX, 0, 0, 3),
        (0x8000_0000_0000_0000, 0, 1, 3),
        (0, 0, 0, 3),
        (0, 0, 1, 3),
        (0, 0, 1, 0xffff_ffff),
        (1, u64::MAX, 0, 3),
        (1, 0, 0, 3),
        (1, 2, 0, 7),
        (2, 4, 0, 0xffff_fff0),
        (2, 1, 0, 0),
        (5, 0x1_0000_0002, 0, 4),
        (5, 0xffff_ffff, 0, 4),
        (0x1_0000_0000, 0, 1, 3),
        (3, 3, 0, 0x8000_0000),
        (4, 0, 0, 9),
        (1, 4, 1, 1),
        (0, 5, 1, 0x7fff_ffff),
        (1, 3, 0, 2),
        (7, u64::MAX, 1, 3),
        (0x1_0000_0003, 2, 0, 6),
    ];

    boundary_test!(
        trophy_show_image_boundary,
        0x001d_47a0,
        ssx3_game_base::difftest::fakes::deleted_body,
        trophy_show_image_a,
        32,
        |c, seed, rng| {
            let (selection, reward, medal, texture) =
                IMAGE_CASES[seed as usize % IMAGE_CASES.len()];
            c.g[A1][0] = selection;
            trophy_state(c, widget(seed), widget(seed + 1));
            c.bus
                .write8(THIS + TR_PROFILE, [0u8, 0x81, 7][seed as usize % 3]);
            for k in 0..5 {
                c.bus
                    .write32(THIS + TR_TEXTURES + 4 * k, texture.wrapping_add(k));
            }
            script(c, TROPHY_QUERY_REWARD, [reward, reward, reward]);
            script(c, PEAK_MEDAL, [medal, medal, medal]);
            let _ = rng;
        }
    );

    // The peak's info answer and the three entry objects' image words: which of the four
    // trophy images exist.

    /// Per slot: 0 = the request is negative (none), 1 = outstanding but not ready, 2 = ready.
    const LOAD_CASES: [[u32; 5]; 10] = [
        [0, 0, 0, 0, 0],
        [1, 1, 1, 1, 1],
        [2, 2, 2, 2, 2],
        [2, 0, 1, 2, 0],
        [0, 2, 0, 1, 2],
        [1, 2, 2, 0, 1],
        [2, 1, 0, 0, 2],
        [0, 0, 0, 0, 2],
        [1, 0, 0, 0, 0],
        [0, 2, 1, 2, 1],
    ];

    boundary_test!(
        trophy_load_textures_boundary,
        0x001d_4a20,
        ssx3_game_base::difftest::fakes::deleted_body,
        trophy_load_textures_a,
        32,
        |c, seed, rng| {
            let states = LOAD_CASES[seed as usize % LOAD_CASES.len()];
            for (k, state) in states.into_iter().enumerate() {
                // The fake readiness answer is "the handle is even"; a negative handle is no request.
                let handle = match state {
                    0 => 0xffff_fff0u32 | (k as u32 & 1),
                    1 => 0x11 + 2 * k as u32,
                    _ => 0x20 + 2 * k as u32,
                };
                c.bus.write32(THIS + TR_REQUESTS + 4 * k as u32, handle);
            }
            c.bus
                .write32(THIS + TR_PENDING, [3u32, 0, 5, 1][seed as usize % 4]);
            c.bus.write32(THIS + TR_SELECTION, word(rng));
            let data = AUX_OBJ + 0x40;
            c.bus
                .write32(data + 0x14, [0x20u32, 0x40, 0xfffffff0][seed as usize % 3]);
            script(c, IMAGE_DATA, [data as u64; 3]);
        }
    );

    boundary_test!(
        trophy_ctor_boundary,
        0x001d_4268,
        ssx3_game_base::difftest::fakes::deleted_body,
        trophy_ctor_a,
        32,
        |c, seed, _rng| {
            // The profile lane: bytes with the sign bit set or not and a nonzero upper half.
            c.g[A2][0] = [
                0,
                0x7f,
                0x80,
                0xff,
                0x1_0000_0002,
                0xffff_ffff_ffff_ff05,
                3,
                0x181,
            ][seed as usize % 8];
            c.g[A3][0] = [0, 1, 2, 5, 0x1_0000_0003, u64::MAX][(seed / 2) as usize % 6];
            c.g[T0][0] = [0, 2, 3, 1, 0x1_0000_0002, 9, u64::MAX][(seed / 3) as usize % 7];
        }
    );

    /// (kind, event, peak): kind 2 with event zero or not, kind 3, other kinds (the medal
    /// table), wide and negative lanes.
    const REWARD_CASES: [(u64, u64, u64); 16] = [
        (2, 0, 1),
        (2, 1, 1),
        (2, 0x1_0000_0000, 2),
        (3, 0, 0),
        (3, 5, 4),
        (0, 0, 0),
        (0, 1, 1),
        (1, 2, 0),
        (1, 3, 2),
        (4, 1, 3),
        (5, 0, 5),
        (0x1_0000_0002, 1, 1),
        (u64::MAX, 2, 2),
        (6, 0, 0xffff_ffff_ffff_fffe),
        (0x1_0000_0003, 2, 0),
        (1, 0x1_0000_0001, 1),
    ];

    boundary_test!(
        trophy_query_reward_boundary,
        0x001c_ed90,
        ssx3_game_base::difftest::fakes::deleted_body,
        trophy_query_reward_a,
        32,
        |c, seed, _rng| {
            let (kind, event, peak) = REWARD_CASES[seed as usize % REWARD_CASES.len()];
            c.g[A0][0] = wide(7, seed);
            c.g[A3][0] = kind;
            c.g[A2][0] = peak;
            c.g[T0][0] = event;
        }
    );

    // -----------------------------------------------------------------------------------------
    // MemCardStateBase. The constructors and the destructor have no branches (lanes and answers
    // vary); the shutdown's cases cover every arm of its three conditions, an active and an
    // idle manager and an allocated buffer with and without a pointer.

    boundary_test!(
        memcard_ctor_2_boundary,
        0x001d_5330,
        ssx3_game_base::difftest::fakes::deleted_body,
        memcard_ctor_2_a,
        24,
        |c, seed, _rng| {
            c.g[A2][0] = [0, 1, 2, 0x1_0000_0001, u64::MAX][seed as usize % 5];
            c.g[A3][0] = [0, 0x55, 0x1_0000_0000, u64::MAX][(seed / 2) as usize % 4];
            c.bus
                .write16(MC_TITLE_FLAGS_SOURCE, 0x1234u32.wrapping_add(seed) as u16);
        }
    );

    boundary_test!(
        memcard_ctor_boundary,
        0x001d_53b0,
        ssx3_game_base::difftest::fakes::deleted_body,
        memcard_ctor_a,
        24,
        |c, seed, _rng| {
            c.g[A2][0] = [0, 1, 2, 0x1_0000_0001, u64::MAX][seed as usize % 5];
            c.bus
                .write16(MC_TITLE_FLAGS_SOURCE, 0x4321u32.wrapping_add(seed) as u16);
        }
    );

    boundary_test!(
        memcard_dtor_boundary,
        0x001d_5428,
        ssx3_game_base::difftest::fakes::deleted_body,
        memcard_dtor_a,
        24,
        |c, seed, _rng| {
            c.g[A1][0] = [0, 1, 3, 0x1_0000_0001, u64::MAX][seed as usize % 5];
            c.bus.write32(GAME_GP.wrapping_sub(0x10c8), THIS);
        }
    );

    /// (type, buffer state, error, manager active, buffer present).
    const SHUTDOWN_CASES: [(u32, u32, u32, bool, bool); 16] = [
        (1, 2, 0, true, true),
        (1, 2, 0, false, false),
        (1, 2, 5, true, true),
        (1, 1, 0, true, true),
        (1, 1, 0, false, false),
        (1, 0, 0, false, true),
        (2, 2, 0, true, true),
        (0, 1, 0, false, true),
        (0, 1, 3, true, false),
        (2, 1, 0, true, true),
        (1, 3, 0, false, true),
        (3, 2, 0, true, false),
        (1, 2, 0, false, true),
        (0, 0, 0, true, true),
        (1, 1, 7, false, true),
        (1, 2, 1, false, false),
    ];

    boundary_test!(
        memcard_shutdown_boundary,
        0x001d_58b8,
        ssx3_game_base::difftest::fakes::deleted_body,
        memcard_shutdown_a,
        32,
        |c, seed, _rng| {
            let (kind, state, error, active, buffer) =
                SHUTDOWN_CASES[seed as usize % SHUTDOWN_CASES.len()];
            c.bus.write32(THIS + MC_TYPE, kind);
            c.bus.write32(THIS + MC_BUFFER_STATE, state);
            c.bus.write32(THIS + MC_ERROR, error);
            c.bus
                .write32(THIS + MC_BUFFER, if buffer { AUX_OBJ + 0x80 } else { 0 });
            c.bus.write32(THIS + MC_CURSOR, 0x1234);
            c.bus.write32(MANAGER_OBJ + MANAGER_ACTIVE, active as u32);
            script(c, GET_MANAGER, [MANAGER_OBJ as u64; 3]);
        }
    );

    // -----------------------------------------------------------------------------------------
    // cOVStateOverlay and the pause-freeride shutdown.

    /// (held word, transition manager present, state found, PDA open).
    const OVERLAY_CASES: [(u32, bool, bool, u32); 12] = [
        (0, true, true, 0),
        (0, true, false, 5),
        (1, true, true, 0),
        (1, false, true, 1),
        (1, true, false, 1),
        (7, false, false, 0),
        (1, true, true, 9),
        (0, false, false, 1),
        (3, true, true, 0),
        (0, true, true, 2),
        (1, false, false, 3),
        (0x8000_0000, true, false, 0),
    ];

    fn overlay_fixture(c: &mut Cpu, seed: u32) {
        let (held, transition, found, open) = OVERLAY_CASES[seed as usize % OVERLAY_CASES.len()];
        c.bus.write32(THIS + OV_CUTSCENE_HELD, held);
        c.bus.write32(THIS + OV_PDA_OPEN, open);
        c.bus.write32(
            APP_OBJ + APP_GAME_UI,
            if transition { TRANSITION_OBJ } else { 0 },
        );
        let state = if found {
            wide(widget(seed + 2), seed)
        } else {
            0
        };
        script(c, FIND_STATE, [state, state, state]);
    }

    boundary_test!(
        overlay_shutdown_boundary,
        0x0020_a430,
        ssx3_game_base::difftest::fakes::deleted_body,
        overlay_shutdown_a,
        32,
        |c, seed, _rng| overlay_fixture(c, seed)
    );

    boundary_test!(
        pause_freeride_shutdown_boundary,
        0x001f_88e8,
        ssx3_game_base::difftest::fakes::deleted_body,
        pause_freeride_shutdown_a,
        8
    );

    boundary_test!(
        overlay_on_widget_action_boundary,
        0x0020_a6a8,
        ssx3_game_base::difftest::fakes::deleted_body,
        overlay_on_widget_action_a,
        32,
        |c, seed, _rng| {
            // The transition manager and its event target each present or missing.
            let manager = [true, true, false, true][seed as usize % 4];
            let target = [true, false, true, true][(seed / 2) as usize % 4];
            c.bus.write32(
                APP_OBJ + APP_GAME_UI,
                if manager { TRANSITION_OBJ } else { 0 },
            );
            c.bus.write32(
                TRANSITION_OBJ + TRANSITION_EVENT_TARGET,
                if target { EVENT_TARGET_OBJ } else { 0 },
            );
            c.g[A1][0] = wide(widget(seed), seed);
            c.g[A2][0] = [0, 1, 6, 0x1_0000_0002, u64::MAX][seed as usize % 5];
        }
    );

    boundary_test!(
        overlay_play_object_anim_boundary,
        0x0020_a6f0,
        ssx3_game_base::difftest::fakes::deleted_body,
        overlay_play_object_anim_a,
        32,
        |c, seed, _rng| {
            c.g[A1][0] = (STRINGS + 0x20 * (seed % 4)) as u64;
            c.g[A2][0] = (STRINGS + 0x20 * ((seed / 2) % 4)) as u64;
            // The object found and the animation created: each missing or present.
            let found = [0u64, wide(widget(seed), seed), wide(widget(seed + 1), 1), 0]
                [(seed / 4) as usize % 4];
            let created = [
                wide(widget(seed + 2), seed),
                0,
                wide(AUX_OBJ, 2),
                wide(AUX_OBJ, 1),
            ][(seed / 3) as usize % 4];
            script(c, FIND_OBJECT, [found; 3]);
            script(c, CREATE_ANIM, [created; 3]);
        }
    );

    boundary_test!(
        game_ui_results_screen_id_boundary,
        0x0020_a8b0,
        ssx3_game_base::difftest::fakes::deleted_body,
        game_ui_results_screen_id_a,
        32,
        |c, seed, _rng| {
            let states = [
                0u64,
                1,
                2,
                3,
                4,
                5,
                6,
                7,
                11,
                12,
                13,
                0x1_0000_0000,
                u64::MAX,
                0x1_0000_0004,
                0x8000_0004,
                0x1_0000_0006,
                9,
                10,
                0x100,
                0xffff_fffa,
            ];
            c.g[A0][0] = states[seed as usize % states.len()];
            c.g[A1][0] = [3u64, 0, 1, 0x1_0000_0003, 2, u64::MAX][(seed / 2) as usize % 6];
        }
    );

    // -----------------------------------------------------------------------------------------
    // GameUI_*. The game UI object is `TRANSITION_OBJ`; the state stack answers come from
    // scripts of the two stack lookups, so each case reaches the arm it names.

    fn script_all(c: &mut Cpu, target: u32, value: u64) {
        script(c, target, [value; 3]);
    }

    /// The state lookup: absent, present, present with a wide pointer.
    fn lookup_fixture(c: &mut Cpu, seed: u32) {
        let state = [
            0u64,
            STATE_OBJ as u64,
            wide(STATE_OBJ, 1),
            0,
            wide(STATE_OBJ, 2),
        ][seed as usize % 5];
        script_all(c, FIND_STATE, state);
    }

    boundary_test!(
        game_ui_is_replay_menu_open_boundary,
        0x0020_cb58,
        ssx3_game_base::difftest::fakes::deleted_body,
        game_ui_is_replay_menu_open_a,
        32,
        |c, seed, _rng| lookup_fixture(c, seed)
    );

    boundary_test!(
        game_ui_is_pause_menu_open_boundary,
        0x0020_cba0,
        ssx3_game_base::difftest::fakes::deleted_body,
        game_ui_is_pause_menu_open_a,
        32,
        |c, seed, _rng| lookup_fixture(c, seed)
    );

    /// (pause menu open, current state, flag word, the state's own answer).
    const CAN_OPEN_CASES: [(u64, bool, u32, u64); 12] = [
        (1, true, 0, 1),
        (1, false, 0, 1),
        (0, false, 0, 1),
        (0, true, 1, 7),
        (0, true, 3, 7),
        (0, true, 0, 0),
        (0, true, 2, 5),
        (0, true, 0, 0x1_0000_0001),
        (0, true, 0xfffe, 9),
        (0, true, 0xffff, 9),
        (0x1_0000_0000, true, 0, 3),
        (2, false, 0, 4),
    ];

    boundary_test!(
        game_ui_can_open_pause_menu_boundary,
        0x0020_cbe8,
        ssx3_game_base::difftest::fakes::deleted_body,
        game_ui_can_open_pause_menu_a,
        32,
        |c, seed, _rng| {
            let (open, state, flags, answer) = CAN_OPEN_CASES[seed as usize % CAN_OPEN_CASES.len()];
            script_all(c, IS_PAUSE_MENU_OPEN, open);
            script_all(
                c,
                GET_CURRENT_STATE,
                if state { STATE_OBJ as u64 } else { 0 },
            );
            c.bus.write32(STATE_OBJ + STATE_FLAGS, flags);
            script_all(c, vt_target(STATE_ALLOWS_PAUSE), answer);
        }
    );

    /// (mode byte, path byte): the finish-screen choices, including negative bytes.
    const FINISH_CASES: [(u8, u8); 16] = [
        (0, 0),
        (0, 2),
        (1, 0),
        (1, 2),
        (2, 1),
        (3, 3),
        (4, 0),
        (4, 1),
        (5, 0),
        (6, 1),
        (7, 1),
        (0x80, 0),
        (0xff, 1),
        (1, 0xfe),
        (6, 2),
        (4, 2),
    ];

    boundary_test!(
        game_ui_open_finish_screen_boundary,
        0x0020_cc60,
        ssx3_game_base::difftest::fakes::deleted_body,
        game_ui_open_finish_screen_a,
        32,
        |c, seed, _rng| {
            let (mode, path) = FINISH_CASES[seed as usize % FINISH_CASES.len()];
            c.bus.write8(NEW_RACE + NEW_RACE_MODE, mode);
            c.bus.write8(NEW_RACE + NEW_RACE_PATH, path);
            c.bus.write32(GAME_GP.wrapping_sub(0x9f4), 0x77);
        }
    );

    /// (online, comm present, game UI flag, mission active answer, path, mode, flow state).
    const PAUSE_CASES: [(u32, bool, u32, u64, u8, u8, u32); 24] = [
        (1, true, 1, 0, 0, 0, 0),
        (1, true, 0, 0, 0, 0, 0),
        (1, false, 1, 0, 0, 0, 0),
        (5, true, 3, 0, 1, 1, 0),
        (0, true, 1, 1, 0, 0, 0),
        (0, true, 1, 0x1_0000_0000, 0, 0, 0),
        (0, true, 1, 0, 0, 1, 0),
        (0, true, 1, 0, 0, 4, 0x0b),
        (0, true, 1, 0, 0, 4, 0),
        (0, true, 1, 0, 1, 1, 0x0b),
        (0, true, 1, 0, 1, 1, 0),
        (0, true, 1, 0, 1, 4, 0),
        (0, true, 1, 0, 2, 4, 0x0b),
        (0, true, 1, 0, 0x80, 4, 5),
        (0, true, 1, 0, 3, 3, 0x1_0000_0b),
        (0, true, 1, 0, 0, 0x84, 0),
        (1, true, 1, 0, 0, 0, 7),
        (1, true, 2, 0, 1, 1, 7),
        (0, false, 0, 1, 0, 4, 0x0b),
        (0, false, 0, 0, 0, 1, 0x0b),
        (0, true, 0, 0, 2, 2, 0x0a),
        (2, true, 0x8000_0000, 0, 0, 0, 0),
        (0, true, 1, 0, 0, 4, 0xffff_ffff),
        (1, true, 1, 0, 0, 0, 0),
    ];

    boundary_test!(
        game_ui_open_pause_menu_boundary,
        0x0020_ca10,
        ssx3_game_base::difftest::fakes::deleted_body,
        game_ui_open_pause_menu_a,
        32,
        |c, seed, _rng| {
            let (online, comm, flag, mission, path, mode, flow) =
                PAUSE_CASES[seed as usize % PAUSE_CASES.len()];
            c.bus.write32(NET_OPTIONS, online);
            c.bus
                .write32(GAME_GP.wrapping_sub(0x204), if comm { COMM_OBJ } else { 0 });
            c.bus.write32(TRANSITION_OBJ + GAME_UI_NET_FLAG, flag);
            c.bus.write32(TRANSITION_OBJ + GAME_UI_FLOW_STATE, flow);
            script_all(c, LOCAL_MISSION_ACTIVE, mission);
            c.bus.write8(NEW_RACE + NEW_RACE_PATH, path);
            c.bus.write8(NEW_RACE + NEW_RACE_MODE, mode);
            c.bus.write8(GAME_GP.wrapping_sub(0xc88), 0x5a);
        }
    );

    /// (menu result, current state, flow state, state id, online, states pointer present).
    const UPDATE_CASES: [(u32, bool, u32, u32, u32, bool); 20] = [
        (0, true, 0, 0, 0, true),
        (1, true, 0, 0, 0, true),
        (2, false, 0, 0, 0, true),
        (2, true, 0, 0, 0, true),
        (2, true, 2, 0, 0, true),
        (2, true, 2, 8, 0, true),
        (2, true, 2, 8, 1, true),
        (2, true, 2, 8, 0x8000_0000, true),
        (3, true, 0, 0, 0, true),
        (4, true, 0, 0, 0, true),
        (5, true, 0, 0, 0, true),
        (6, false, 0, 0, 0, true),
        (0xffff_ffff, true, 0, 0, 0, true),
        (0x8000_0000, true, 0, 0, 0, true),
        (3, false, 0, 0, 0, false),
        (4, true, 0, 0, 0, false),
        (2, false, 2, 8, 1, false),
        (1, false, 0, 0, 0, true),
        (0, false, 0, 0, 0, false),
        (2, true, 3, 8, 1, true),
    ];

    boundary_test!(
        game_ui_update_boundary,
        0x0020_cfd0,
        ssx3_game_base::difftest::fakes::deleted_body,
        game_ui_update_a,
        32,
        |c, seed, _rng| {
            let (result, current, flow, id, online, states) =
                UPDATE_CASES[seed as usize % UPDATE_CASES.len()];
            c.bus.write32(GAME_GP.wrapping_sub(0x9f4), result);
            script_all(
                c,
                GET_CURRENT_STATE,
                if current { STATE_OBJ as u64 } else { 0 },
            );
            c.bus.write32(TRANSITION_OBJ + GAME_UI_FLOW_STATE, flow);
            c.bus.write32(STATE_OBJ + STATE_ID_FIELD, id);
            c.bus.write32(NET_OPTIONS, online);
            // `engine + 0x18` is zero for this engine word: no current-state lookup.
            c.bus.write32(
                TRANSITION_OBJ + GAME_UI_ENGINE,
                if states {
                    ENGINE_OBJ
                } else {
                    0u32.wrapping_sub(ENGINE_STATE_MANAGER)
                },
            );
        }
    );

    /// One case of `GameUI_OpenScreenForState`.
    struct StateCase {
        replay: u32,
        mode: u64,
        sub: u8,
        path: u8,
        event: u8,
        do_replay: u32,
        online: u32,
        record0: u32,
        record1: u32,
        awards: u64,
        cash: u32,
    }

    #[allow(clippy::too_many_arguments)]
    fn sc(
        replay: u32,
        mode: u64,
        sub: u8,
        path: u8,
        event: u8,
        do_replay: u32,
        online: u32,
        record0: u32,
        record1: u32,
        awards: u64,
        cash: u32,
    ) -> StateCase {
        StateCase {
            replay,
            mode,
            sub,
            path,
            event,
            do_replay,
            online,
            record0,
            record1,
            awards,
            cash,
        }
    }

    boundary_test!(
        game_ui_open_screen_for_state_boundary,
        0x0020_a8f8,
        ssx3_game_base::difftest::fakes::deleted_body,
        game_ui_open_screen_for_state_a,
        32,
        |c, seed, _rng| {
            let cases = [
                // Pre-event: replay, free ride, race, multiplayer, challenge, freestyle.
                sc(0, 2, 1, 5, 0, 1, 0, 0, 0, 0, 0),
                sc(0, 2, 4, 5, 0, 0, 0, 0, 0, 0, 0),
                sc(0, 2, 1, 5, 0, 0, 0, 0, 0, 0, 0),
                sc(0, 2, 1, 2, 3, 0, 0, 0, 0, 0, 0),
                sc(0, 2, 1, 1, 4, 0, 0, 0, 0, 0, 0),
                sc(0, 2, 1, 1, 12, 0, 0, 0, 0, 0, 0),
                sc(0, 2, 1, 1, 3, 0, 0, 0, 0, 0, 0),
                sc(0, 2, 1, 1, 11, 0, 0, 0, 0, 0, 0),
                // A running replay blocks it (mode word 1..9 or negative), 10 and up does not.
                sc(5, 2, 1, 1, 0, 0, 0, 0, 0, 0, 0),
                sc(0xffff_ffff, 7, 1, 1, 0, 0, 0, 0, 0, 0, 0),
                sc(10, 2, 1, 1, 0, 0, 0, 0, 0, 0, 0),
                sc(0x7fff_ffff, 2, 1, 5, 0, 0, 0, 0, 0, 0, 0),
                // Other states and a wide state: only the exit status.
                sc(0, 3, 1, 1, 0, 0, 0, 0, 0, 0, 0),
                sc(0, 0x1_0000_0002, 1, 1, 0, 0, 0, 0, 0, 0, 0),
                sc(0, 0, 1, 1, 0, 0, 0, 0, 0, 0, 0),
                sc(0, u64::MAX, 1, 1, 0, 0, 0, 0, 0, 0, 0),
                // Post-event, free ride.
                sc(0, 7, 4, 1, 1, 0, 0, 0, 0, 0, 0),
                sc(0, 7, 4, 1, 8, 0, 1, 0, 0, 0, 0),
                // Post-event, a new record: offline (top times) or online (results screen).
                sc(0, 7, 1, 1, 0, 0, 0, 0, 0xffff_ffff, 0, 0),
                sc(0, 7, 1, 1, 1, 0, 1, 0xffff_ffff, 3, 0, 0),
                // Post-event, no record: awards, cash, neither.
                sc(0, 7, 1, 1, 6, 0, 0, 0xffff_ffff, 0xffff_fffe, 3, 0),
                sc(0, 7, 1, 1, 11, 0, 0, 0x8000_0000, 0xffff_ffff, 0, 5),
                sc(0, 7, 1, 1, 7, 0, 0, 0xffff_ffff, 0xffff_ffff, 0, 0),
                sc(0, 7, 1, 1, 10, 0, 1, 0xffff_ffff, 0xffff_ffff, u64::MAX, 0),
                // The same post-event cases again (these seeds unwind one call each).
                sc(0, 7, 1, 1, 12, 0, 1, 0xffff_ffff, 0, 0, 0),
                sc(0, 7, 1, 1, 0, 0, 0, 5, 0xffff_ffff, 0, 0),
                sc(0, 7, 1, 1, 5, 0, 1, 0xffff_ffff, 0xffff_ffff, 2, 7),
                sc(0, 7, 1, 1, 8, 0, 0, 0xffff_ffff, 0xffff_ffff, 0, 9),
                sc(0, 7, 1, 1, 0x80, 0, 1, 0xffff_ffff, 0xffff_ffff, 0, 0),
                sc(0, 7, 0, 1, 9, 0, 0, 0xffff_ffff, 0xffff_ffff, 0, 0),
                sc(0, 7, 2, 1, 4, 0, 1, 1, 0xffff_ffff, 0, 0),
                sc(0, 7, 1, 1, 2, 0, 1, 0xffff_ffff, 0xffff_ffff, 1, 0),
            ];
            let case = &cases[seed as usize % cases.len()];
            c.bus.write32(REPLAY_OBJ, case.replay);
            c.g[A0][0] = case.mode;
            c.bus.write8(NEW_RACE + NEW_RACE_MODE, case.sub);
            c.bus.write8(NEW_RACE + NEW_RACE_PATH, case.path);
            c.bus.write8(NEW_RACE + NEW_RACE_EVENT, case.event);
            c.bus.write32(GAME_GP.wrapping_sub(0x1ec8), case.do_replay);
            c.bus.write32(NET_OPTIONS, case.online);
            c.bus.write32(IFACE_OBJ + SCORE_HIGH_INDEX_0, case.record0);
            c.bus.write32(IFACE_OBJ + SCORE_HIGH_INDEX_1, case.record1);
            c.bus.write32(IFACE_OBJ + REWARD_LAST_CASH, case.cash);
            script_all(c, TOTAL_USER_AWARDS, case.awards);
            c.bus
                .write32(HOLDER_OBJ, [0u32, 3, 0xff][seed as usize % 3]);
            c.bus.write32(GAME_GP.wrapping_sub(0x9f4), 0x77);
            // Half of the seeds hold the replay as a live typed object (its state is read).
            if seed % 2 == 0 {
                adopt_replay(c, REPLAY_OBJ);
            }
            // Half of the seeds, across the replay's halves: the manager is typed (block stale).
            if (seed / 2) % 2 == 1 {
                difftest::hold_live::<GameModeMan>(c, HOLDER_OBJ);
            }
        }
    );

    // -----------------------------------------------------------------------------------------
    // OVScreenBCFail and OVScreenPauseFreeride.

    /// Points the state chain's index table at small entries so the selected value's address
    /// stays inside the image, and sets the chain depth (the word is decremented first).
    fn chain_fixture(c: &mut Cpu, seed: u32) {
        c.bus.write32(GAME_GP.wrapping_sub(0x69c), 1 + seed % 4);
        for k in 0..8u32 {
            c.bus.write32(STATE_INDEX_TABLE + 4 * k, (k + seed) % 5);
        }
    }

    /// (widget, event, row, animation index): the widget missing; event 5 with rows 0, 2 and
    /// others; event 6 with the animation found (a small index, a wide one with bits above 16)
    /// and missing (0xffff); other events.
    const BC_CASES: [(bool, u64, u32, u64); 20] = [
        (false, 5, 0, 0),
        (false, 6, 0, 0),
        (true, 5, 0, 0),
        (true, 5, 2, 0),
        (true, 5, 1, 0),
        (true, 5, 3, 0),
        (true, 5, 0xffff_ffff, 0),
        (true, 6, 0, 0xffff),
        (true, 6, 0, 3),
        (true, 6, 0, 0x1_0003),
        (true, 6, 0, 0x1_ffff),
        (true, 6, 2, 0),
        (true, 0, 0, 0),
        (true, 1, 0, 0),
        (true, 7, 2, 0),
        (true, 0x1_0000_0005, 0, 0),
        (true, 0x1_0000_0006, 0, 3),
        (true, u64::MAX, 0, 0),
        (true, 5, 0, 1),
        (true, 6, 5, 0xffff),
    ];

    boundary_test!(
        bc_fail_on_widget_action_boundary,
        0x001f_7800,
        ssx3_game_base::difftest::fakes::deleted_body,
        bc_fail_on_widget_action_a,
        32,
        |c, seed, rng| {
            let (present, event, row, anim) = BC_CASES[seed as usize % BC_CASES.len()];
            let target = widget(seed + 2);
            c.g[A1][0] = if present { wide(target, seed) } else { 0 };
            c.g[A2][0] = event;
            c.bus.write32(target + WIDGET_DATA, row);
            c.bus.write32(THIS + BC_STATE, word(rng));
            script_all(c, FIND_ANIM, anim);
            chain_fixture(c, seed);
            // Seeds 16 on write `LocalMissionId` into a live typed manager (stale guest bytes):
            // the zero-row case runs both ways (seeds 2 and 22).
            if seed >= 16 {
                difftest::adopt_stale::<WScriptMan>(c, LOBBY_OBJ);
            }
        }
    );

    /// (rows, busy byte, entry words zero?): the row count against eight and the row index, the
    /// busy byte selecting a row or none, and the entries empty or not.
    const ACTIVATE_CASES: [(u32, u8, u8); 16] = [
        (0, 0, 0),
        (1, 0, 0),
        (3, 1, 1),
        (8, 2, 2),
        (12, 7, 3),
        (0xffff_ffff, 0, 0),
        (8, 0xff, 0),
        (5, 3, 1),
        (2, 1, 2),
        (8, 0, 3),
        (6, 5, 1),
        (4, 2, 0),
        (7, 6, 2),
        (8, 4, 3),
        (1, 1, 0),
        (2, 0, 1),
    ];

    boundary_test!(
        pause_freeride_on_activate_boundary,
        0x001f_85c0,
        ssx3_game_base::difftest::fakes::deleted_body,
        pause_freeride_on_activate_a,
        32,
        |c, seed, rng| {
            let (rows, busy, empties) = ACTIVATE_CASES[seed as usize % ACTIVATE_CASES.len()];
            // The row-name format of the old body's `sprintf` and its C library state: on hash
            // words it overflows the stack buffer onto the saved return address.
            difftest::c_library(c);
            difftest::put_c_str(c, 0x004a_2138, "%d");
            c.bus.write32(THIS + PF_ITEM_COUNT, rows);
            c.bus.write32(THIS + PF_GROUP, SCREEN_OBJ);
            c.bus.write8(GAME_GP.wrapping_sub(0xc88), busy);
            // The row words index the entry table (14 words at `+0xd8`).
            for k in 0..8u32 {
                c.bus.write32(THIS + PF_ITEMS + 4 * k, (k + seed) % 6);
            }
            for k in 0..14u32 {
                let empty = (k + seed) % 4 < empties as u32 % 3 + 1;
                c.bus.write32(
                    THIS + PF_ENTRIES + 4 * k,
                    if empty { 0 } else { word(rng) | 1 },
                );
            }
            // The row widgets: found or not, in a pattern over the rows.
            let found = widget(seed + 1) as u64;
            script(c, FIND_OBJECT, [found, 0, found]);
        }
    );

    /// (state, unread count answer, alpha, speed, widget found, comm object, timeouts):
    /// every fade arm (sum at or above one, between, below zero) with the title widget found or
    /// not, each state in and out of 1, 2 and 4, and the four time-out combinations.
    #[allow(clippy::type_complexity)]
    const UPDATE_PF_CASES: [(u32, u64, u32, u32, bool, bool, u32, u32); 24] = [
        (1, 1, 0x3f00_0000, 0x3f19_999a, true, true, 5, 5),
        (2, 3, 0x3f66_6666, 0x3d4c_cccd, true, true, 0, 5),
        (4, 2, 0xbe4c_cccd, 0xbf00_0000, true, true, 5, 0),
        (4, 1, 0x3f00_0000, 0x3d4c_cccd, false, true, 0, 0),
        (3, 1, 0x3f00_0000, 0x3d4c_cccd, true, true, 5, 5),
        (0, 1, 0x3f00_0000, 0x3d4c_cccd, true, false, 5, 5),
        (1, 0, 0x3f00_0000, 0x3d4c_cccd, true, true, 5, 5),
        (2, u64::MAX, 0x3f00_0000, 0x3d4c_cccd, true, true, 5, 0),
        (5, 4, 0x3f80_0000, 0x0000_0000, true, true, 0, 0),
        (1, 4, 0x0000_0000, 0x0000_0000, true, true, 5, 5),
        (1, 4, 0x8000_0000, 0x0000_0000, true, true, 0, 5),
        (2, 1, 0x3f80_0000, 0x3f80_0000, false, true, 5, 5),
        (4, 1, 0xbf80_0000, 0xbf80_0000, true, false, 0, 5),
        (4, 0x1_0000_0001, 0x3e80_0000, 0x3e80_0000, true, true, 5, 5),
        (6, 1, 0x3f00_0000, 0x3f00_0000, true, true, 5, 5),
        (1, 1, 0x3f7f_ffff, 0x3380_0000, true, true, 0, 0),
        (2, 1, 0x3f7f_ffff, 0x3f00_0000, true, true, 5, 0),
        (4, 1, 0xbf00_0000, 0x3f00_0000, false, true, 0, 5),
        (4, 1, 0x3f00_0000, 0xbf00_0000, true, true, 5, 5),
        (0, 0, 0, 0, false, true, 5, 5),
        (1, 1, 0x3f00_0000, 0x3f19_999a, true, false, 0, 0),
        (3, 2, 0x3f00_0000, 0x3f19_999a, false, true, 0, 5),
        (2, 2, 0xbf00_0000, 0xbf00_0000, true, true, 0, 0),
        (4, 1, 0x7f7f_ffff, 0x7f7f_ffff, true, true, 5, 0),
    ];

    boundary_test!(
        pause_freeride_update_boundary,
        0x001f_8728,
        ssx3_game_base::difftest::fakes::deleted_body,
        pause_freeride_update_a,
        32,
        |c, seed, rng| {
            let (state, unread, alpha, speed, found, comm, timeout, timeout_max) =
                UPDATE_PF_CASES[seed as usize % UPDATE_PF_CASES.len()];
            c.bus.write32(THIS + PF_STATE, state);
            c.bus.write32(THIS + PF_ALPHA, alpha);
            c.bus.write32(THIS + PF_ALPHA_SPEED, speed);
            c.bus.write32(THIS + PF_GROUP, SCREEN_OBJ);
            script_all(c, MESSAGE_UNREAD_COUNT, unread);
            let title = widget(seed + 1);
            script_all(c, FIND_OBJECT, if found { title as u64 } else { 0 });
            for k in 0..4u32 {
                c.bus
                    .write32(title + WIDGET_COLOUR + 4 * k, word(rng) | 0x3f00_0000);
            }
            c.bus.write32(
                GAME_GP.wrapping_sub(0x204),
                if comm { LOBBY_OBJ } else { 0 },
            );
            c.bus.write32(LOBBY_OBJ + COMM_TIMEOUT, timeout);
            c.bus.write32(LOBBY_OBJ + COMM_TIMEOUT_MAX, timeout_max);
            chain_fixture(c, seed);
        }
    );

    /// (state id, misc word, awards answer, last cash, online, comm present): every id class of
    /// the first jump table, every misc value of the second, and state 15's three arms.
    const MENU_RESULT_CASES: [(u32, u32, u64, u32, u32, bool); 32] = [
        (8, 0, 0, 0, 0, true),
        (9, 3, 0, 0, 0, true),
        (20, 0, 0, 0, 0, true),
        (21, 0, 0, 0, 0, true),
        (7, 0, 0, 0, 0, true),
        (35, 0, 0, 0, 0, true),
        (22, 9, 0, 0, 0, true),
        (22, 6, 0, 0, 0, true),
        (22, 0xffff_ffff, 0, 0, 0, true),
        (22, 1, 0, 0, 0, true),
        (10, 0, 0, 0, 0, true),
        (11, 9, 0, 0, 0, true),
        (10, 1, 0, 0, 0, true),
        (11, 2, 0, 0, 0, true),
        (10, 3, 0, 0, 0, true),
        (11, 4, 0, 0, 0, true),
        (10, 5, 0, 0, 0, true),
        (11, 6, 0, 0, 0, true),
        (10, 7, 0, 0, 0, true),
        (11, 8, 0, 0, 0, true),
        (10, 8, 0, 0, 1, true),
        (10, 8, 0, 0, 1, false),
        (15, 0x13, 0, 0, 0, true),
        (15, 0, 3, 0, 0, true),
        (15, 0, 0, 5, 0, true),
        (15, 0, u64::MAX, 0, 0, true),
        (16, 0, 0, 0, 0, true),
        (22, 5, 0, 0, 0, true),
        (22, 2, 0, 0, 0, true),
        (22, 8, 0, 0, 0, true),
        (10, 7, 0, 0, 1, true),
        (11, 8, 0, 0, 1, true),
    ];

    boundary_test!(
        game_ui_handle_menu_result_boundary,
        0x0020_ccf8,
        ssx3_game_base::difftest::fakes::deleted_body,
        game_ui_handle_menu_result_a,
        32,
        |c, seed, rng| {
            let (id, misc, awards, cash, online, comm) =
                MENU_RESULT_CASES[seed as usize % MENU_RESULT_CASES.len()];
            script_all(c, GET_CURRENT_STATE, STATE_OBJ as u64);
            c.bus.write32(STATE_OBJ + STATE_ID_FIELD, id);
            c.bus.write32(GAME_GP.wrapping_sub(0x9f0), misc);
            script_all(c, TOTAL_USER_AWARDS, awards);
            c.bus.write32(IFACE_OBJ + REWARD_LAST_CASH, cash);
            c.bus.write32(NET_OPTIONS, online);
            c.bus
                .write32(GAME_GP.wrapping_sub(0x204), if comm { COMM_OBJ } else { 0 });
            c.bus
                .write8(RESULTS_KIND, [0u8, 1, 6, 0x80][seed as usize % 4]);
            c.bus.write32(HOLDER_OBJ, word(rng));
            // Half of the seeds: the manager is typed (its block stale).
            if seed % 2 == 1 {
                difftest::hold_live::<GameModeMan>(c, HOLDER_OBJ);
            }
        }
    );

    /// (item count, labels in the locale, game can pause answer, game UI flag, flow state, online):
    /// the row count against eight, localized and unlocalized labels, and each arm of the
    /// offline entry clearing.
    const INIT_CASES: [(u32, u64, u64, u32, u32, u32); 20] = [
        (0, 0, 1, 0, 0, 0),
        (3, 1, 1, 0, 0x0b, 0),
        (8, 0, 0, 0, 0, 0),
        (12, 1, 1, 1, 0, 0),
        (0xffff_ffff, 0, 1, 0, 0x0b, 1),
        (5, 0, 1, 0, 0, 0),
        (2, 1, 0, 1, 0x0b, 0),
        (8, 1, 1, 1, 0, 1),
        (1, 0, 0, 0, 0, 0),
        (4, 0, 1, 1, 0x0a, 0),
        (6, 1, 1, 0, 0, 0),
        (7, 0, 0, 1, 0x0b, 1),
        (0, 1, 1, 1, 0, 0),
        (3, 0, 0x1_0000_0000, 0, 0, 0),
        (9, 1, 1, 0, 0x0b, 0),
        (2, 0, 1, 0, 0, 1),
        (8, 0, 0, 0, 0x0b, 0),
        (5, 1, 1, 1, 0, 0),
        (1, 0, 1, 0, 0, 0),
        (3, 1, 0, 0, 0x0b, 0),
    ];

    boundary_test!(
        pause_freeride_init_boundary,
        0x001f_8168,
        ssx3_game_base::difftest::fakes::deleted_body,
        pause_freeride_init_a,
        32,
        |c, seed, _rng| {
            let (rows, localized, can_pause, ui_flag, flow, online) =
                INIT_CASES[seed as usize % INIT_CASES.len()];
            c.bus.write32(THIS + PF_ITEM_COUNT, rows);
            // The row words index the label table (the first few entries are real strings).
            for k in 0..8u32 {
                c.bus.write32(THIS + PF_ITEMS + 4 * k, (k + seed) % 6);
            }
            // The locale object: the custom object, whose table answers the string query.
            c.bus.write32(ENGINE_OBJ + LOCALE_FIELD, CUSTOM_OBJ);
            script(
                c,
                vt_target(LOCALE_HAS_STRING),
                [localized, 0, localized ^ 1],
            );
            let found = widget(seed + 1) as u64;
            script(c, FIND_OBJECT, [found, 0, found]);
            script_all(c, GAME_CAN_PAUSE, can_pause);
            c.bus.write32(TRANSITION_OBJ + GAME_UI_PDA_FLAG, ui_flag);
            c.bus.write32(TRANSITION_OBJ + GAME_UI_FLOW_STATE, flow);
            c.bus.write32(NET_OPTIONS, online);
            c.bus.write8(GAME_GP.wrapping_sub(0xc88), (seed % 5) as u8);
        }
    );
}
