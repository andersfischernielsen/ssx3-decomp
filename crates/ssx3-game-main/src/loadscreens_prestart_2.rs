//! `loadscreens_prestart_2` (main), native (`docs/plans/single-loop.md`, cluster n24, list
//! `list-n24-main-loadscreens_prestart-2`): the game load screen render/update/load/try-exit,
//! the start screen constructor, the init load screen enter, and the two pre-screen load
//! leaves.
//!
//! The screen objects, the app (`gp - 0x848`), the graphics manager (`gp - 0x854`, v-table at
//! `+0x10d8`), the lodge/conquer flag words (`gp - 0x1718` / `gp - 0x1714`), the race setup block
//! (`0x0053_5bc8`) and the UI engine/state objects stay in guest RAM at their original layouts
//! and are reached through the named offsets below. Calls into still register-level code go
//! through `call_full` by address with whole 64-bit argument lanes (same-unit calls included),
//! and gcc 2.9x v-table slots through `vslot` with `this = obj + delta`.
//!
//! Floats: none of these bodies does float arithmetic; the ctor/render/load paths only copy
//! words and pointers. The start-screen constructor stores the caller's 32-bit argument verbatim
//! and returns its whole 64-bit `self`; the game load screen's try-exit normalises the whole
//! 64-bit result of `AppModule_TryExitWhenLoaded` to 0/1.
//!
//! `cGameLoadScreen_LoadPictures` formats the picture file names with the owned `sprintf`
//! (`ssx3_game_sys::printf`) into a `with_stack` frame of the old size (`0x110` bytes: the
//! `0x70`-byte name buffer at `frame+0` and the `cBigFile` object at `frame+0x70`); the name
//! buffer and the `cBigFile` are lent to `FILE_loadpackz` and the `cBigFile` ctor/close.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them (the old bodies leave the graphics manager or
//! v-table pointers in unused lanes), incidental `v0` leftovers of void paths (the adapters leave
//! the last callee result untouched), and event delivery at the old loop back edges (the 60 Hz
//! boundary fixtures never make an event due). Kernel services: none.

use crate::abi::{arg64, ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_sys::printf::{sprintf_guest_format, Arg};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const APP_MODULE_UPDATE: u32 = 0x0023_1cb0;
const APP_MODULE_CTOR: u32 = 0x0023_1cd0;
const APP_MODULE_RENDER_FADE: u32 = 0x0023_1d60;
const APP_MODULE_TRY_EXIT_WHEN_LOADED: u32 = 0x0023_1c70;
const GAME_LOAD_SCREEN_LOAD_PICTURES: u32 = 0x0023_3048;
const SSX_APP_INITLOAD: u32 = 0x0022_82d0;

const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;

const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const MEM_FREE: u32 = 0x0031_7e98;
const BIG_FILE_CTOR: u32 = 0x0031_68b0;
const BIG_FILE_CLOSE: u32 = 0x0031_68e8;
const FILE_LOAD_PACKZ: u32 = 0x003e_2190;
const PLAYER_CHAR_ID: u32 = 0x0014_7488;
const EVENT_LEVEL: u32 = 0x0014_4be0;

const UI_ENGINE_CTOR: u32 = 0x0039_7b08;
const UI_ENGINE_LOAD_FILE: u32 = 0x0039_7c40;
const UI_ENGINE_RENDER: u32 = 0x0039_7df8;
const UI_ENGINE_UPDATE: u32 = 0x0039_8038;
const UI_STATE_CTOR: u32 = 0x0039_e2a0;
const UI_STATE_MGR_SWITCH_STATE: u32 = 0x0039_f400;

// --- Guest data, constants and layouts. --------------------------------------------------------

/// `gp`-relative pointers and flag words (`D_004A289C`, `D_004A28A8`, `D_004A19D8`, `D_004A19DC`).
const GP_GRAPHICS_MAN: i32 = -0x854;
const GP_APP: i32 = -0x848;
const GP_LODGE_FLAG: i32 = -0x1718;
const GP_CONQUER_FLAG: i32 = -0x1714;

/// `D_0053_5BC8`: the race setup block; `+0x48` is the mode and `+0x49` the path flag.
const GAME_SETUP_BLOCK: u32 = 0x0053_5bc8;
const SETUP_MODE: u32 = 0x48;
const SETUP_PATH: u32 = 0x49;

/// `PS2GraphicsMan` v-table pointer and the slots used by the load screen render.
const GRAPHICS_VTABLE: u32 = 0x10d8;
const SLOT_TRY_ACQUIRE_FRAME: u32 = 0x88; // slot 17
const SLOT_END_FRAME: u32 = 0xa0; // slot 20
const SLOT_RESET_TEXTURE_SLOTS: u32 = 0x160; // slot 44

/// `cGameLoadScreen` / `StartScreen` fields and the start-screen v-table.
const SCREEN_ENGINE: u32 = 0x0c;
const START_SCREEN_MODE: u32 = 0x18;
const START_SCREEN_VTABLE: u32 = 0x0047_d7d0;

/// `UIEngine` fields touched by the load screen setup.
const ENGINE_F8: u32 = 0x08;
const ENGINE_NODE: u32 = 0x0c;
const ENGINE_F10: u32 = 0x10;

/// Input node (`sNode`) fields.
const NODE_BYTE4: u32 = 0x04;
const NODE_VTABLE: u32 = 0x08;
const NODE_F0C: u32 = 0x0c;
const NODE_F10: u32 = 0x10;
const NODE_F14: u32 = 0x14;
const NODE_F18: u32 = 0x18;
const NODE_VTABLE_VALUE: u32 = 0x0046_d1d0;

/// `world` (app singleton) font/locale fields copied into the UI engine.
const WORLD_F88: u32 = 0x88;
const WORLD_F8C: u32 = 0x8c;

/// Allocator tags and file/string constants.
const TAG_ENGINE: u32 = 0x0047_b698;
const TAG_NODE: u32 = 0x0047_b9f0;
const TAG_LODGE_STATE: u32 = 0x0047_bd38;
const TAG_CONQUER_STATE: u32 = 0x0047_bd50;
const TAG_PICTURE_STATE: u32 = 0x0047_bd68;
const UI_LOAD_FILE_NAME: u32 = 0x0047_bd28;
const ALLOC_FLAGS: u64 = 0x100;

/// Load states' v-tables.
const LODGE_STATE_VTABLE: u32 = 0x0047_c878;
const CONQUER_STATE_VTABLE: u32 = 0x0047_c7a8;
const PICTURE_STATE_VTABLE: u32 = 0x0047_c948;
const STATE_SELF: u32 = 0x48;

/// `D_00535C11`: the race-setup byte (2 is the two-player screen).
const SETUP_PLAYERS: u32 = 0x0053_5c11;
/// `gp - 0x5b4` (`D_004A2B3C`): the string both picture names carry.
const GP_PICTURE_SUFFIX: i32 = -0x5b4;
/// The character picture names (`D_00442928`) and course picture names (`D_00442950`), the
/// big-file names and name formats, and the texture-set names.
const CHAR_PICTURE_NAMES: u32 = 0x0044_2928;
const COURSE_PICTURE_NAMES: u32 = 0x0044_2950;
const CHAR_BIG_FILE: u32 = 0x0047_bd78;
const CHAR_NAME_FORMAT: u32 = 0x0047_bd90;
const CHAR_TEXTURE_SET: u32 = 0x0047_bda0;
const COURSE_BIG_FILE: u32 = 0x0047_bdb0;
const COURSE_NAME_FORMAT: u32 = 0x004a_2c30;
const COURSE_TEXTURE_SET: u32 = 0x0047_bdc8;
/// The load-picture frame: `0x70` name bytes, then the `cBigFile`; frame size `0x110`.
const PICTURE_NAME_BYTES: usize = 0x70;
const PICTURE_BIG_FILE: u32 = 0x70;
const PICTURE_FRAME: u32 = 0x110;
/// The graphics manager's texture-load slot (`vt+0x170`/`vt+0x174`) and the `FILE_loadpackz`
/// flags.
const SLOT_LOAD_TEXTURE: u32 = 0x170;
const PACK_FLAGS: u64 = 0x0300_0100;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn gp_at(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
}

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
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

/// Read a gcc 2.9x v-table slot `slot` of `obj`'s v-table (`vtable_field`): `lh` delta then `lw`
/// function pointer. Returns the adjusted `this = sx(obj + delta)` and the function pointer.
fn vslot(c: &mut Cpu, obj: u32, vtable_field: u32, slot: u32) -> (u64, u32) {
    let vt = rd32(c, obj.wrapping_add(vtable_field));
    let at = vt.wrapping_add(slot);
    let delta = c.lh(at) as u32;
    let func = rd32(c, at.wrapping_add(4));
    (sx(obj.wrapping_add(delta)), func)
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored when `f` completes
/// normally and left lowered when it unwinds (the old prologue/epilogue).
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

// --- cGameLoadScreen_Render (0x00233390). ------------------------------------------------------

/// `int cGameLoadScreen_Render(cGameLoadScreen* self)` (0x00233390): when the graphics manager
/// can acquire a frame, run `AppModule_RenderFade(self)`, hide/render the UI engine (`self+0xc`)
/// when the fade says so, end the frame and return 1; otherwise return 0.
pub fn c_game_load_screen_render(c: &mut Cpu, this_full: u64) -> R<u64> {
    let gfx = rd32(c, gp_at(c, GP_GRAPHICS_MAN));
    let (try_this, try_fn) = vslot(c, gfx, GRAPHICS_VTABLE, SLOT_TRY_ACQUIRE_FRAME);
    let acquired = call_full(c, try_fn, [try_this, 0, 0, 0, 0, 0, 0, 0])?;
    if acquired == 0 {
        return Ok(0);
    }
    let fade = call_full(c, APP_MODULE_RENDER_FADE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    if fade == 0 {
        let engine = c.lw((this_full as u32).wrapping_add(SCREEN_ENGINE));
        call_full(c, UI_ENGINE_RENDER, [engine, 0, 0, 0, 0, 0, 0, 0])?;
    }
    let gfx = rd32(c, gp_at(c, GP_GRAPHICS_MAN));
    let (end_this, end_fn) = vslot(c, gfx, GRAPHICS_VTABLE, SLOT_END_FRAME);
    call_full(c, end_fn, [end_this, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(1)
}

// --- cGameLoadScreen_Update (0x00233408). ------------------------------------------------------

/// `void cGameLoadScreen_Update(cGameLoadScreen* self)` (0x00233408): update the screen's UI
/// engine (`self+0xc`), then the app module.
pub fn c_game_load_screen_update(c: &mut Cpu, this_full: u64) -> R<()> {
    let engine = c.lw((this_full as u32).wrapping_add(SCREEN_ENGINE));
    call_full(c, UI_ENGINE_UPDATE, [engine, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, APP_MODULE_UPDATE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- StartScreen_ctor (0x00232ae0). ------------------------------------------------------------

/// `StartScreen* StartScreen_ctor(StartScreen* self, int arg)` (0x00232ae0): run the app-module
/// constructor, then store the screen v-table, the caller's 32-bit argument at `+0x18`, and zero
/// `+0xc`; returns the whole incoming `self`.
pub fn start_screen_ctor(c: &mut Cpu, this_full: u64, arg_full: u64) -> R<u64> {
    call_full(c, APP_MODULE_CTOR, [this_full, arg_full, 0, 0, 0, 0, 0, 0])?;
    let this = this_full as u32;
    c.sw(this.wrapping_add(START_SCREEN_MODE), arg_full);
    c.sw(this, sx(START_SCREEN_VTABLE));
    c.sw(this.wrapping_add(SCREEN_ENGINE), 0);
    Ok(this_full)
}

// --- cGameLoadScreen_Load (0x00232e20). --------------------------------------------------------

/// `void cGameLoadScreen_Load(cGameLoadScreen* self)` (0x00232e20): reset the graphics manager's
/// texture slots, allocate and initialise the UI engine from `"data/ui/gl"`, attach the world's
/// font/locale pointers and a fresh input node, allocate and push the first load state (lodge,
/// conquer or picture, chosen by the lodge flag and race setup mode/path), and call
/// `cGameLoadScreen_LoadPictures(self, 0)` for the picture state.
pub fn c_game_load_screen_load(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;

    let gfx = rd32(c, gp_at(c, GP_GRAPHICS_MAN));
    let (reset_this, reset_fn) = vslot(c, gfx, GRAPHICS_VTABLE, SLOT_RESET_TEXTURE_SLOTS);
    call_full(c, reset_fn, [reset_this, 0x100, 0, 0, 0, 0, 0, 0])?;

    let be = call_full(c, BE_GET_INSTANCE, [0; 8])?;
    call_full(c, BE_GET_INTERFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;

    let ui_alloc = call_full(
        c,
        MEM_ALLOC_NAMED,
        [0x70, sx(TAG_ENGINE), ALLOC_FLAGS, 0, 0, 0, 0, 0],
    )?;
    let ui = call_full(c, UI_ENGINE_CTOR, [ui_alloc, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(this.wrapping_add(SCREEN_ENGINE), ui);
    call_full(
        c,
        UI_ENGINE_LOAD_FILE,
        [ui, sx(UI_LOAD_FILE_NAME), 0, 0, 0, 0, 0, 0],
    )?;

    let world = rd32(c, gp_at(c, GP_APP));
    let ui8 = rd32(c, this.wrapping_add(SCREEN_ENGINE));
    let w88 = rd32(c, world.wrapping_add(WORLD_F88));
    c.sw(ui8.wrapping_add(ENGINE_F8), w88 as u64);
    let w8c = rd32(c, world.wrapping_add(WORLD_F8C));
    let ui10 = rd32(c, this.wrapping_add(SCREEN_ENGINE));
    c.sw(ui10.wrapping_add(ENGINE_F10), w8c as u64);

    let node = call_full(
        c,
        MEM_ALLOC_NAMED,
        [0x1c, sx(TAG_NODE), ALLOC_FLAGS, 0, 0, 0, 0, 0],
    )?;
    let node32 = node as u32;
    let ui_node = rd32(c, this.wrapping_add(SCREEN_ENGINE));
    c.sb(node32.wrapping_add(NODE_BYTE4), 0);
    c.sw(node32.wrapping_add(NODE_VTABLE), sx(NODE_VTABLE_VALUE));
    c.sw(node32.wrapping_add(NODE_F18), 0);
    c.sw(node32.wrapping_add(NODE_F0C), 0);
    c.sw(node32.wrapping_add(NODE_F10), 0);
    c.sw(node32.wrapping_add(NODE_F14), 0);
    let lodge_flag = c.lw(gp_at(c, GP_LODGE_FLAG));
    c.sw(ui_node.wrapping_add(ENGINE_NODE), node);

    enum LoadState {
        Lodge,
        Conquer,
        Picture,
    }
    let state = if lodge_flag != 0 {
        LoadState::Lodge
    } else {
        let path = c.lb(GAME_SETUP_BLOCK.wrapping_add(SETUP_PATH));
        if path != 0 {
            LoadState::Picture
        } else {
            let mode = c.lb(GAME_SETUP_BLOCK.wrapping_add(SETUP_MODE));
            if mode == 5 || mode == 6 {
                LoadState::Lodge
            } else {
                let flag = (0u64 < (mode ^ 6)) as u64;
                if flag != 0 {
                    LoadState::Conquer
                } else {
                    LoadState::Picture
                }
            }
        }
    };

    let item_full = match state {
        LoadState::Lodge => {
            let item = call_full(
                c,
                MEM_ALLOC_NAMED,
                [0x48, sx(TAG_LODGE_STATE), 0, 0, 0, 0, 0, 0],
            )?;
            let engine_arg = c.lw(this.wrapping_add(SCREEN_ENGINE));
            call_full(c, UI_STATE_CTOR, [item, engine_arg, 0, 0, 0, 0, 0, 0])?;
            c.sw(gp_at(c, GP_LODGE_FLAG), 0);
            c.sw(
                (item as u32).wrapping_add(NODE_VTABLE),
                sx(LODGE_STATE_VTABLE),
            );
            item
        }
        LoadState::Conquer => {
            let item = call_full(
                c,
                MEM_ALLOC_NAMED,
                [0x48, sx(TAG_CONQUER_STATE), 0, 0, 0, 0, 0, 0],
            )?;
            let engine_arg = c.lw(this.wrapping_add(SCREEN_ENGINE));
            call_full(c, UI_STATE_CTOR, [item, engine_arg, 0, 0, 0, 0, 0, 0])?;
            c.sw(gp_at(c, GP_CONQUER_FLAG), 0);
            c.sw(
                (item as u32).wrapping_add(NODE_VTABLE),
                sx(CONQUER_STATE_VTABLE),
            );
            item
        }
        LoadState::Picture => {
            let item = call_full(
                c,
                MEM_ALLOC_NAMED,
                [0x4c, sx(TAG_PICTURE_STATE), 0, 0, 0, 0, 0, 0],
            )?;
            let item32 = item as u32;
            let engine_arg = c.lw(this.wrapping_add(SCREEN_ENGINE));
            call_full(c, UI_STATE_CTOR, [item, engine_arg, 0, 0, 0, 0, 0, 0])?;
            c.sw(item32.wrapping_add(STATE_SELF), 0);
            c.sw(item32.wrapping_add(NODE_VTABLE), sx(PICTURE_STATE_VTABLE));
            c.sw(item32.wrapping_add(STATE_SELF), this_full);
            call_full(
                c,
                GAME_LOAD_SCREEN_LOAD_PICTURES,
                [this_full, 0, 0, 0, 0, 0, 0, 0],
            )?;
            item
        }
    };

    let engine = rd32(c, this.wrapping_add(SCREEN_ENGINE));
    let stack = sx(engine.wrapping_add(0x18));
    call_full(
        c,
        UI_STATE_MGR_SWITCH_STATE,
        [stack, item_full, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- cGameLoadScreen_LoadPictures (0x00233048). ------------------------------------------------

/// Format `format` with `args` into the picture-name buffer at `name` (NUL-terminated). A name
/// that does not fit the old `0x70`-byte buffer would run into the `cBigFile` object: halt.
fn write_picture_name(c: &mut Cpu, name: u32, format: u32, args: &[Arg]) {
    let text = sprintf_guest_format(c, format, args);
    if text.len() + 1 > PICTURE_NAME_BYTES {
        let pc = c.pc;
        c.fatal(
            pc,
            "load screen: a picture file name overran its 0x70-byte buffer",
        );
        return;
    }
    for (i, b) in text.iter().enumerate() {
        c.bus.write8(name.wrapping_add(i as u32), *b);
    }
    c.bus.write8(name.wrapping_add(text.len() as u32), 0);
}

/// Load one picture: `FILE_loadpackz(name, 0x3000100)`, the graphics manager's texture-load
/// slot on the file's data (`data + *(data+0x14)`, read even for a null `data`) and the texture
/// set name, store the texture handle in `slot` and free the file.
fn load_picture_texture(c: &mut Cpu, name: u32, texture_set: u32, slot: u32) -> R<()> {
    let data = call_full(c, FILE_LOAD_PACKZ, [sx(name), PACK_FLAGS, 0, 0, 0, 0, 0, 0])?;
    let gfx = rd32(c, gp_at(c, GP_GRAPHICS_MAN));
    let header = c.lw((data as u32).wrapping_add(0x14));
    let (load_this, load_fn) = vslot(c, gfx, GRAPHICS_VTABLE, SLOT_LOAD_TEXTURE);
    let texture = call_full(
        c,
        load_fn,
        [
            load_this,
            sx((data as u32).wrapping_add(header as u32)),
            sx(texture_set),
            0,
            1,
            u64::MAX,
            0,
            0,
        ],
    )?;
    c.sw(slot, texture);
    if data != 0 {
        call_full(c, MEM_FREE, [data, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

/// `void cGameLoadScreen_LoadPictures(cGameLoadScreen* self)` (0x00233048): load the character
/// pictures of both players (`charpic.big`, slots `self+0x10`/`+0x14`) when the setup byte is 2,
/// otherwise the picture of the current course (`courspic.big`, slot `self+0x10`, the event level
/// clamped to 0 from 17 up).
pub fn c_game_load_screen_load_pictures(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    with_stack(c, PICTURE_FRAME, |c, frame| {
        let name = frame;
        let big_file = frame.wrapping_add(PICTURE_BIG_FILE);
        let be = call_full(c, BE_GET_INSTANCE, [0; 8])?;
        let players = call_full(c, BE_GET_INTERFACE, [be, 1, 0, 0, 0, 0, 0, 0])?;
        let be = call_full(c, BE_GET_INSTANCE, [0; 8])?;
        let front_end = call_full(c, BE_GET_INTERFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
        if c.lb(SETUP_PLAYERS) as i64 == 2 {
            call_full(
                c,
                BIG_FILE_CTOR,
                [sx(big_file), sx(CHAR_BIG_FILE), 0x100, 0, 0, 0, 0, 0],
            )?;
            for i in 0..2u32 {
                let id = call_full(
                    c,
                    PLAYER_CHAR_ID,
                    [players, (i > 0) as u64, 0, 0, 0, 0, 0, 0],
                )?;
                let picture =
                    c.lw(CHAR_PICTURE_NAMES.wrapping_add((id as u32).wrapping_shl(2))) as u32;
                let suffix = c.lw(gp_at(c, GP_PICTURE_SUFFIX)) as u32;
                write_picture_name(
                    c,
                    name,
                    CHAR_NAME_FORMAT,
                    &[Arg::GuestStr(picture), Arg::GuestStr(suffix)],
                );
                load_picture_texture(c, name, CHAR_TEXTURE_SET, this.wrapping_add(0x10 + 4 * i))?;
            }
            call_full(c, BIG_FILE_CLOSE, [sx(big_file), 2, 0, 0, 0, 0, 0, 0])?;
            return Ok(());
        }
        call_full(
            c,
            BIG_FILE_CTOR,
            [sx(big_file), sx(COURSE_BIG_FILE), 0x100, 0, 0, 0, 0, 0],
        )?;
        let level = call_full(c, EVENT_LEVEL, [front_end, 0, 0, 0, 0, 0, 0, 0])?;
        let mut level = level as u8 as i8 as i32;
        if level >= 17 {
            level = 0;
        }
        let picture =
            c.lw(COURSE_PICTURE_NAMES.wrapping_add((level as u32).wrapping_shl(2))) as u32;
        write_picture_name(c, name, COURSE_NAME_FORMAT, &[Arg::GuestStr(picture)]);
        load_picture_texture(c, name, COURSE_TEXTURE_SET, this.wrapping_add(0x10))?;
        call_full(c, BIG_FILE_CLOSE, [sx(big_file), 2, 0, 0, 0, 0, 0, 0])?;
        Ok(())
    })
}

// --- cGameLoadScreen_TryExit (0x002332c8). -----------------------------------------------------

/// `bool cGameLoadScreen_TryExit(cGameLoadScreen* self)` (0x002332c8): true when
/// `AppModule_TryExitWhenLoaded(self)` returns a nonzero 64-bit value.
pub fn c_game_load_screen_try_exit(c: &mut Cpu, this_full: u64) -> R<u64> {
    let v = call_full(
        c,
        APP_MODULE_TRY_EXIT_WHEN_LOADED,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok((0u64 < v) as u64)
}

// --- InitLoadScreen_Enter (0x00232568). --------------------------------------------------------

/// `void InitLoadScreen_Enter(void)` (0x00232568): start the boot load through
/// `cSSXApp_initload` on the app singleton (`gp - 0x848`).
pub fn init_load_screen_enter(c: &mut Cpu) -> R<()> {
    let app = c.lw(gp_at(c, GP_APP));
    call_full(c, SSX_APP_INITLOAD, [app, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- cPreGameLoadScreen_Load / cPreFELoadScreen_Load (0x00232710 / 0x00232718). ---------------

/// `void cPreGameLoadScreen_Load(void)` (0x00232710): empty leaf.
pub fn c_pre_game_load_screen_load(_c: &mut Cpu) {}

/// `void cPreFELoadScreen_Load(void)` (0x00232718): empty leaf.
pub fn c_pre_fe_load_screen_load(_c: &mut Cpu) {}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_c_game_load_screen_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_load_screen_render(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_c_game_load_screen_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_load_screen_update(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_start_screen_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = start_screen_ctor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_c_game_load_screen_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_load_screen_load(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_c_game_load_screen_load_pictures(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_load_screen_load_pictures(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_c_game_load_screen_try_exit(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_load_screen_try_exit(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_init_load_screen_enter(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = init_load_screen_enter(c);
    done_void(c, ra, r);
}

fn a_c_pre_game_load_screen_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    c_pre_game_load_screen_load(c);
    done_void(c, ra, Ok(()));
}

fn a_c_pre_fe_load_screen_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    c_pre_fe_load_screen_load(c);
    done_void(c, ra, Ok(()));
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0023_3390,
        a_c_game_load_screen_render,
        "cGameLoadScreen_Render",
    ),
    (
        0x0023_3408,
        a_c_game_load_screen_update,
        "cGameLoadScreen_Update",
    ),
    (0x0023_2ae0, a_start_screen_ctor, "StartScreen_ctor"),
    (
        0x0023_2e20,
        a_c_game_load_screen_load,
        "cGameLoadScreen_Load",
    ),
    (
        0x0023_3048,
        a_c_game_load_screen_load_pictures,
        "cGameLoadScreen_LoadPictures",
    ),
    (
        0x0023_32c8,
        a_c_game_load_screen_try_exit,
        "cGameLoadScreen_TryExit",
    ),
    (
        0x0023_2568,
        a_init_load_screen_enter,
        "InitLoadScreen_Enter",
    ),
    (
        0x0023_2710,
        a_c_pre_game_load_screen_load,
        "cPreGameLoadScreen_Load",
    ),
    (
        0x0023_2718,
        a_c_pre_fe_load_screen_load,
        "cPreFELoadScreen_Load",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, GP, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row
    /// `loadscreens_prestart_2`).
    const GATE: u32 = DATA + 0x3590;
    const MAGIC: u32 = 0x5e24_002a;

    /// Private fixture range: DATA + 0x114_0000 .. DATA + 0x118_0000.
    const F: u32 = DATA + 0x114_0000;
    const RESULT: u32 = F;
    const FINAL_PC: u32 = F + 0x0100;
    const VANS: u32 = F + 0x1000;
    const JOURNAL: u32 = F + 0x2000;

    // Script cells (count at +0, up to 16 u64 answers at +8..).
    const C_ALLOC: u32 = F + 0x3000;
    const C_GET_BE: u32 = F + 0x3100;
    const C_GET_IFACE: u32 = F + 0x3200;
    const C_UI_CTOR: u32 = F + 0x3300;
    const C_LOAD_FILE: u32 = F + 0x3400;
    const C_STATE_CTOR: u32 = F + 0x3500;
    const C_PUSH: u32 = F + 0x3600;
    const C_LOAD_PICTURES: u32 = F + 0x3700;
    const C_FADE: u32 = F + 0x3800;
    const C_APP_CTOR: u32 = F + 0x3900;
    const C_TRY_EXIT: u32 = F + 0x3a00;

    // Journal offsets (u64 words).
    const J_UI_UPDATE: u32 = 0x00;
    const J_APP_UPDATE: u32 = 0x08;
    const J_RENDER_FADE: u32 = 0x10;
    const J_UI_RENDER: u32 = 0x18;
    const J_APP_CTOR: u32 = 0x20;
    const J_TRY_EXIT: u32 = 0x30;
    const J_INITLOAD: u32 = 0x38;
    const J_GET_IFACE: u32 = 0x40;
    const J_UI_CTOR: u32 = 0x50;
    const J_LOAD_FILE: u32 = 0x58;
    const J_STATE_CTOR: u32 = 0x68;
    const J_PUSH: u32 = 0x78;
    const J_LOAD_PICTURES: u32 = 0x88;

    // Fixture objects.
    const APP: u32 = F + 0x10000;
    const GFX: u32 = F + 0x11000;
    const SELF: u32 = F + 0x12000;
    const VT: u32 = F + 0x13000;
    const WORLD: u32 = F + 0x14000;
    const UI_OBJ: u32 = F + 0x15000;
    const UI_ALLOC: u32 = F + 0x16000;
    const NODE_ALLOC: u32 = F + 0x17000;
    const STATE_ALLOC: u32 = F + 0x18000;
    const BE_OBJ: u32 = F + 0x19000;
    const IFACE_OBJ: u32 = F + 0x1a000;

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

    fn vslot(c: &mut Cpu, vt: u32, slot: u32, delta: i16, id: u32) {
        put16(c, vt + slot, delta as u16);
        put32(c, vt + slot + 4, fakes::FAKE + 0x10 * id);
    }

    fn vans(c: &mut Cpu, id: u32, value: u64) {
        put64(c, VANS + 8 * id, value);
    }

    fn script(c: &mut Cpu, cell: u32, answers: &[u64]) {
        put32(c, cell, 0);
        for i in 0..16u32 {
            put64(c, cell + 8 + 8 * i, 0);
        }
        for (i, v) in answers.iter().enumerate() {
            put64(c, cell + 8 + 8 * i as u32, *v);
        }
    }

    fn scripted(c: &mut Cpu, cell: u32) -> u64 {
        let n = c.bus.read32(cell);
        let v = c.bus.read64(cell + 8 + 8 * n);
        c.bus.write32(cell, n.wrapping_add(1));
        v
    }

    fn journal1(c: &mut Cpu, off: u32, a: u64) {
        put64(c, JOURNAL + off, a);
    }

    fn journal2(c: &mut Cpu, off: u32, a: u64, b: u64) {
        put64(c, JOURNAL + off, a);
        put64(c, JOURNAL + off + 8, b);
    }

    /// The synthetic virtual-call miss hook: log the call and answer from the fixture's VANS
    /// table keyed by `(target - FAKE) / 0x10`.
    fn fixture_miss(c: &mut Cpu, target: u32) {
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, target, ra);
        if (fakes::FAKE..fakes::FAKE + 0x200).contains(&target) {
            let id = (target - fakes::FAKE) / 0x10;
            let v = c.bus.read64(VANS + 8 * id);
            c.g[V0][0] = v;
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[GP][0] = GAME_GP as u64;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        put32(c, FINAL_PC, 0);
        put32(c, GATE, MAGIC);
        for i in 0..32u32 {
            put64(c, VANS + 8 * i, 0);
        }
        for i in 0..64u32 {
            put64(c, JOURNAL + 8 * i, 0);
        }
        c.hooks.miss = fixture_miss;
        arm();
        r
    }

    // --- Gated fake callees. ------------------------------------------------------------------

    macro_rules! fake_callee {
        ($name:ident, $target:expr, $shard:ident, $generated:ident, |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), ssx3_ee::$shard::$generated);
                }
                let ra = $c.g[RA][0] as u32;
                fakes::fake($c, $target, ra);
                $body
            }
        };
    }

    fake_callee!(
        fake_ui_engine_update,
        UI_ENGINE_UPDATE,
        s13,
        f_00398038__generated,
        |c| {
            journal1(c, J_UI_UPDATE, c.g[A0][0]);
            c.g[V0][0] = 0;
        }
    );
    fake_callee!(
        fake_app_module_update,
        APP_MODULE_UPDATE,
        s06,
        f_00231cb0__generated,
        |c| {
            journal1(c, J_APP_UPDATE, c.g[A0][0]);
            c.g[V0][0] = 0;
        }
    );
    fake_callee!(
        fake_app_module_render_fade,
        APP_MODULE_RENDER_FADE,
        s06,
        f_00231d60__generated,
        |c| {
            journal1(c, J_RENDER_FADE, c.g[A0][0]);
            c.g[V0][0] = scripted(c, C_FADE);
        }
    );
    fake_callee!(
        fake_ui_engine_render,
        UI_ENGINE_RENDER,
        s13,
        f_00397df8__generated,
        |c| {
            journal1(c, J_UI_RENDER, c.g[A0][0]);
            c.g[V0][0] = 0;
        }
    );
    fake_callee!(
        fake_app_module_ctor,
        APP_MODULE_CTOR,
        s06,
        f_00231cd0__generated,
        |c| {
            journal2(c, J_APP_CTOR, c.g[A0][0], c.g[A1][0]);
            c.g[V0][0] = scripted(c, C_APP_CTOR);
        }
    );
    fake_callee!(
        fake_app_module_try_exit_when_loaded,
        APP_MODULE_TRY_EXIT_WHEN_LOADED,
        s06,
        f_00231c70__generated,
        |c| {
            journal1(c, J_TRY_EXIT, c.g[A0][0]);
            c.g[V0][0] = scripted(c, C_TRY_EXIT);
        }
    );
    fake_callee!(
        fake_ssx_app_initload,
        SSX_APP_INITLOAD,
        s05,
        f_002282d0__generated,
        |c| {
            journal1(c, J_INITLOAD, c.g[A0][0]);
            c.g[V0][0] = 0;
        }
    );
    fake_callee!(
        fake_mem_alloc_named,
        MEM_ALLOC_NAMED,
        s10,
        f_00317d70__generated,
        |c| {
            c.g[V0][0] = scripted(c, C_ALLOC);
        }
    );
    fake_callee!(
        fake_be_get_instance,
        BE_GET_INSTANCE,
        s01,
        f_0014dc80__generated,
        |c| {
            c.g[V0][0] = scripted(c, C_GET_BE);
        }
    );
    fake_callee!(
        fake_be_get_interface,
        BE_GET_INTERFACE,
        s01,
        f_0014dd58__generated,
        |c| {
            journal2(c, J_GET_IFACE, c.g[A0][0], c.g[A1][0]);
            c.g[V0][0] = scripted(c, C_GET_IFACE);
        }
    );
    fake_callee!(
        fake_ui_engine_ctor,
        UI_ENGINE_CTOR,
        s13,
        f_00397b08__generated,
        |c| {
            journal1(c, J_UI_CTOR, c.g[A0][0]);
            c.g[V0][0] = scripted(c, C_UI_CTOR);
        }
    );
    fake_callee!(
        fake_ui_engine_load_file,
        UI_ENGINE_LOAD_FILE,
        s13,
        f_00397c40__generated,
        |c| {
            journal2(c, J_LOAD_FILE, c.g[A0][0], c.g[A1][0]);
            c.g[V0][0] = scripted(c, C_LOAD_FILE);
        }
    );
    fake_callee!(
        fake_ui_state_ctor,
        UI_STATE_CTOR,
        s13,
        f_0039e2a0__generated,
        |c| {
            journal2(c, J_STATE_CTOR, c.g[A0][0], c.g[A1][0]);
            c.g[V0][0] = scripted(c, C_STATE_CTOR);
        }
    );
    fake_callee!(
        fake_ui_state_mgr_push,
        UI_STATE_MGR_SWITCH_STATE,
        s13,
        f_0039f400__generated,
        |c| {
            journal2(c, J_PUSH, c.g[A0][0], c.g[A1][0]);
            c.g[V0][0] = scripted(c, C_PUSH);
        }
    );
    fake_callee!(
        fake_game_load_screen_load_pictures,
        GAME_LOAD_SCREEN_LOAD_PICTURES,
        s06,
        f_00233048__generated,
        |c| {
            journal2(c, J_LOAD_PICTURES, c.g[A0][0], c.g[A1][0]);
            c.g[V0][0] = scripted(c, C_LOAD_PICTURES);
        }
    );

    fn arm() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00398038),
                fake_ui_engine_update,
                prev_cell(fake_ui_engine_update),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00231CB0),
                fake_app_module_update,
                prev_cell(fake_app_module_update),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00231D60),
                fake_app_module_render_fade,
                prev_cell(fake_app_module_render_fade),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00397DF8),
                fake_ui_engine_render,
                prev_cell(fake_ui_engine_render),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00231CD0),
                fake_app_module_ctor,
                prev_cell(fake_app_module_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00231C70),
                fake_app_module_try_exit_when_loaded,
                prev_cell(fake_app_module_try_exit_when_loaded),
            );
            hook(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_002282D0),
                fake_ssx_app_initload,
                prev_cell(fake_ssx_app_initload),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
                fake_mem_alloc_named,
                prev_cell(fake_mem_alloc_named),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DC80),
                fake_be_get_instance,
                prev_cell(fake_be_get_instance),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DD58),
                fake_be_get_interface,
                prev_cell(fake_be_get_interface),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00397B08),
                fake_ui_engine_ctor,
                prev_cell(fake_ui_engine_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00397C40),
                fake_ui_engine_load_file,
                prev_cell(fake_ui_engine_load_file),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039E2A0),
                fake_ui_state_ctor,
                prev_cell(fake_ui_state_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039F400),
                fake_ui_state_mgr_push,
                prev_cell(fake_ui_state_mgr_push),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00233048),
                fake_game_load_screen_load_pictures,
                prev_cell(fake_game_load_screen_load_pictures),
            );
        });
    }

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                put64(c, RESULT, v);
                put32(c, FINAL_PC, c.pc);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                put64(c, RESULT, v);
                put32(c, FINAL_PC, c.pc);
            }
        };
    }

    macro_rules! pair_u64 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                put64(c, RESULT, v);
                put32(c, FINAL_PC, c.pc);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                put64(c, RESULT, v);
                put32(c, FINAL_PC, c.pc);
            }
        };
    }

    // --- cGameLoadScreen_Render (0x00233390). -------------------------------------------------
    // Branches: TryAcquireFrame returns 0 (early return 0) vs nonzero (including a high-word-only
    // nonzero); AppModule_RenderFade returns 0 (calls UIEngine_Render with lw(self+0xc)) vs
    // nonzero (high-word-only too, skips); EndFrame on every active path. Both v-table deltas
    // vary sign. Not reached: an unwinding callee (the boundary fake never unwinds).

    fn setup_render(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0023_3390);
        put32(c, GAME_GP.wrapping_sub(0x854), GFX);
        put32(c, GFX + GRAPHICS_VTABLE, VT);
        let d0 = match (seed / 2) % 5 {
            0 => 0i16,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            _ => i16::MIN,
        };
        let d1 = match (seed / 3) % 5 {
            0 => 0i16,
            1 => 8,
            2 => -8,
            3 => 0x4004,
            _ => i16::MIN,
        };
        vslot(c, VT, SLOT_TRY_ACQUIRE_FRAME, d0, 0);
        vslot(c, VT, SLOT_END_FRAME, d1, 1);
        let hidden = seed % 4 == 0;
        let acquired = if hidden {
            0u64
        } else {
            match (seed / 4) % 3 {
                0 => 1,
                1 => 0x0000_0001_0000_0000,
                _ => 0xffff_ffff_0000_0000,
            }
        };
        vans(c, 0, acquired);
        vans(c, 1, 0x1234);
        let fade = match (seed / 2) % 4 {
            0 => 0u64,
            1 => 1,
            2 => 0x0000_0001_0000_0000,
            _ => 0x8000_0000_0000_0000,
        };
        script(c, C_FADE, &[fade]);
        fill(c, &mut r, SELF, 0x20 / 4);
        put32(c, SELF + SCREEN_ENGINE, 0x8000_0100);
        c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
    }

    pair_u64!(
        old_render,
        new_render,
        ssx3_ee::s06::f_00233390__generated,
        a_c_game_load_screen_render
    );

    #[test]
    fn c_game_load_screen_render_boundary() {
        fakes::boundary(old_render, new_render, 160, &|c, seed| {
            setup_render(c, seed)
        });
    }

    // --- cGameLoadScreen_Update (0x00233408). -------------------------------------------------
    // Straight line, no data-dependent branches: UIEngine_Update(lw(self+0xc)) then
    // AppModule_Update(whole self). The engine value has the sign bit set in some seeds, and the
    // incoming self has noncanonical high bits, both journalled. Not reached: unwinding callees.

    fn setup_update(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0023_3408);
        fill(c, &mut r, SELF, 0x20 / 4);
        let engine = match seed % 4 {
            0 => 0u32,
            1 => 0x8000_0100,
            2 => F + 0x15000,
            _ => 0xffff_ffff,
        };
        put32(c, SELF + SCREEN_ENGINE, engine);
        c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
    }

    pair_void!(
        old_update,
        new_update,
        ssx3_ee::s06::f_00233408__generated,
        a_c_game_load_screen_update
    );

    #[test]
    fn c_game_load_screen_update_boundary() {
        fakes::boundary(old_update, new_update, 64, &|c, seed| setup_update(c, seed));
    }

    // --- StartScreen_ctor (0x00232ae0). -------------------------------------------------------
    // Straight line: AppModule_ctor receives whole self and whole arg; then self+0x18 gets the
    // arg's low word, self+0 gets the start-screen v-table, self+0xc is zeroed, and whole self is
    // returned. Noncanonical high words on both incoming arguments and a filled object catch
    // every store width and the return lane. Not reached: unwinding callee.

    fn setup_ctor(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0023_2ae0);
        script(c, C_APP_CTOR, &[0]);
        fill(c, &mut r, SELF, 0x20 / 4);
        let arg_lo = r.next_u32();
        let arg_hi = high_bits(&mut r, seed + 1);
        c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
        c.g[A1][0] = ptr_hi(arg_lo, arg_hi);
    }

    pair_u64!(
        old_ctor,
        new_ctor,
        ssx3_ee::s06::f_00232ae0__generated,
        a_start_screen_ctor
    );

    #[test]
    fn start_screen_ctor_boundary() {
        fakes::boundary(old_ctor, new_ctor, 80, &|c, seed| setup_ctor(c, seed));
    }

    // --- cGameLoadScreen_Load (0x00232e20). ---------------------------------------------------
    // Branches: lodge flag nonzero (lodge state, clears gp-0x1718); lodge flag zero with path
    // flag set (other -> picture state, calls LoadPictures(self,0)); path clear with mode 5 or 6
    // (lodge state); path clear with other modes 0, 3 and 0xff (other -> conquer state, clears
    // gp-0x1714). All three states run the full alloc/ctor/v-table/push sequence; the picture
    // branch additionally sets state+0x48=0, +8=vtable, +0x48=self then calls LoadPictures. The
    // allocator returns distinct noncanonical pointers (UI engine, node, state), the ctor returns
    // a different UI pointer, getBE returns a high-word pointer: journals prove whole-lane
    // forwarding at getInterface, UIEngine ctor/loadFile, UIState ctor, loadPictures and the final
    // state push. v-table delta sign varies; self high words vary. Not reached: unwinding callees.

    fn setup_load(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0023_2e20);
        put32(c, GAME_GP.wrapping_sub(0x854), GFX);
        put32(c, GFX + GRAPHICS_VTABLE, VT);
        let delta = match (seed / 7) % 5 {
            0 => 0i16,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            _ => i16::MIN,
        };
        vslot(c, VT, SLOT_RESET_TEXTURE_SLOTS, delta, 2);
        vans(c, 2, 0);
        put32(c, GAME_GP.wrapping_sub(0x848), WORLD);
        fill(c, &mut r, WORLD, 0x40 / 4);
        fill(c, &mut r, UI_OBJ, 0x100 / 4);
        fill(c, &mut r, UI_ALLOC, 0x20 / 4);
        fill(c, &mut r, NODE_ALLOC, 0x20 / 4);
        fill(c, &mut r, STATE_ALLOC, 0x60 / 4);
        fill(c, &mut r, SELF, 0x20 / 4);

        let case = seed % 7;
        let (lodge, path, mode) = match case {
            0 => (1u32, 0u8, 0u8),
            1 => (0, 1, 0),
            2 => (0, 0, 5),
            3 => (0, 0, 6),
            4 => (0, 0, 0),
            5 => (0, 0, 3),
            _ => (0, 0, 0xff),
        };
        put32(c, GAME_GP.wrapping_sub(0x1718), lodge);
        put32(c, GAME_GP.wrapping_sub(0x1714), 0x5a5a_5a5a);
        c.bus
            .write8(GAME_SETUP_BLOCK.wrapping_add(SETUP_PATH), path);
        c.bus
            .write8(GAME_SETUP_BLOCK.wrapping_add(SETUP_MODE), mode);

        let hi = high_bits(&mut r, seed);
        let ui_alloc = ptr_hi(UI_ALLOC, hi);
        let node_alloc = ptr_hi(NODE_ALLOC, high_bits(&mut r, seed + 1));
        let state_alloc = ptr_hi(STATE_ALLOC, high_bits(&mut r, seed + 2));
        let ui = ptr_hi(UI_OBJ, high_bits(&mut r, seed + 3));
        let be = ptr_hi(BE_OBJ, high_bits(&mut r, seed + 4));
        let iface = ptr_hi(IFACE_OBJ, high_bits(&mut r, seed + 5));
        script(c, C_ALLOC, &[ui_alloc, node_alloc, state_alloc]);
        script(c, C_GET_BE, &[be]);
        script(c, C_GET_IFACE, &[iface]);
        script(c, C_UI_CTOR, &[ui]);
        script(c, C_LOAD_FILE, &[1]);
        script(c, C_STATE_CTOR, &[0]);
        script(c, C_PUSH, &[0]);
        script(c, C_LOAD_PICTURES, &[0]);

        c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed + 6));
    }

    pair_void!(
        old_load,
        new_load,
        ssx3_ee::s06::f_00232e20__generated,
        a_c_game_load_screen_load
    );

    #[test]
    fn c_game_load_screen_load_boundary() {
        fakes::boundary(old_load, new_load, 140, &|c, seed| setup_load(c, seed));
    }

    // --- cGameLoadScreen_LoadPictures (0x00233048). -------------------------------------------
    // Branches: setup byte 2 (two character pictures; the picture name format reads the table
    // entry for each character id) vs other (course picture, event level -3, 0, 5, 16, 17, 40 and
    // a byte-wrapped value so the clamp to 0 and the negative index run); file data present vs
    // null (null skips the free and reads the header word at address 0x14); high words on the
    // whole `self` lane. The real `sprintf` is folded into the old body, so the name buffer's text
    // is checked through a hash of the string `FILE_loadpackz` receives.

    const J_PICTURE_NAMES: u32 = 0x200;
    const C_CHAR_ID: u32 = F + 0x3b00;
    const C_EVENT_LEVEL: u32 = F + 0x3c00;
    const C_LOADPACK: u32 = F + 0x3d00;
    const PICTURE_STRINGS: u32 = F + 0x30000;
    const PICTURE_DATA: u32 = F + 0x31000;

    fn cstring_hash(c: &mut Cpu, at: u32) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for i in 0..0x80u32 {
            let b = c.bus.read8(at.wrapping_add(i));
            if b == 0 {
                break;
            }
            h = (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3);
        }
        h
    }

    fake_callee!(
        fake_pic_char_id,
        PLAYER_CHAR_ID,
        s01,
        f_00147488__generated,
        |c| {
            c.g[V0][0] = scripted(c, C_CHAR_ID);
        }
    );
    fake_callee!(
        fake_pic_event_level,
        EVENT_LEVEL,
        s01,
        f_00144be0__generated,
        |c| {
            c.g[V0][0] = scripted(c, C_EVENT_LEVEL);
        }
    );
    fake_callee!(
        fake_pic_big_file_ctor,
        BIG_FILE_CTOR,
        s10,
        f_003168b0__generated,
        |c| {
            c.g[V0][0] = 0;
        }
    );
    fake_callee!(
        fake_pic_big_file_close,
        BIG_FILE_CLOSE,
        s10,
        f_003168e8__generated,
        |c| {
            c.g[V0][0] = 0;
        }
    );
    fake_callee!(
        fake_pic_loadpackz,
        FILE_LOAD_PACKZ,
        s14,
        f_003e2190__generated,
        |c| {
            let name = c.g[A0][0] as u32;
            let h = cstring_hash(c, name);
            let n = c.bus.read32(JOURNAL + J_PICTURE_NAMES);
            put32(c, JOURNAL + J_PICTURE_NAMES, n.wrapping_add(1));
            put64(c, JOURNAL + J_PICTURE_NAMES + 8 + 8 * (n & 3), h);
            c.g[V0][0] = scripted(c, C_LOADPACK);
        }
    );
    fake_callee!(
        fake_pic_mem_free,
        MEM_FREE,
        s10,
        f_00317e98__generated,
        |c| {
            c.g[V0][0] = 0;
        }
    );

    /// `sprintf` runs for real inside the old body (its call subtree is folded away); the typed
    /// side formats natively.
    fn fold_sprintf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fold_sprintf),
                ssx3_ee::s15::f_00417828__generated,
            );
        }
        fakes::fold(c, ssx3_ee::s15::f_00417828__generated)
    }

    fn arm_pictures() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00147488),
                fake_pic_char_id,
                prev_cell(fake_pic_char_id),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00144BE0),
                fake_pic_event_level,
                prev_cell(fake_pic_event_level),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_003168B0),
                fake_pic_big_file_ctor,
                prev_cell(fake_pic_big_file_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_003168E8),
                fake_pic_big_file_close,
                prev_cell(fake_pic_big_file_close),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E2190),
                fake_pic_loadpackz,
                prev_cell(fake_pic_loadpackz),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
                fake_pic_mem_free,
                prev_cell(fake_pic_mem_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00417828),
                fold_sprintf,
                prev_cell(fold_sprintf),
            );
        });
    }

    fn put_cstr(c: &mut Cpu, at: u32, s: &str) {
        for (i, b) in s.bytes().chain(Some(0)).enumerate() {
            c.bus.write8(at + i as u32, b);
        }
    }

    fn setup_pictures(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0023_3048);
        arm_pictures();
        put32(c, GAME_GP.wrapping_sub(0x854), GFX);
        put32(c, GFX + GRAPHICS_VTABLE, VT);
        let delta = [0i16, 4, -4, 0x7ffc][(seed / 5 % 4) as usize];
        vslot(c, VT, SLOT_LOAD_TEXTURE, delta, 3);
        vans(c, 3, r.next_u32() as u64 | 0x8000_0000_0000_0000);
        put_cstr(c, CHAR_NAME_FORMAT, "|%s%s.ssh");
        put_cstr(c, COURSE_NAME_FORMAT, "|%s.ssh");
        // Name tables: entry `i` points at the string "name<i>".
        for i in 0..64u32 {
            let at = PICTURE_STRINGS + 0x10 * i;
            put_cstr(c, at, &format!("p{i}"));
            put32(c, CHAR_PICTURE_NAMES + 4 * i, at);
        }
        for i in 0..20u32 {
            let at = PICTURE_STRINGS + 0x400 + 0x10 * i;
            put_cstr(c, at, &format!("c{i}"));
            put32(c, COURSE_PICTURE_NAMES + 4 * i, at);
        }
        // The pre-table byte-wrapped / negative levels index below the table: give them words too.
        for k in 1..8u32 {
            put32(c, COURSE_PICTURE_NAMES - 4 * k, PICTURE_STRINGS + 0x400);
        }
        let suffix = PICTURE_STRINGS + 0x800;
        put_cstr(c, suffix, "sfx");
        put32(c, GAME_GP.wrapping_sub(0x5b4), suffix);
        let two = seed % 3 != 2;
        c.bus.write8(
            SETUP_PLAYERS,
            if two {
                2
            } else {
                [0u8, 1, 3][(seed / 3 % 3) as usize]
            },
        );
        let id0 = (r.next_u32() % 60) as u64 | high_bits(&mut r, seed);
        let id1 = (r.next_u32() % 60) as u64;
        script(c, C_CHAR_ID, &[id0, id1]);
        let level =
            [0u64, 5, 16, 17, 40, 0xffff_ff03, 0xffff_fffd, 0x1_0000_0003][(seed / 7 % 8) as usize];
        script(c, C_EVENT_LEVEL, &[level]);
        let data0 = if seed % 4 == 0 {
            0
        } else {
            PICTURE_DATA as u64 | high_bits(&mut r, seed + 2)
        };
        let data1 = if seed % 6 == 0 {
            0
        } else {
            (PICTURE_DATA + 0x100) as u64
        };
        script(c, C_LOADPACK, &[data0, data1]);
        put32(c, PICTURE_DATA + 0x14, 0x20);
        put32(c, PICTURE_DATA + 0x114, 0x40);
        script(c, C_GET_BE, &[BE_OBJ as u64, BE_OBJ as u64]);
        script(
            c,
            C_GET_IFACE,
            &[IFACE_OBJ as u64, (IFACE_OBJ + 0x100) as u64],
        );
        c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed + 6));
    }

    pair_void!(
        old_pictures,
        new_pictures,
        ssx3_ee::s06::f_00233048__generated,
        a_c_game_load_screen_load_pictures
    );

    #[test]
    fn c_game_load_screen_load_pictures_boundary() {
        fakes::boundary(old_pictures, new_pictures, 144, &|c, seed| {
            setup_pictures(c, seed)
        });
    }

    // --- cGameLoadScreen_TryExit (0x002332c8). ------------------------------------------------
    // Straight line: AppModule_TryExitWhenLoaded(whole self) result, normalised whole-64-bit to
    // 0/1: zero, one, all-ones, high-word-only nonzero and sign-bit high word. Self high words
    // vary and are journalled. Not reached: unwinding callee.

    fn setup_try_exit(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0023_32c8);
        let answer = match seed % 5 {
            0 => 0u64,
            1 => 1,
            2 => 0xffff_ffff_ffff_ffff,
            3 => 0x0000_0001_0000_0000,
            _ => 0x8000_0000_0000_0000,
        };
        script(c, C_TRY_EXIT, &[answer]);
        c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
    }

    pair_u64!(
        old_try_exit,
        new_try_exit,
        ssx3_ee::s06::f_002332c8__generated,
        a_c_game_load_screen_try_exit
    );

    #[test]
    fn c_game_load_screen_try_exit_boundary() {
        fakes::boundary(old_try_exit, new_try_exit, 80, &|c, seed| {
            setup_try_exit(c, seed)
        });
    }

    // --- InitLoadScreen_Enter (0x00232568). ---------------------------------------------------
    // Straight line: cSSXApp_initload(lw(gp-0x848)) with the app word sign-extended by `lw`
    // (including 0, 0x7fffffff, 0x80000000 and a fixture pointer). Journalled. Not reached:
    // unwinding callee; the generated entries resume path is not installed (adapter runs at the
    // function entry).

    fn setup_init_enter(c: &mut Cpu, seed: u32) {
        let _r = prepare(c, seed, 0x0023_2568);
        let app = match seed % 4 {
            0 => 0u32,
            1 => 0x7fff_ffff,
            2 => 0x8000_0000,
            _ => APP,
        };
        put32(c, GAME_GP.wrapping_sub(0x848), app);
    }

    pair_void!(
        old_init_enter,
        new_init_enter,
        ssx3_ee::s06::f_00232568__generated,
        a_init_load_screen_enter
    );

    #[test]
    fn init_load_screen_enter_boundary() {
        fakes::boundary(old_init_enter, new_init_enter, 48, &|c, seed| {
            setup_init_enter(c, seed)
        });
    }

    // --- cPreGameLoadScreen_Load (0x00232710). ------------------------------------------------
    // Empty leaf: no guest calls; the fixture checks final pc and untouched v0/RAM. Uses the
    // leaf-safe mapped boundary (min_calls 0).

    fn setup_leaf_game(c: &mut Cpu, seed: u32) {
        let _r = prepare(c, seed, 0x0023_2710);
    }

    pair_void!(
        old_leaf_game,
        new_leaf_game,
        ssx3_ee::s06::f_00232710__generated,
        a_c_pre_game_load_screen_load
    );

    #[test]
    fn c_pre_game_load_screen_load_boundary() {
        fakes::boundary_mapped(
            old_leaf_game,
            new_leaf_game,
            32,
            &|c, seed| setup_leaf_game(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPreFELoadScreen_Load (0x00232718). --------------------------------------------------
    // Empty leaf: no guest calls; final pc and untouched v0/RAM checked.

    fn setup_leaf_fe(c: &mut Cpu, seed: u32) {
        let _r = prepare(c, seed, 0x0023_2718);
    }

    pair_void!(
        old_leaf_fe,
        new_leaf_fe,
        ssx3_ee::s06::f_00232718__generated,
        a_c_pre_fe_load_screen_load
    );

    #[test]
    fn c_pre_fe_load_screen_load_boundary() {
        fakes::boundary_mapped(
            old_leaf_fe,
            new_leaf_fe,
            32,
            &|c, seed| setup_leaf_fe(c, seed),
            fakes::kernel_map,
            &[],
        );
    }
}
