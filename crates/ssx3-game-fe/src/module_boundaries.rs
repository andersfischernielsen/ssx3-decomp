//! Rider-preview, effect-texture and UI lifecycle boundaries. Compatibility
//! objects stay in guest RAM; loop cursors and temporary results are Rust values.

use crate::abi;
use crate::call::{Flow, JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

const PREVIEW_BYTES: u32 = 0xce0;
const PREVIEW_COUNT: u32 = 2;
const PREVIEW_CTOR: u32 = 0x0019_e3d0;
const PREVIEW_DTOR: u32 = 0x0019_e498;
const UNLOAD_PREVIEWS: u32 = 0x001a_04c8;
const DELETE: u32 = 0x0031_7e50;
const FX_GRAPHICS_GP: u32 = 0x2a90;
const GRAPHICS_VTABLE: u32 = 0x10d8;
const EFFECT_TEXTURE_MAP: u32 = 0xf50;
const CHARACTER_TEXTURES: u32 = 0x10b0;
const EFFECT_TEXTURE_COUNT: u32 = 81;
const CHARACTER_TEXTURE_COUNT: u32 = 10;
const CHARACTER_EFFECT_START: u32 = 71;
const FX_SHAPES: u32 = 0x0048_91b0;
const FX_SHAPE_BYTES: u32 = 12;
const FX_SHAPE_TEXTURE: u32 = 8;
const PARTICLE_FILE: u32 = 0x0048_7918;
const EFFECTS_FILE: u32 = 0x0048_7938;
const FILE_LOAD: u32 = 0x003e_18c8;
const FIND_ENTRY: u32 = 0x003b_3900;
const MEM_FREE: u32 = 0x0025_23a8;
const ADD_TEXTURE_SLOT: u32 = 0x170;
const REMOVE_TEXTURE_SLOT: u32 = 0x190;
const PURGE_TEXTURES_SLOT: u32 = 0x3c0;
const ENGINE_RESOURCE: u32 = 0;
const ENGINE_BANK: u32 = 4;
const ENGINE_ATTRIBUTES: u32 = 0x0c;
const ENGINE_STRINGS: u32 = 0x14;
const ENGINE_STATE_MANAGER: u32 = 0x18;
const ENGINE_TEXTURE_SET: u32 = 0x58;
const RESOURCE_VTABLE: u32 = 4;
const ATTRIBUTES_VTABLE: u32 = 8;
const STRINGS_VTABLE: u32 = 0;
const DESTRUCTOR_SLOT: u32 = 8;
const MEM_RELEASE: u32 = 0x0031_7e98;
const TEXTURE_SET_DTOR: u32 = 0x0039_8078;
const STATE_MANAGER_DTOR: u32 = 0x0039_e9d8;
const SHPS_COUNT: u32 = 8;
const SHPS_ENTRIES: u32 = 0x10;
const SHPS_ENTRY_BYTES: u32 = 8;
const SHPS_NAME_BYTES: u32 = 4;
const SHPS_ENTRY_OFFSET: u32 = 4;
const GET_ENTRY_NAME: u32 = 0x003b_3d00;
const FIND_LONG_NAME: u32 = 0x003b_3a10;
const STRCMP: u32 = 0x0041_65a8;

// Unlike the word-only gcall, this bridge preserves whole-register arguments,
// whole-register results and argument registers the caller does not overwrite.
// Those live registers can continue through a legacy callee.
fn gcall_live(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    assert!(arguments.len() <= 8);
    for (i, &argument) in arguments.iter().enumerate() {
        c.g[A0 + i][0] = argument;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn gcall_delete(c: &mut Cpu, this: u64, final_handle: Option<u64>) -> Flow {
    if let Some(handle) = final_handle {
        c.g[A0 + 1][0] = handle;
    }
    gcall_live(c, DELETE, &[this])?;
    Ok(())
}

fn gcall_with_a2(
    c: &mut Cpu,
    target: u32,
    arguments: &[u64],
    context: Option<u64>,
) -> Result<u64, Unwound> {
    if let Some(context) = context {
        c.g[A0 + 2][0] = context;
    }
    gcall_live(c, target, arguments)
}

fn fx_graphics_global(c: &Cpu) -> u32 {
    abi::r32(c, GP).wrapping_add(FX_GRAPHICS_GP)
}

fn fx_graphics(c: &mut Cpu) -> u32 {
    c.lw(fx_graphics_global(c)) as u32
}

fn virtual_slot(c: &mut Cpu, object: u32, vptr: u32, slot: u32) -> (u64, u32) {
    let table = c.lw(object.wrapping_add(vptr)) as u32;
    let delta = c.lh(table.wrapping_add(slot)) as u32;
    let target = c.lw(table.wrapping_add(slot).wrapping_add(4)) as u32;
    (sx(object.wrapping_add(delta)), target)
}

pub fn fe_module_init_rider_previews(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
    let mut preview = this;
    for _ in 0..PREVIEW_COUNT {
        gcall_live(c, PREVIEW_CTOR, &[preview])?;
        preview = sx((preview as u32).wrapping_add(PREVIEW_BYTES));
    }
    Ok(this)
}

pub fn fe_module_destroy_rider_previews(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    gcall_live(c, UNLOAD_PREVIEWS, &[this, flags])?;
    if this != 0 {
        let mut preview = (this as u32).wrapping_add(PREVIEW_COUNT * PREVIEW_BYTES);
        for _ in 0..PREVIEW_COUNT {
            preview = preview.wrapping_sub(PREVIEW_BYTES);
            gcall_live(c, PREVIEW_DTOR, &[sx(preview), 0])?;
        }
    }
    if flags & 1 != 0 {
        gcall_live(c, DELETE, &[this])?;
    }
    Ok(())
}

pub fn fx_loader_ctor(c: &mut Cpu, this: u64, particles_only: u64) -> Result<u64, Unwound> {
    let file_count = if particles_only != 0 { 1 } else { 2 };
    let mut files = [0u32; 2];
    for (index, file) in files.iter_mut().enumerate().take(file_count) {
        let name = if index == 0 {
            PARTICLE_FILE
        } else {
            EFFECTS_FILE
        };
        *file = gcall_live(c, FILE_LOAD, &[sx(name), 0x100])? as u32;
    }

    // This owner is captured after loading. Texture addition instead reloads
    // the singleton after every shape lookup, as the legacy boundary does.
    let graphics = fx_graphics(c);
    for index in 0..EFFECT_TEXTURE_COUNT {
        let descriptor = FX_SHAPES + index * FX_SHAPE_BYTES;
        let mut shape = 0;
        for &file in files.iter().take(file_count) {
            shape = gcall_live(c, FIND_ENTRY, &[sx(file), sx(descriptor)])?;
            if shape != 0 {
                break;
            }
        }
        let texture = if shape == 0 {
            u64::MAX
        } else {
            let current_graphics = fx_graphics(c);
            let (adjusted, target) =
                virtual_slot(c, current_graphics, GRAPHICS_VTABLE, ADD_TEXTURE_SLOT);
            let texture = c.lw(descriptor + FX_SHAPE_TEXTURE);
            gcall_live(
                c,
                target,
                &[
                    adjusted,
                    shape,
                    sx(descriptor),
                    texture,
                    1,
                    u64::MAX,
                    sx(descriptor + FX_SHAPE_TEXTURE),
                    sx(current_graphics),
                ],
            )?
        };
        c.sw(
            graphics.wrapping_add(EFFECT_TEXTURE_MAP + index * 4),
            texture,
        );
    }

    for (index, &file) in files.iter().take(file_count).enumerate() {
        if index == 0 {
            gcall_live(c, MEM_FREE, &[sx(file), 0])?;
        } else {
            gcall_live(c, MEM_FREE, &[sx(file)])?;
        }
    }
    for index in 0..CHARACTER_TEXTURE_COUNT {
        let texture =
            c.lw(graphics.wrapping_add(EFFECT_TEXTURE_MAP + (CHARACTER_EFFECT_START + index) * 4));
        c.sw(
            graphics.wrapping_add(CHARACTER_TEXTURES + index * 4),
            texture,
        );
    }
    // The constructor saved this with sw and reloaded it with lw.
    Ok(sx(this as u32))
}

pub fn fx_loader_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    let graphics = fx_graphics(c);
    let mut final_handle = None;
    for index in 0..EFFECT_TEXTURE_COUNT {
        let slot = graphics.wrapping_add(EFFECT_TEXTURE_MAP + index * 4);
        let handle = c.lw(slot);
        final_handle = if handle == u64::MAX {
            Some(handle)
        } else {
            let (adjusted, target) =
                virtual_slot(c, graphics, GRAPHICS_VTABLE, REMOVE_TEXTURE_SLOT);
            gcall_live(c, target, &[adjusted, handle])?;
            c.sw(slot, u64::MAX);
            None
        };
    }
    if flags & 1 != 0 {
        // A skipped final slot still leaves its -1 in a1; an actual removal
        // leaves whatever that legacy callee put there.
        gcall_delete(c, this, final_handle)?;
    }
    Ok(())
}

pub fn graphics_man_free_all_textures(c: &mut Cpu, this: u32) -> Result<u64, Unwound> {
    let (adjusted, target) = virtual_slot(c, this, GRAPHICS_VTABLE, PURGE_TEXTURES_SLOT);
    gcall_live(c, target, &[adjusted, sx(target)])
}

fn destroy_engine_child(c: &mut Cpu, child: u64, vptr: u32) -> Flow {
    let (adjusted, target) = virtual_slot(c, child as u32, vptr, DESTRUCTOR_SLOT);
    gcall_live(c, target, &[adjusted, 3, child])?;
    Ok(())
}

pub fn ui_engine_dtor(c: &mut Cpu, this: u64, flags: u64) -> Flow {
    let engine = this as u32;
    let resource = c.lw(engine.wrapping_add(ENGINE_RESOURCE));
    if resource != 0 {
        destroy_engine_child(c, resource, RESOURCE_VTABLE)?;
    }
    let bank = c.lw(engine.wrapping_add(ENGINE_BANK));
    if bank != 0 {
        gcall_with_a2(c, MEM_RELEASE, &[bank], (resource == 0).then_some(0))?;
    }
    let attributes = c.lw(engine.wrapping_add(ENGINE_ATTRIBUTES));
    if attributes != 0 {
        destroy_engine_child(c, attributes, ATTRIBUTES_VTABLE)?;
    }
    let strings = c.lw(engine.wrapping_add(ENGINE_STRINGS));
    if strings != 0 {
        destroy_engine_child(c, strings, STRINGS_VTABLE)?;
    }
    gcall_with_a2(
        c,
        TEXTURE_SET_DTOR,
        &[sx(engine.wrapping_add(ENGINE_TEXTURE_SET)), 2],
        (strings == 0).then_some(0),
    )?;
    gcall_live(
        c,
        STATE_MANAGER_DTOR,
        &[sx(engine.wrapping_add(ENGINE_STATE_MANAGER)), 2],
    )?;
    if flags & 1 != 0 {
        gcall_live(c, DELETE, &[this])?;
    }
    Ok(())
}

/// The owned result of `SHPS_GetEntryName`: the four name bytes of entry `index` (0 when out of
/// range), which the old body stores at `out`.
pub fn shps_entry_name_word(c: &mut Cpu, sheet: u32, index: u64) -> u32 {
    let count = c.lw(sheet.wrapping_add(SHPS_COUNT));
    if index < count {
        let entry = sheet
            .wrapping_add((index as u32).wrapping_mul(SHPS_ENTRY_BYTES))
            .wrapping_add(SHPS_ENTRIES);
        c.lw(entry) as u32
    } else {
        0
    }
}

pub fn shps_get_entry_name(c: &mut Cpu, sheet: u32, index: u64, out: u64) -> u64 {
    let name = shps_entry_name_word(c, sheet, index);
    for offset in 0..SHPS_NAME_BYTES {
        c.sb(
            (out as u32).wrapping_add(offset),
            ((name >> (offset * 8)) & 0xff) as u64,
        );
    }
    out
}

fn short_name_equals(c: &mut Cpu, short: [u8; 4], name: u32) -> bool {
    for (offset, byte) in short.into_iter().chain([0]).enumerate() {
        let other = c.lbu(name.wrapping_add(offset as u32)) as u8;
        if byte != other {
            return false;
        }
        if byte == 0 {
            return true;
        }
    }
    unreachable!()
}

pub fn shps_find_entry_by_name(c: &mut Cpu, sheet: u64, name: u64) -> Result<u64, Unwound> {
    let base = sheet as u32;
    let count = c.lw(base.wrapping_add(SHPS_COUNT)) as i64;
    if count <= 0 {
        return Ok(0);
    }
    let mut entry = base.wrapping_add(SHPS_ENTRIES + SHPS_ENTRY_OFFSET);
    for index in 0..count as u32 {
        let offset = c.lw(entry) as u32;
        let shape = sx(base.wrapping_add(offset));
        // The generated long-name leaf defines a1 before reading it and never
        // reads a2/a3. strcmp consumes only its two string arguments.
        let long = gcall_live(c, FIND_LONG_NAME, &[shape, 0, 0, 0])?;
        let equal = if long != 0 {
            gcall_live(c, STRCMP, &[long, name, 0, 0])? == 0
        } else {
            // Both the entry-name leaf and strcmp already have native cores.
            // Compose their four-byte case here instead of retaining a guest
            // stack buffer solely to pass between the two native operations.
            let short = shps_entry_name_word(c, base, index as u64).to_le_bytes();
            short_name_equals(c, short, name as u32)
        };
        if equal {
            // The long-name/strcmp callbacks may change this entry's offset.
            let offset = c.lw(entry) as u32;
            return Ok(sx(base.wrapping_add(offset)));
        }
        entry = entry.wrapping_add(SHPS_ENTRY_BYTES);
    }
    Ok(0)
}

fn fe_module_init_rider_previews_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let ra = c.g[RA][0];
    if let Ok(result) = fe_module_init_rider_previews(c, this) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn fe_module_destroy_rider_previews_a(c: &mut Cpu) {
    let (this, flags) = (abi::arg64(c, 0), abi::arg64(c, 1));
    let ra = c.g[RA][0];
    if fe_module_destroy_rider_previews(c, this, flags).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn fx_loader_ctor_a(c: &mut Cpu) {
    let (this, particles_only) = (abi::arg64(c, 0), abi::arg64(c, 1));
    let ra = c.g[RA][0];
    if let Ok(result) = fx_loader_ctor(c, this, particles_only) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn fx_loader_dtor_a(c: &mut Cpu) {
    let (this, flags) = (abi::arg64(c, 0), abi::arg64(c, 1));
    let ra = c.g[RA][0];
    if fx_loader_dtor(c, this, flags).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn graphics_man_free_all_textures_a(c: &mut Cpu) {
    let this = abi::arg(c, 0);
    let ra = c.g[RA][0];
    if let Ok(result) = graphics_man_free_all_textures(c, this) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn ui_engine_dtor_a(c: &mut Cpu) {
    let (this, flags) = (abi::arg64(c, 0), abi::arg64(c, 1));
    let ra = c.g[RA][0];
    if ui_engine_dtor(c, this, flags).is_ok() {
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn shps_get_entry_name_a(c: &mut Cpu) {
    let (sheet, index, out) = (abi::arg(c, 0), abi::arg64(c, 1), abi::arg64(c, 2));
    let result = shps_get_entry_name(c, sheet, index, out);
    c.g[V0][0] = result;
    abi::ret(c);
}

fn shps_find_entry_by_name_a(c: &mut Cpu) {
    let (sheet, name) = (abi::arg64(c, 0), abi::arg64(c, 1));
    let ra = c.g[RA][0];
    if let Ok(result) = shps_find_entry_by_name(c, sheet, name) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

/// FXLoader_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_fx_loader_ctor_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002dbd10;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(fx_loader_ctor_a)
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
        let (this, particles_only) = (ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        let ra = c.g[RA][0];
        if let Ok(result) = fx_loader_ctor(c, this, particles_only) {
            c.g[V0][0] = result;
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cFXLoader__cFXLoader called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_fx_loader_dtor_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002dbee0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(fx_loader_dtor_a)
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
        let (this, flags) = (ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        let ra = c.g[RA][0];
        if fx_loader_dtor(c, this, flags).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// GraphicsMan_FreeAllTextures called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_graphics_man_free_all_textures_a(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0036a020;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(graphics_man_free_all_textures_a)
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
        let this = x0;
        let ra = c.g[RA][0];
        if let Ok(result) = graphics_man_free_all_textures(c, this) {
            c.g[V0][0] = result;
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// UIEngine_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ui_engine_dtor_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00397b70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(ui_engine_dtor_a)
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
        let (this, flags) = (ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        let ra = c.g[RA][0];
        if ui_engine_dtor(c, this, flags).is_ok() {
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SHPS_GetEntryName called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_shps_get_entry_name_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b3d00;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(shps_get_entry_name_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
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
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (sheet, index, out) = (x0, ssx3_ee_rt::cpu::sx(x1), ssx3_ee_rt::cpu::sx(x2));
        let result = shps_get_entry_name(c, sheet, index, out);
        c.g[V0][0] = result;
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x001a_03c0,
        fe_module_init_rider_previews_a,
        "FEModule_InitRiderPreviews",
    ),
    (
        0x001a_0420,
        fe_module_destroy_rider_previews_a,
        "FEModule_DestroyRiderPreviews",
    ),
    (0x002d_bd10, fx_loader_ctor_a, "FXLoader_ctor"),
    (0x002d_bee0, fx_loader_dtor_a, "cFXLoader__cFXLoader"),
    (
        0x0036_a020,
        graphics_man_free_all_textures_a,
        "GraphicsMan_FreeAllTextures",
    ),
    (0x0039_7b70, ui_engine_dtor_a, "UIEngine_dtor"),
    (GET_ENTRY_NAME, shps_get_entry_name_a, "SHPS_GetEntryName"),
    (
        FIND_ENTRY,
        shps_find_entry_by_name_a,
        "SHPS_FindEntryByName",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook};
    use crate::difftest::{DATA, Rng, SP, fill};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T3};

    const GATE: u32 = DATA + 0x3f02c;
    const MAGIC: u32 = 0x6e11_000c;
    const BASE: u32 = DATA + 0x60000;
    const RESULT: u32 = BASE;
    const ENTRY: u32 = BASE + 8;
    const COUNTER: u32 = BASE + 0x0c;
    const SEED: u32 = BASE + 0x10;
    const FILE_CALLS: u32 = BASE + 0x14;
    const MAP_OWNER: u32 = BASE + 0x18;
    const FREE_CALLS: u32 = BASE + 0x1c;
    const LOOKUP_CALLS: u32 = BASE + 0x20;
    const CURRENT_ENTRY: u32 = BASE + 0x24;
    const LONG_MASK: u32 = BASE + 0x28;
    const OBJECT: u32 = BASE + 0x1000;
    const GRAPHICS_A: u32 = BASE + 0x3000;
    const GRAPHICS_B: u32 = BASE + 0x5000;
    const FILE_A: u32 = BASE + 0x7000;
    const FILE_B: u32 = BASE + 0x7100;
    const TABLE_A: u32 = BASE + 0x7800;
    const TABLE_B: u32 = BASE + 0x7c00;
    const SHAPES: u32 = BASE + 0x8000;
    const LONG_NAMES: u32 = BASE + 0x9000;
    const QUERY: u32 = BASE + 0x9500;
    const JOURNAL: u32 = BASE + 0xa000;
    const RECORD_BYTES: u32 = 0x60;
    const GRAPHICS_REAL_TABLE: u32 = 0x0049_3260;
    const ADD_TEXTURE: u32 = 0x0037_c8c0;
    const REMOVE_TEXTURE: u32 = 0x0037_cb50;
    const PURGE_TEXTURES: u32 = 0x0037_c830;
    const RESOURCE_DTOR: u32 = 0x001d_cc78;
    const ATTRIBUTES_DTOR: u32 = 0x001d_d530;
    const STRINGS_DTOR: u32 = 0x001e_0740;
    const RESOURCE_REAL_TABLE: u32 = 0x0046_d810;
    const ATTRIBUTES_REAL_TABLE: u32 = 0x0046_d1d0;
    const STRINGS_REAL_TABLE: u32 = 0x0046_9348;
    const RESOURCE: u32 = GRAPHICS_A;
    const ATTRIBUTES: u32 = GRAPHICS_B;
    const NEXT_ATTRIBUTES: u32 = GRAPHICS_B + 0x100;
    const STRINGS: u32 = SHAPES;
    const NEXT_STRINGS: u32 = SHAPES + 0x100;
    const BANK: u32 = BASE + 0x7400;
    const NEXT_BANK: u32 = BASE + 0x7500;
    const RESOURCE_TABLE: u32 = BASE + 0x7000;
    const ATTRIBUTES_TABLE: u32 = BASE + 0x7100;
    const STRINGS_TABLE: u32 = BASE + 0x7200;
    const ENGINE_FIELDS: &[u32] = &[
        ENGINE_RESOURCE,
        ENGINE_BANK,
        ENGINE_ATTRIBUTES,
        ENGINE_STRINGS,
        ENGINE_STATE_MANAGER,
        ENGINE_TEXTURE_SET,
    ];

    fn wide_pointer(address: u32, seed: u32) -> u64 {
        ([0, 1, 0x8000_0000, u32::MAX][seed as usize % 4] as u64) << 32 | address as u64
    }

    fn record(c: &mut Cpu, target: u32, arguments: &[usize]) -> u32 {
        let index = c.bus.read32(COUNTER);
        assert!(index < 256);
        c.bus.write32(COUNTER, index + 1);
        let at = JOURNAL + index * RECORD_BYTES;
        c.bus.write32(at, target);
        for &argument in arguments {
            c.bus
                .write64(at + 8 + 8 * argument as u32, c.g[A0 + argument][0]);
        }
        at
    }

    fn snapshot(c: &mut Cpu, at: u32, object: u32, fields: &[u32]) {
        assert!(fields.len() <= 6);
        for (i, &field) in fields.iter().enumerate() {
            let value = c.bus.read32(object.wrapping_add(field));
            c.bus.write32(at + 0x48 + i as u32 * 4, value);
        }
    }

    fn finish_fake(c: &mut Cpu, target: u32, result: Option<u64>) {
        // Keep the entire a0-a3/f12/f13 call journal. Additional consumed
        // arguments are recorded separately before any volatile clobbers.
        fakes::fake_call(c, target);
        if let Some(result) = result {
            c.g[V0][0] = result;
        }
        for register in A0..=T3 {
            c.g[register][0] = 0xfedc_ba98_0000_0000 | (target as u64 + register as u64);
        }
        for register in 12..16 {
            c.f[register] = 0x3f00_0000 ^ target ^ register as u32;
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $generated:ident
            $target:ident [$($argument:literal),*] |$c:ident, $at:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    let $at = record($c, $target, &[$($argument),*]);
                    let result: Option<u64> = $body;
                    finish_fake($c, $target, result);
                }
            )*

            fn arm_fakes(c: &mut Cpu) {
                $(hook(
                    ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                    $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_preview_ctor s03 OVERRIDE_0019E3D0 f_0019e3d0__generated
            PREVIEW_CTOR [0] |c, at| {
                let preview = c.g[A0][0] as u32;
                snapshot(c, at, preview, &[0, 4, PREVIEW_BYTES]);
                c.bus.write32(preview, 0x1234_5678);
                c.bus.write32(preview.wrapping_add(PREVIEW_BYTES), 0x8765_4321);
                Some(0x7654_3210_0086_9000)
            };
        fake_unload_previews s03 OVERRIDE_001A04C8 f_001a04c8__generated
            UNLOAD_PREVIEWS [0] |c, at| {
                let object = c.g[A0][0] as u32;
                if object != 0 {
                    snapshot(c, at, object, &[0, PREVIEW_BYTES]);
                    c.bus.write32(object, 0x1212_3434);
                    c.bus.write32(object + PREVIEW_BYTES, 0x5656_7878);
                }
                None
            };
        fake_preview_dtor s03 OVERRIDE_0019E498 f_0019e498__generated
            PREVIEW_DTOR [0, 1] |c, at| {
                let preview = c.g[A0][0] as u32;
                snapshot(c, at, preview, &[0, 4]);
                c.bus.write32(preview, 0xdead_beef);
                None
            };
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated
            DELETE [0] |c, at| {
                let object = c.g[A0][0] as u32;
                if c.bus.read32(ENTRY) == 0x002d_bee0 {
                    let owner = c.bus.read32(MAP_OWNER);
                    snapshot(c, at, owner, &[
                        EFFECT_TEXTURE_MAP,
                        EFFECT_TEXTURE_MAP + 4,
                        EFFECT_TEXTURE_MAP + 40 * 4,
                        EFFECT_TEXTURE_MAP + 79 * 4,
                        EFFECT_TEXTURE_MAP + 80 * 4,
                    ]);
                } else if c.bus.read32(ENTRY) == 0x0039_7b70 {
                    snapshot(c, at, object, ENGINE_FIELDS);
                } else if object != 0 {
                    snapshot(c, at, object, &[0, 4, PREVIEW_BYTES]);
                }
                None
            };
        fake_file_load s14 OVERRIDE_003E18C8 f_003e18c8__generated
            FILE_LOAD [0, 1] |c, at| {
                let index = c.bus.read32(FILE_CALLS);
                assert!(index < 2);
                c.bus.write32(FILE_CALLS, index + 1);
                let graphics = if index == 0 { GRAPHICS_B } else { GRAPHICS_A };
                let global = fx_graphics_global(c);
                c.bus.write32(global, graphics);
                c.bus.write32(MAP_OWNER, graphics);
                snapshot(c, at, graphics, &[EFFECT_TEXTURE_MAP, CHARACTER_TEXTURES]);
                let file = if index == 0 { FILE_A } else { FILE_B };
                Some(wide_pointer(file, c.bus.read32(SEED).wrapping_add(index)))
            };
        fake_locate s13 OVERRIDE_003B3900 f_003b3900__generated
            FIND_ENTRY [0, 1] |c, at| {
                let descriptor = c.g[A1][0] as u32;
                let index = (descriptor - FX_SHAPES) / FX_SHAPE_BYTES;
                assert!(index < EFFECT_TEXTURE_COUNT);
                let seed = c.bus.read32(SEED);
                let kind = (index + seed / 2) % 4;
                let second_file = c.g[A0][0] as u32 == FILE_B;
                let found = match kind {
                    0 | 3 => !second_file,
                    1 => second_file,
                    _ => false,
                };
                let graphics = if index & 1 == 0 { GRAPHICS_A } else { GRAPHICS_B };
                let global = fx_graphics_global(c);
                c.bus.write32(global, graphics);
                snapshot(c, at, graphics, &[GRAPHICS_VTABLE, EFFECT_TEXTURE_MAP]);
                Some(if found {
                    wide_pointer(SHAPES + index * 16, seed.wrapping_add(index))
                } else {
                    0
                })
            };
        fake_add_texture s12 OVERRIDE_0037C8C0 f_0037c8c0__generated
            ADD_TEXTURE [0, 1, 2, 3, 4, 5] |c, at| {
                // This real method saves t1 and forwards t0. It defines
                // t2/t3 before reading them and consumes no float arguments.
                let descriptor = c.g[A2][0] as u32;
                let index = (descriptor - FX_SHAPES) / FX_SHAPE_BYTES;
                assert!(index < EFFECT_TEXTURE_COUNT);
                let owner = c.bus.read32(MAP_OWNER);
                let previous = if index == 0 { 0 } else { index - 1 };
                snapshot(c, at, owner, &[
                    EFFECT_TEXTURE_MAP + previous * 4,
                    EFFECT_TEXTURE_MAP + index * 4,
                    CHARACTER_TEXTURES,
                ]);
                c.bus.write32(owner + EFFECT_TEXTURE_MAP + index * 4, 0x9876_5432);
                Some(wide_pointer(0x8000_1000 + index * 13, c.bus.read32(SEED)))
            };
        fake_mem_free s06 OVERRIDE_002523A8 f_002523a8__generated
            MEM_FREE [0] |c, at| {
                let owner = c.bus.read32(MAP_OWNER);
                let count = c.bus.read32(FREE_CALLS);
                c.bus.write32(FREE_CALLS, count + 1);
                snapshot(c, at, owner, &[
                    EFFECT_TEXTURE_MAP,
                    EFFECT_TEXTURE_MAP + 80 * 4,
                    CHARACTER_TEXTURES,
                ]);
                // The ten copied handles are live after both free callbacks.
                for index in 0..CHARACTER_TEXTURE_COUNT {
                    let slot = owner + EFFECT_TEXTURE_MAP + (CHARACTER_EFFECT_START + index) * 4;
                    let value = c.bus.read32(slot) ^ (0x0102_0304 + count);
                    c.bus.write32(slot, value);
                }
                None
            };
        fake_remove_texture s12 OVERRIDE_0037CB50 f_0037cb50__generated
            REMOVE_TEXTURE [0, 1] |c, at| {
                let owner = c.bus.read32(MAP_OWNER);
                let handle = c.g[A1][0] as u32;
                let index = (0..EFFECT_TEXTURE_COUNT)
                    .find(|&index| c.bus.read32(owner + EFFECT_TEXTURE_MAP + index * 4) == handle)
                    .expect("live texture");
                snapshot(c, at, owner, &[
                    GRAPHICS_VTABLE,
                    EFFECT_TEXTURE_MAP + index * 4,
                ]);
                if index + 1 < EFFECT_TEXTURE_COUNT && c.bus.read32(SEED) & 4 != 0 {
                    let next = if index % 3 == 0 {
                        u32::MAX
                    } else {
                        0x9000_0000 + (index + 1) * 7
                    };
                    c.bus.write32(owner + EFFECT_TEXTURE_MAP + (index + 1) * 4, next);
                }
                c.bus.write32(
                    owner + GRAPHICS_VTABLE,
                    if index & 1 == 0 { TABLE_B } else { TABLE_A },
                );
                None
            };
        fake_purge_textures s12 OVERRIDE_0037C830 f_0037c830__generated
            PURGE_TEXTURES [0] |c, at| {
                let owner = c.bus.read32(MAP_OWNER);
                snapshot(c, at, owner, &[GRAPHICS_VTABLE, EFFECT_TEXTURE_MAP]);
                c.bus.write32(owner + EFFECT_TEXTURE_MAP, u32::MAX);
                Some(0x89ab_cdef_0000_0042 ^ c.bus.read32(SEED) as u64)
            };
        fake_resource_dtor s04 OVERRIDE_001DCC78 f_001dcc78__generated
            RESOURCE_DTOR [0, 1] |c, at| {
                snapshot(c, at, OBJECT, ENGINE_FIELDS);
                if c.bus.read32(SEED) & 32 != 0 {
                    let bank = c.bus.read32(OBJECT + ENGINE_BANK);
                    c.bus.write32(OBJECT + ENGINE_BANK, if bank == 0 { NEXT_BANK } else { 0 });
                }
                None
            };
        fake_bank_free s10 OVERRIDE_00317E98 f_00317e98__generated
            MEM_RELEASE [0] |c, at| {
                snapshot(c, at, OBJECT, ENGINE_FIELDS);
                if c.bus.read32(SEED) & 32 != 0 {
                    let attributes = c.bus.read32(OBJECT + ENGINE_ATTRIBUTES);
                    c.bus.write32(
                        OBJECT + ENGINE_ATTRIBUTES,
                        if attributes == 0 { NEXT_ATTRIBUTES } else { 0 },
                    );
                }
                None
            };
        fake_attributes_dtor s04 OVERRIDE_001DD530 f_001dd530__generated
            ATTRIBUTES_DTOR [0, 1] |c, at| {
                snapshot(c, at, OBJECT, ENGINE_FIELDS);
                if c.bus.read32(SEED) & 32 != 0 {
                    let strings = c.bus.read32(OBJECT + ENGINE_STRINGS);
                    c.bus.write32(
                        OBJECT + ENGINE_STRINGS,
                        if strings == 0 { NEXT_STRINGS } else { 0 },
                    );
                }
                None
            };
        fake_strings_dtor s04 OVERRIDE_001E0740 f_001e0740__generated
            STRINGS_DTOR [0, 1] |c, at| {
                snapshot(c, at, OBJECT, ENGINE_FIELDS);
                c.bus.write32(OBJECT + ENGINE_TEXTURE_SET, 0x1122_3344);
                None
            };
        fake_texture_set_dtor s13 OVERRIDE_00398078 f_00398078__generated
            TEXTURE_SET_DTOR [0, 1] |c, at| {
                snapshot(c, at, OBJECT, ENGINE_FIELDS);
                c.bus.write32(OBJECT + ENGINE_STATE_MANAGER, 0x5566_7788);
                None
            };
        fake_state_manager_dtor s13 OVERRIDE_0039E9D8 f_0039e9d8__generated
            STATE_MANAGER_DTOR [0, 1] |c, at| {
                snapshot(c, at, OBJECT, ENGINE_FIELDS);
                c.bus.write32(OBJECT + ENGINE_RESOURCE, 0x99aa_bbcc);
                None
            };
        fake_find_long_name s13 OVERRIDE_003B3A10 f_003b3a10__generated
            FIND_LONG_NAME [0] |c, at| {
                let index = c.bus.read32(LOOKUP_CALLS);
                assert!(index < 3);
                c.bus.write32(LOOKUP_CALLS, index + 1);
                c.bus.write32(CURRENT_ENTRY, index);
                let entry = OBJECT + SHPS_ENTRIES + index * SHPS_ENTRY_BYTES;
                snapshot(c, at, OBJECT, &[SHPS_COUNT]);
                c.bus.write32(entry + SHPS_ENTRY_OFFSET, 0x1000 + index * 0x100);
                if c.bus.read32(SEED) >= 24 {
                    // The loop count was captured, but GetEntryName must read
                    // the current count again on the short-name path.
                    c.bus.write32(OBJECT + SHPS_COUNT, 0);
                }
                Some(if c.bus.read32(LONG_MASK) & (1 << index) != 0 {
                    wide_pointer(LONG_NAMES + index * 0x20, c.bus.read32(SEED) + index)
                } else {
                    0
                })
            };
    }

    fn stack_name(pointer: u64) -> bool {
        (SP - 0x1000..SP).contains(&(pointer as u32))
    }

    fn real_entry_name(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        ssx3_game_base::difftest::fakes::deleted_body(c);
    }

    fn compare_names(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        if stack_name(c.g[A0][0]) {
            // Compose the actual old strcmp for the removed short-name ABI
            // buffer, not a fake answer. Its internal call alone is mapped.
            return ssx3_game_base::difftest::fakes::deleted_body(c);
        }
        let at = record(c, STRCMP, &[0, 1]);
        let left = c.g[A0][0] as u32;
        let right = c.g[A1][0] as u32;
        for offset in 0..8 {
            let a = c.bus.read8(left + offset);
            let b = c.bus.read8(right + offset);
            c.bus.write8(at + 0x48 + offset, a);
            c.bus.write8(at + 0x50 + offset, b);
        }
        let mut offset = 0;
        let equal = loop {
            assert!(offset < 32);
            let a = c.bus.read8(left + offset);
            let b = c.bus.read8(right + offset);
            if a != b {
                break false;
            }
            if a == 0 {
                break true;
            }
            offset += 1;
        };
        let index = c.bus.read32(CURRENT_ENTRY);
        c.bus.write32(
            OBJECT + SHPS_ENTRIES + index * SHPS_ENTRY_BYTES + SHPS_ENTRY_OFFSET,
            0x1800 + index * 0x100,
        );
        // A nonzero high word with a zero low word is still inequality.
        finish_fake(c, STRCMP, Some(if equal { 0 } else { 1u64 << 32 }));
    }

    fn arm(c: &mut Cpu) {
        arm_fakes(c);
        hook(0x003b_3d00, real_entry_name);
        hook(0x0041_65a8, compare_names);
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = fakes::machine(c, seed, 0x6e11_000c_0000_0000 ^ entry as u64, 0);
        c.pc = entry;
        fill(c, &mut r, BASE, 0x10000);
        c.bus.write32(ENTRY, entry);
        c.bus.write32(SEED, seed);
        c.bus.write32(COUNTER, 0);
        c.bus.write32(FILE_CALLS, 0);
        c.bus.write32(FREE_CALLS, 0);
        c.bus.write32(LOOKUP_CALLS, 0);
        arm(c);
        r
    }

    fn setup_graphics(c: &mut Cpu, seed: u32) {
        crate::difftest::elf_image(c);
        for (slot, target) in [
            (ADD_TEXTURE_SLOT, ADD_TEXTURE),
            (REMOVE_TEXTURE_SLOT, REMOVE_TEXTURE),
            (PURGE_TEXTURES_SLOT, PURGE_TEXTURES),
        ] {
            // The shipped graphics table's method, which the typed code names.
            c.bus.write32(GRAPHICS_REAL_TABLE + slot + 4, target);
            for (table, extra) in [(TABLE_A, 0), (TABLE_B, 1)] {
                let delta = [-0x20i16, 0, 0x14][(seed + extra) as usize % 3];
                c.bus.write16(table + slot, delta as u16);
                c.bus.write16(table + slot + 2, 0);
                c.bus.write32(table + slot + 4, target);
            }
        }
        c.bus.write32(GRAPHICS_A + GRAPHICS_VTABLE, TABLE_A);
        c.bus.write32(GRAPHICS_B + GRAPHICS_VTABLE, TABLE_B);
        let global = fx_graphics_global(c);
        c.bus.write32(global, GRAPHICS_A);
    }

    fn setup_engine(c: &mut Cpu, seed: u32) {
        crate::difftest::elf_image(c);
        for (index, (table, real_table, target)) in [
            (RESOURCE_TABLE, RESOURCE_REAL_TABLE, RESOURCE_DTOR),
            (ATTRIBUTES_TABLE, ATTRIBUTES_REAL_TABLE, ATTRIBUTES_DTOR),
            (STRINGS_TABLE, STRINGS_REAL_TABLE, STRINGS_DTOR),
        ]
        .into_iter()
        .enumerate()
        {
            // The shipped class table's destructor, which the typed code names.
            c.bus.write32(real_table + DESTRUCTOR_SLOT + 4, target);
            let delta = [-0x10i16, 0, 0x18][(seed as usize + index) % 3];
            c.bus.write16(table + DESTRUCTOR_SLOT, delta as u16);
            c.bus.write16(table + DESTRUCTOR_SLOT + 2, 0);
            c.bus.write32(table + DESTRUCTOR_SLOT + 4, target);
        }
        c.bus.write32(RESOURCE + RESOURCE_VTABLE, RESOURCE_TABLE);
        for attributes in [ATTRIBUTES, NEXT_ATTRIBUTES] {
            c.bus
                .write32(attributes + ATTRIBUTES_VTABLE, ATTRIBUTES_TABLE);
        }
        for strings in [STRINGS, NEXT_STRINGS] {
            c.bus.write32(strings + STRINGS_VTABLE, STRINGS_TABLE);
        }
        for (bit, field, pointer) in [
            (0, ENGINE_RESOURCE, RESOURCE),
            (1, ENGINE_BANK, BANK),
            (2, ENGINE_ATTRIBUTES, ATTRIBUTES),
            (3, ENGINE_STRINGS, STRINGS),
        ] {
            c.bus.write32(
                OBJECT + field,
                if seed & (1 << bit) != 0 { pointer } else { 0 },
            );
        }
    }

    fn new_init_previews(c: &mut Cpu) {
        fe_module_init_rider_previews_a(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    // Both constructors, their order, volatile/FPU clobbers, pointer arithmetic
    // narrowing after the first call, and the original whole-register result.
    #[test]
    fn fe_module_init_rider_previews_boundary() {
        fakes::boundary(new_init_previews, 16, &|c, seed| {
            setup(c, seed, 0x001a_03c0);
            c.g[A0][0] = wide_pointer(OBJECT, seed);
        });
    }

    // Unconditional unload, null/non-null arrays, reverse destruction, and
    // deletion bit clear/set including noncanonical whole-register flags.
    #[test]
    fn fe_module_destroy_rider_previews_boundary() {
        fakes::boundary(fe_module_destroy_rider_previews_a, 24, &|c, seed| {
            setup(c, seed, 0x001a_0420);
            c.g[A0][0] = if seed % 3 == 0 { 0 } else { OBJECT as u64 };
            c.g[A1][0] = [0, 1, 2, 3, 1u64 << 32, (1u64 << 32) | 1][seed as usize % 6];
        });
    }

    fn new_fx_ctor(c: &mut Cpu) {
        fx_loader_ctor_a(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    // One/two files (including high-word-only particles_only), hits in either
    // file and misses; all 81 shapes and ten character slots; wide/truncated
    // results, consumed t0/t1, signed vtable deltas, singleton changes during
    // lookup, callback-clobbered arguments/FPU values, and post-free live reads.
    #[test]
    fn fx_loader_ctor_boundary() {
        fakes::boundary(new_fx_ctor, 24, &|c, seed| {
            setup(c, seed, 0x002d_bd10);
            setup_graphics(c, seed);
            c.g[A0][0] = wide_pointer(OBJECT, seed);
            c.g[A1][0] = [0, 1, 0, 1u64 << 32][seed as usize % 4];
        });
    }

    // Empty, full, alternating and last-only maps; zero and negative live
    // handles; callbacks changing the next slot and the next virtual table;
    // both deletion branches and the final skipped/live a1 continuation.
    #[test]
    fn fx_loader_dtor_boundary() {
        fakes::boundary(fx_loader_dtor_a, 32, &|c, seed| {
            setup(c, seed, 0x002d_bee0);
            setup_graphics(c, seed);
            c.bus.write32(MAP_OWNER, GRAPHICS_A);
            for index in 0..EFFECT_TEXTURE_COUNT {
                let live = match seed % 4 {
                    0 => false,
                    1 => true,
                    2 => index & 1 == 0,
                    _ => index == EFFECT_TEXTURE_COUNT - 1,
                };
                let handle = if !live {
                    u32::MAX
                } else if index == 0 {
                    0
                } else {
                    0x8000_0000 + index * 7
                };
                c.bus
                    .write32(GRAPHICS_A + EFFECT_TEXTURE_MAP + index * 4, handle);
            }
            c.g[A0][0] = wide_pointer(OBJECT, seed);
            c.g[A1][0] = [0, 1, 2, (1u64 << 32) | 3][(seed / 4) as usize % 4];
        });
    }

    fn new_free_all_textures(c: &mut Cpu) {
        graphics_man_free_all_textures_a(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    // The genuine purge implementation target; positive/zero/negative this
    // deltas, live extra arguments/FPU journals and all 64 returned bits.
    #[test]
    fn graphics_man_free_all_textures_boundary() {
        fakes::boundary(new_free_all_textures, 16, &|c, seed| {
            setup(c, seed, 0x0036_a020);
            setup_graphics(c, seed);
            let graphics = if seed & 1 == 0 {
                GRAPHICS_A
            } else {
                GRAPHICS_B
            };
            c.bus.write32(MAP_OWNER, graphics);
            c.g[A0][0] = wide_pointer(graphics, seed);
        });
    }

    // Every combination of four nullable resources, both deletion branches,
    // real class destructor targets with signed deltas, wide this/flags, and
    // callbacks that replace or null later resources before their live loads.
    #[test]
    fn ui_engine_dtor_boundary() {
        fakes::boundary(ui_engine_dtor_a, 64, &|c, seed| {
            setup(c, seed, 0x0039_7b70);
            setup_engine(c, seed);
            c.g[A0][0] = wide_pointer(OBJECT, seed);
            c.g[A1][0] = [0, 1, 1u64 << 32, (1u64 << 32) | 3][(seed / 16) as usize % 4];
        });
    }

    fn new_entry_name(c: &mut Cpu) {
        shps_get_entry_name_a(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    // Empty and populated tables, first/last/out-of-range indices, unsigned
    // whole-register index/count comparisons (including negative counts),
    // all output alignments, aliased header writes, and the whole out result.
    #[test]
    fn shps_get_entry_name_boundary() {
        fakes::boundary_mapped(
            new_entry_name,
            64,
            &|c, seed| {
                let mut r = setup(c, seed, 0x003b_3d00);
                let (count, index) = match seed % 8 {
                    0 => (0, 0),
                    1 => (3, 0),
                    2 => (3, 2),
                    3 => (3, 3),
                    4 => (3, (1u64 << 32) | 1),
                    5 => (u32::MAX, (1u64 << 32) | 1),
                    6 => (u32::MAX, u64::MAX),
                    _ => (3, u64::MAX),
                };
                c.bus.write32(OBJECT + SHPS_COUNT, count);
                for entry in 0..4 {
                    c.bus.write32(
                        OBJECT + SHPS_ENTRIES + entry * SHPS_ENTRY_BYTES,
                        r.next_u32(),
                    );
                }
                let out = if seed < 32 {
                    OBJECT + 0x200
                } else {
                    OBJECT + SHPS_COUNT
                } + (seed / 8) % 4;
                c.g[A0][0] = wide_pointer(OBJECT, seed);
                c.g[A1][0] = index;
                c.g[A2][0] = wide_pointer(out, seed.wrapping_add(1));
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn new_find_entry(c: &mut Cpu) {
        shps_find_entry_by_name_a(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn find_entry_map(c: &mut Cpu, call: &[u64; 7]) -> Map {
        if call[0] == GET_ENTRY_NAME as u64 || (call[0] == STRCMP as u64 && stack_name(call[1])) {
            // These real leaves only communicate through the obsolete
            // four-byte-plus-NUL buffer. Keep every other raw call journal.
            Map::Drop(0)
        } else {
            fakes::kernel_map(c, call)
        }
    }

    fn write_name(c: &mut Cpu, address: u32, bytes: &[u8]) {
        for (index, &byte) in bytes.iter().enumerate() {
            c.bus.write8(address + index as u32, byte);
        }
        c.bus.write8(address + bytes.len() as u32, 0);
    }

    // Empty/negative counts, every long/short-name combination, first/middle/
    // last matches and misses, embedded NUL/high bytes, a live count changed
    // by lookup, offsets changed by both callbacks, wide long/query pointers
    // and a strcmp inequality present only in v0's high word. The old short
    // name and strcmp leaves actually run, proving the Rust-owned short copy.
    #[test]
    fn shps_find_entry_by_name_boundary() {
        fakes::boundary_mapped(
            new_find_entry,
            48,
            &|c, seed| {
                setup(c, seed, FIND_ENTRY);
                let case = seed % 6;
                let count = match case {
                    0 => 0,
                    1 => u32::MAX,
                    _ => 3,
                };
                let mask = seed / 6;
                c.bus.write32(OBJECT + SHPS_COUNT, count);
                c.bus.write32(LONG_MASK, mask);
                let short = [*b"ONE1", [b'T', b'W', 0, b'Q'], [0x80, b'X', 0xff, b'Z']];
                let long: [&[u8]; 3] = [b"LONG-A", b"\x80B\xffC", b"LONG-C"];
                for index in 0..3 {
                    let entry = OBJECT + SHPS_ENTRIES + index * SHPS_ENTRY_BYTES;
                    c.bus
                        .write32(entry, u32::from_le_bytes(short[index as usize]));
                    c.bus
                        .write32(entry + SHPS_ENTRY_OFFSET, 0x400 + index * 0x100);
                    write_name(c, LONG_NAMES + index * 0x20, long[index as usize]);
                }
                if (2..=4).contains(&case) {
                    let index = case - 2;
                    if mask & (1 << index) != 0 {
                        write_name(c, QUERY, long[index as usize]);
                    } else if seed >= 24 {
                        write_name(c, QUERY, b"");
                    } else {
                        write_name(c, QUERY, &short[index as usize]);
                    }
                } else {
                    write_name(c, QUERY, b"not-present");
                }
                c.g[A0][0] = wide_pointer(OBJECT, seed);
                c.g[A1][0] = wide_pointer(QUERY, seed + 1);
                c.g[A2][0] = 0x1234_5678_89ab_cdef;
                c.g[A3][0] = 0xfedc_ba98_7654_3210;
            },
            find_entry_map,
            &[],
        );
    }
}
