//! `uiengine` (user interface), native list `list-n28-ui-uiengine-1`.
//!
//! The UI engine (`cUIEngine`), the font set (`cUIFontSet`), the UI group node walkers
//! (`cUIGroup`), the icon and list-box loaders and their list walks. Guest objects stay in RAM
//! where the register-level code still reads them, through the named offsets below.
//!
//! Calls into code that is still register-level stay `gcall`s/`call_guest`s by address, so the
//! call logs match the generated twins'. Whole 64-bit values the old body tests or forwards are
//! kept whole (`call_guest` returns full `v0` and takes whole lanes); 32-bit pointer arithmetic
//! is wrapped as the MIPS `addu`/`sx` sequences do. Floats that reach guest memory (`UIIcon_Load`
//! size, `UIListBox_Load` colour) or a call argument (`cUIGroup_Render`) use the PS2 FPU helpers
//! (`FpuF32`), matching `cvt.s.w`/`mul.s`/`add.s` exactly.
//!
//! Not reproduced on purpose: cycle charges, event delivery on the loops' back edges, the old
//! stack frames and saved registers, and stale argument registers a callee ignores. The
//! old-body `cUIGroup` walkers are dispatcher-shaped only because of the events they deliver;
//! the native bodies are plain loops. Kernel services: none. No function is held out.

use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

/// Host hook around one child's render (`menu_layout::part` + `menu_flakes::icon`
/// in `ssx3-game`): the returned guard lives while the child draws.
pub type GroupChildHook = fn(&mut Cpu, u32, f32, f32) -> Box<dyn std::any::Any>;

static GROUP_CHILD_HOOK: std::sync::OnceLock<GroupChildHook> = std::sync::OnceLock::new();

/// Installs the [`GroupChildHook`] (once; later calls are ignored).
pub fn set_group_child_hook(hook: GroupChildHook) {
    let _ = GROUP_CHILD_HOOK.set(hook);
}

// --- Guest functions still called by address. --------------------------------------------------

/// `UIList_ctor(list)`.
const LIST_CTOR: u32 = 0x0039_77e8;
/// `UIList_First(list)`.
const LIST_FIRST: u32 = 0x0039_7840;
/// `UIListNode_IsSentinel(node)`.
const LIST_NODE_IS_SENTINEL: u32 = 0x0039_7718;
/// `UIList_AcceptVisitor(list, functor)`.
const LIST_ACCEPT_VISITOR: u32 = 0x0039_79f8;
/// `UIStateMgr_RenderStub(stateMgr)`.
const STATE_MGR_RENDER_STUB: u32 = 0x0039_eca8;
/// `UIEngine_StoreWord(dst, val)`.
const UI_ENGINE_STORE_WORD: u32 = 0x0039_7138;
/// `UIEngine_LoadTextures(bank, id, data)` (`cUITextureBank_setData`).
const UI_ENGINE_LOAD_TEXTURES: u32 = 0x0039_8138;
/// `sprintf(buf, fmt, id)`.
const SPRINTF: u32 = 0x0041_7828;
/// `FILE_load(name, flags)`.
const FILE_LOAD: u32 = 0x003e_18c8;
/// `UIFont dtor(font, 3)`.
const FONT_DTOR: u32 = 0x0039_16c0;
/// `UIObject_Load(obj, data)`.
const UI_OBJECT_LOAD: u32 = 0x0039_fe00;
/// `UIObject_FindById(obj, id)`.
const UI_OBJECT_FIND_BY_ID: u32 = 0x0039_ff60;
/// `UIObject_GetStateData(obj)`.
const UI_OBJECT_GET_STATE_DATA: u32 = 0x0039_ff50;
/// `UIObject_UpdateAnim(obj, event)`.
const UI_OBJECT_UPDATE_ANIM: u32 = 0x003a_0000;
/// `UITextureSet_Find(set, id)`.
const TEXTURE_SET_FIND: u32 = 0x0039_8380;
/// `cMemMan_free(ptr)`.
const MEM_FREE: u32 = 0x0031_7e98;
/// `operator delete(ptr)`.
const OPERATOR_DELETE: u32 = 0x0031_7e50;
/// `operator new(size, tag, flags, d)` (`operator_new__FUi`).
const OPERATOR_NEW_UI: u32 = 0x0031_7e30;
/// `USTR_length(str)`.
const USTR_LENGTH: u32 = 0x003d_bca0;
/// `USTR_copy(dst, src)`.
const USTR_COPY: u32 = 0x003d_be20;
/// `UIListBox_SetItemWideString(listbox, index, str)`.
const LIST_BOX_SET_ITEM_WIDE_STRING: u32 = 0x0039_9d80;

// --- Guest data and layouts. -------------------------------------------------------------------

/// `cUIEngine` header words cleared by the constructor (`+0x0`..`+0x14`).
const ENGINE_HEADER: [u32; 6] = [0x0, 0x4, 0x8, 0xc, 0x10, 0x14];
/// The engine's loaded package handle (`cUIEngine::mFile` at `+0x4`).
const ENGINE_FILE: u32 = 0x4;
/// The embedded first `UIList` (`cUIEngine::mStateStack` at `+0x18`).
const ENGINE_LIST_A: u32 = 0x18;
/// The embedded second `UIList` (`cUIEngine::mTextureBank`'s lists at `+0x34`).
const ENGINE_LIST_B: u32 = 0x34;
/// The font-set store word (`+0x50`).
const ENGINE_FONT_SET: u32 = 0x50;
/// The engine self-links at `+0x54` and `+0x6c`.
const ENGINE_SELF_LINKS: [u32; 2] = [0x54, 0x6c];
/// The engine tail pointers cleared by the constructor (`+0x58`..`+0x68`).
const ENGINE_TAIL: [u32; 5] = [0x58, 0x5c, 0x60, 0x64, 0x68];
/// The texture bank embedded at `+0x58`.
const ENGINE_TEXTURE_BANK: u32 = 0x58;
/// `UIEngine::RenderStateMgr` target offset (`+0x18`).
const ENGINE_STATE_MGR: u32 = 0x18;
/// The `sprintf` format string `D_004A4770`.
const LOAD_FORMAT: u32 = 0x004a_4770;
/// The font-set layout: count byte at `+0x34`, first entry at `+0x4`, stride `0xc`.
const FONT_COUNT: u32 = 0x34;
const FONT_ENTRIES: u32 = 0x4;
const FONT_ENTRY_STRIDE: u32 = 0xc;
const FONT_ENTRY_KEY: u32 = 0x0;
const FONT_ENTRY_A: u32 = 0x4;
const FONT_ENTRY_VALUE: u32 = 0x8;
/// `cUIFontSet` capacity for `AddFont`.
const FONT_CAPACITY: i64 = 4;
/// The font-pack data used by `UIListBox_SetItemWideString`.
const WIDE_STRING_TAG: u32 = 0x0049_3dc0;

/// The renderer global (`gp - 0x854`) and its vtable field (`+0x10d8`), slot 0x190.
const RENDERER_GP_BACK: u32 = 0x854;
const RENDERER_VTABLE: u32 = 0x10d8;
const RENDERER_RELEASE_SLOT: u32 = 0x190;

/// `cUIObject` common fields: vtable pointer at `+0x8`, flags word at `+0x14`, id at `+0x38`,
/// scene at `+0x5c`, children list at `+0x74`, vtable pointer for the list-box slot at `+0x8`.
const OBJ_VTABLE: u32 = 0x8;
const OBJ_FLAGS14: u32 = 0x14;
#[cfg(test)]
#[cfg(test)]
const OBJ_ID: u32 = 0x38;
const OBJ_SCENE: u32 = 0x5c;
const OBJ_CHILDREN: u32 = 0x74;
const OBJ_FLAGS74: u32 = 0x74;
/// The scene's render object (`scene + 0xd0`), its texture-bank pointer (`+0x10`) and state data.
const SCENE_RENDER_OBJ: u32 = 0xd0;
const RENDER_OBJ_IFACE: u32 = 0x10;
const IFACE_STATE_DATA: u32 = 0x10;
const TEXTURE_BANK: u32 = 0x58;
/// `cUIStateData` (at `iface + 0x10`): entry table at `+0x8`.
const STATE_DATA_TABLE: u32 = 0x8;
/// The localisation object (vtable at `+4`, slot 4 at `+0x20`: `getStringByHash`).
const LOCALE_VTABLE: u32 = 0x4;
const LOCALE_STRING_SLOT: u32 = 0x20;
/// The list-box layout: entries at `+0x98` (stride `0x14`), wide strings at `+0x9c`, count at
/// `+0x318`, mode/tint bits at `+0x74`, colour at `+0x78`.
const LIST_BOX_ENTRIES: u32 = 0x98;
const LIST_BOX_STRING_TABLE: u32 = 0x9c;
const LIST_BOX_COUNT: u32 = 0x318;
const LIST_BOX_ENTRY_STRIDE: u32 = 0x14;
const LIST_BOX_ENTRY_ID: u32 = 0x0;
const LIST_BOX_MODE_FLAGS: u32 = 0x74;
const LIST_BOX_COLOR: u32 = 0x78;
const LIST_BOX_COLOR_OFFSETS: u32 = 0x24;
const LIST_BOX_VIS: u32 = 0x22;
/// The icon layout: clip/align flags at `+0x74`, item at `+0x7c`, size at `+0x80`.
const ICON_FLAGS: u32 = 0x74;
const ICON_ITEM: u32 = 0x7c;
const ICON_SIZE: u32 = 0x80;
const ICON_DATA_ALIGN: u32 = 0x20;
const ICON_DATA_ID: u32 = 0x24;
const ICON_DATA_W: u32 = 0x28;
const ICON_DATA_H: u32 = 0x2a;

/// Vtable slots (byte offsets into the vtable record `{i16 delta; i16; u32 fn}`).
const VT_FIND_BY_ID: u32 = 0x70;
const VT_REFRESH_TEXT: u32 = 0x80;
const VT_RENDER_2D: u32 = 0x88;
const VT_RENDER_3D: u32 = 0x90;
const VT_UPDATE_ANIM: u32 = 0x98;
const VT_LIST_BOX_VISIBLE: u32 = 0xb8;
const VT_RELAYOUT: u32 = 0x28;

/// The functor vtables written by `cUIGroup_SetFocus` on its stack.
const FOCUS_FUNCTOR_VT_A: u32 = 0x0049_4b98;
const FOCUS_FUNCTOR_VT_B: u32 = 0x0049_4ce8;
/// `UIObject_UpdateAnim` event mask.
const EVENT_MASK: u64 = 0xffff;
/// `FpuF32` constants read from the game's global data.
const GP_SCALE_ICON: u32 = 0x2548;
const GP_SCALE_COLOR: u32 = 0x2544;
/// `cUIGroup` group position.
const GROUP_POS_X: u32 = 0x44;
const GROUP_POS_Y: u32 = 0x48;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`, unset lanes zeroed)
/// and answer its whole 64-bit `v0`.
fn call_guest(c: &mut Cpu, target: u32, args: &[u64]) -> R<u64> {
    let regs = [A0, A1, A2, A3, T0, T1, T2, T3];
    for (i, r) in regs.into_iter().enumerate() {
        c.g[r][0] = args.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// `sx(addr)` as a whole argument word for a pointer computed in 32 bits.
fn addr_arg(addr: u32) -> u64 {
    sx(addr) as u64
}

/// A `FpuF32` read from guest memory (`lwc1` bit pattern).
fn rdf(c: &mut Cpu, addr: u32) -> FpuF32 {
    FpuF32(c.bus.read32(addr))
}

/// A global loaded relative to `gp` (`gp - back`).
fn gp_back(c: &mut Cpu, back: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(back)
}

// --- UIEngine_ctor. ----------------------------------------------------------------------------

/// `UIEngine* UIEngine_ctor(UIEngine* self)` (0x397b08): clear the engine header, construct both
/// UI lists (`+0x18`, `+0x34`) and clear the tail pointers, returning `self`.
pub fn ui_engine_ctor(c: &mut Cpu, this: u64) -> R<u64> {
    let p = this as u32;
    for off in ENGINE_HEADER {
        c.sw(p.wrapping_add(off), 0);
    }
    call_guest(c, LIST_CTOR, &[addr_arg(p.wrapping_add(ENGINE_LIST_A))])?;
    call_guest(c, LIST_CTOR, &[addr_arg(p.wrapping_add(ENGINE_LIST_B))])?;
    for off in ENGINE_TAIL {
        c.sw(p.wrapping_add(off), 0);
    }
    for off in ENGINE_SELF_LINKS {
        c.sw(p.wrapping_add(off), this);
    }
    Ok(this)
}

fn a_ui_engine_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = crate::abi::arg64(c, 0);
    let r = ui_engine_ctor(c, this);
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// `int UIEngine_LoadPackage(engine, name)` (0x397c40): format the package name into the frame's
/// name buffer, load the file, store its handle at `+0x4`, store the font-set word at `+0x50`
/// and hand the texture data at `+0x58` to `UIEngine_LoadTextures`. Answers 1.
pub fn ui_engine_load_package(c: &mut Cpu, this: u32, name: u64) -> R<u32> {
    // The name buffer `sprintf` fills and `File_Load` reads, at the old frame's size.
    lend(c, 0x70, |c, buf| {
        call_guest(c, SPRINTF, &[addr_arg(buf), addr_arg(LOAD_FORMAT), name])?;
        let file = call_guest(c, FILE_LOAD, &[addr_arg(buf), 0])? as u32;
        c.sw(this.wrapping_add(ENGINE_FILE), file as u64);
        let file_off = c.lw(file.wrapping_add(0x8)) as u32;
        call_guest(
            c,
            UI_ENGINE_STORE_WORD,
            &[
                addr_arg(this.wrapping_add(ENGINE_FONT_SET)),
                addr_arg(file.wrapping_add(file_off)),
            ],
        )?;
        let file = c.lw(this.wrapping_add(ENGINE_FILE)) as u32;
        let tex_off = c.lw(file.wrapping_add(0x10)) as u32;
        call_guest(
            c,
            UI_ENGINE_LOAD_TEXTURES,
            &[
                addr_arg(this.wrapping_add(ENGINE_TEXTURE_BANK)),
                name,
                addr_arg(file.wrapping_add(tex_off)),
            ],
        )?;
        Ok(1)
    })
}

fn a_ui_engine_load_package(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = crate::abi::arg(c, 0);
    let name = crate::abi::arg64(c, 1);
    let r = ui_engine_load_package(c, this, name);
    if let Ok(v) = r {
        crate::abi::set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// `void UIEngine_RenderStateMgr(UIEngine* self)` (0x398018): render the state manager at `+0x18`.
pub fn ui_engine_render_state_mgr(c: &mut Cpu, this: u32) -> R<()> {
    call_guest(
        c,
        STATE_MGR_RENDER_STUB,
        &[addr_arg(this.wrapping_add(ENGINE_STATE_MGR))],
    )?;
    Ok(())
}

fn a_ui_engine_render_state_mgr(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = crate::abi::arg(c, 0);
    let r = ui_engine_render_state_mgr(c, this);
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// `void UIEngine_TextureSet_dtor(this, flags)` (0x398078): release every texture of the set
/// through the renderer's vtable slot 0x190, free the two arrays, and delete the set when the
/// flag bit 0 is set.
pub fn ui_engine_texture_set_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    let p = this as u32;
    let count = c.lw(p.wrapping_add(0x8)) as i64;
    if count > 0 {
        let mut i: i64 = 0;
        loop {
            let gp = gp_back(c, RENDERER_GP_BACK);
            let renderer = c.lw(gp) as u32;
            let vt = c.lw(renderer.wrapping_add(RENDERER_VTABLE)) as u32;
            let delta = c.lh(vt.wrapping_add(RENDERER_RELEASE_SLOT)) as u32;
            let func = c.lw(vt.wrapping_add(RENDERER_RELEASE_SLOT + 4)) as u32;
            let arr = c.lw(p.wrapping_add(0x4)) as u32;
            let tex = c.lw(arr.wrapping_add((i as u32).wrapping_mul(4)));
            call_guest(
                c,
                func,
                &[
                    addr_arg(renderer.wrapping_add(delta)),
                    sx(tex as u32) as u64,
                ],
            )?;
            let count = c.lw(p.wrapping_add(0x8)) as i64;
            i = i.wrapping_add(1);
            if i >= count {
                break;
            }
        }
    }
    let first = c.lw(p.wrapping_add(0x4)) as u32;
    if first != 0 {
        call_guest(c, MEM_FREE, &[addr_arg(first)])?;
    }
    let second = c.lw(p.wrapping_add(0xc)) as u32;
    if second != 0 {
        call_guest(c, MEM_FREE, &[addr_arg(second)])?;
    }
    if flags & 1 != 0 {
        call_guest(c, OPERATOR_DELETE, &[this])?;
    }
    Ok(())
}

fn a_ui_engine_texture_set_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = crate::abi::arg64(c, 0);
    let flags = crate::abi::arg64(c, 1);
    let r = ui_engine_texture_set_dtor(c, this, flags);
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// `int UIFontSet_FindFont(bank, key)` (0x3983f0): linear search of the count at `+0x34` over the
/// 0xc-byte entries at `+0x4`; answers the `+8` value of the entry whose key (`+0`) equals `key`
/// (whole 64-bit compare against the sign-extended word), or 0.
pub fn ui_font_set_find_font(c: &mut Cpu, bank: u32, key: u64) -> u32 {
    let count = c.lb(bank.wrapping_add(FONT_COUNT)) as i64;
    if count <= 0 {
        return 0;
    }
    let mut entry = bank.wrapping_add(FONT_ENTRIES);
    let mut i: i64 = 0;
    while i < count {
        if c.lw(entry.wrapping_add(FONT_ENTRY_KEY)) == key {
            return c.lw(entry.wrapping_add(FONT_ENTRY_VALUE)) as u32;
        }
        entry = entry.wrapping_add(FONT_ENTRY_STRIDE);
        i += 1;
    }
    0
}

fn a_ui_font_set_find_font(c: &mut Cpu) {
    let bank = crate::abi::arg(c, 0);
    let key = crate::abi::arg64(c, 1);
    let v = ui_font_set_find_font(c, bank, key);
    crate::abi::set_ret(c, v);
    crate::abi::ret(c);
}

/// `void UIFontSet_FreeFonts(bank)` (0x398438): destroy each non-null font (`+8`, flag 3) and
/// clear its entry, then clear the count byte.
pub fn ui_font_set_free_fonts(c: &mut Cpu, bank: u32) -> R<()> {
    let count = c.lb(bank.wrapping_add(FONT_COUNT)) as i64;
    if count > 0 {
        let mut entry = bank.wrapping_add(FONT_ENTRIES);
        let mut i: i64 = 0;
        loop {
            let font = c.lw(entry.wrapping_add(FONT_ENTRY_VALUE)) as u32;
            if font != 0 {
                call_guest(c, FONT_DTOR, &[addr_arg(font), 3])?;
            }
            c.sw(entry.wrapping_add(FONT_ENTRY_A), 0);
            c.sw(entry.wrapping_add(FONT_ENTRY_KEY), 0);
            i += 1;
            entry = entry.wrapping_add(FONT_ENTRY_STRIDE);
            let count = c.lb(bank.wrapping_add(FONT_COUNT)) as i64;
            if i >= count {
                break;
            }
        }
    }
    c.sb(bank.wrapping_add(FONT_COUNT), 0);
    Ok(())
}

fn a_ui_font_set_free_fonts(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let bank = crate::abi::arg(c, 0);
    let r = ui_font_set_free_fonts(c, bank);
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// `void UIFontSet_AddFont(bank, index, name, key)` (0x3984b0): while the signed count byte is
/// below 4, store `name` at entry `+8` and `key` at entry `+4` for `index * 0xc`, bumping the
/// count (zero-extended byte increment, stored back as a byte).
pub fn uifont_set_add_font(c: &mut Cpu, bank: u32, index: u32, name: u32, key: u32) {
    let count = c.lb(bank.wrapping_add(FONT_COUNT)) as i64;
    if count < FONT_CAPACITY {
        let entry = bank.wrapping_add(index.wrapping_mul(FONT_ENTRY_STRIDE));
        c.sw(entry.wrapping_add(FONT_ENTRY_VALUE), name as u64);
        c.sw(entry.wrapping_add(FONT_ENTRY_A), key as u64);
        let count = c.lbu(bank.wrapping_add(FONT_COUNT)) as u32;
        c.sb(bank.wrapping_add(FONT_COUNT), count.wrapping_add(1) as u64);
    }
}

fn a_uifont_set_add_font(c: &mut Cpu) {
    let bank = crate::abi::arg(c, 0);
    let index = crate::abi::arg(c, 1);
    let name = crate::abi::arg(c, 2);
    let key = crate::abi::arg(c, 3);
    uifont_set_add_font(c, bank, index, name, key);
    crate::abi::ret(c);
}

/// `void cUIGroup_SetFocus(group, on)` (0x398638): run the accept-visitor over the group's list
/// with a `{vt A, on}` functor, then set or clear bit 4 of the group's flags (`+0x14`) from
/// `on != 0` (whole 64-bit unsigned compare).
pub fn cui_group_set_focus(c: &mut Cpu, this: u32, on: u64) -> R<()> {
    // The functor the visitor is handed.
    lend(c, 0x10, |c, buf| {
        c.sw(buf, FOCUS_FUNCTOR_VT_A as u64);
        c.sw(buf.wrapping_add(4), on as u32 as u64);
        call_guest(
            c,
            LIST_ACCEPT_VISITOR,
            &[addr_arg(this.wrapping_add(OBJ_CHILDREN)), addr_arg(buf)],
        )?;
        c.sw(buf, FOCUS_FUNCTOR_VT_B as u64);
        let flags = c.lw(this.wrapping_add(OBJ_FLAGS14)) as u32;
        let bit = if on != 0 { 0x10u32 } else { 0 };
        c.sw(
            this.wrapping_add(OBJ_FLAGS14),
            ((flags & !0x10) | bit) as u64,
        );
        Ok(())
    })
}

fn a_cui_group_set_focus(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = crate::abi::arg(c, 0);
    let on = crate::abi::arg64(c, 1);
    let r = cui_group_set_focus(c, this, on);
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// `UIObject* cUIGroup_FindById(group, id)` (0x3986b0): the group itself when the base
/// `UIObject_FindById` answers non-null; otherwise each child node's slot 0x70 method's answer,
/// or 0 at the sentinel.
pub fn c_ui_group_find_by_id(c: &mut Cpu, this: u64, id: u64) -> R<u64> {
    let p = this as u32;
    let found = call_guest(c, UI_OBJECT_FIND_BY_ID, &[this, id])?;
    if found != 0 {
        return Ok(this);
    }
    let mut node = call_guest(c, LIST_FIRST, &[addr_arg(p.wrapping_add(OBJ_CHILDREN))])?;
    if node == 0 {
        return Ok(0);
    }
    let mut vt = c.lw((node as u32).wrapping_add(OBJ_VTABLE)) as u32;
    loop {
        let delta = c.lh(vt.wrapping_add(VT_FIND_BY_ID)) as u32;
        let func = c.lw(vt.wrapping_add(VT_FIND_BY_ID + 4)) as u32;
        let this_arg = addr_arg((node as u32).wrapping_add(delta));
        let r = call_guest(c, func, &[this_arg, id])?;
        if r != 0 {
            return Ok(r);
        }
        node = c.lw((node as u32).wrapping_add(0x4));
        let sentinel = call_guest(c, LIST_NODE_IS_SENTINEL, &[node])?;
        if sentinel != 0 {
            return Ok(0);
        }
        vt = c.lw((node as u32).wrapping_add(OBJ_VTABLE)) as u32;
    }
}

fn a_c_ui_group_find_by_id(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = crate::abi::arg64(c, 0);
    let id = crate::abi::arg64(c, 1);
    let r = c_ui_group_find_by_id(c, this, id);
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// `void cUIGroup_RefreshText(group)` (0x398738): call every child node's vtable slot 0x80
/// (`RefreshText`) with its adjusted `this`.
pub fn ui_group_refresh_text(c: &mut Cpu, this: u32) -> R<()> {
    let mut node = call_guest(c, LIST_FIRST, &[addr_arg(this.wrapping_add(OBJ_CHILDREN))])?;
    if node == 0 {
        return Ok(());
    }
    let mut vt = c.lw((node as u32).wrapping_add(OBJ_VTABLE)) as u32;
    loop {
        let delta = c.lh(vt.wrapping_add(VT_REFRESH_TEXT)) as u32;
        let func = c.lw(vt.wrapping_add(VT_REFRESH_TEXT + 4)) as u32;
        call_guest(c, func, &[addr_arg((node as u32).wrapping_add(delta))])?;
        node = c.lw((node as u32).wrapping_add(0x4));
        if call_guest(c, LIST_NODE_IS_SENTINEL, &[node])? != 0 {
            return Ok(());
        }
        vt = c.lw((node as u32).wrapping_add(OBJ_VTABLE)) as u32;
    }
}

fn a_ui_group_refresh_text(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = crate::abi::arg(c, 0);
    let r = ui_group_refresh_text(c, this);
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// `void cUIGroup_v18(group, arg)` (0x3987f8): call the vtable slot 0x90 (`render3D`) of every
/// child node with `(this, arg)`.
pub fn c_ui_group_v18(c: &mut Cpu, this: u32, arg: u64) -> R<()> {
    let mut node = call_guest(c, LIST_FIRST, &[addr_arg(this.wrapping_add(OBJ_CHILDREN))])?;
    if node == 0 {
        return Ok(());
    }
    loop {
        if call_guest(c, LIST_NODE_IS_SENTINEL, &[node])? != 0 {
            return Ok(());
        }
        let vt = c.lw((node as u32).wrapping_add(OBJ_VTABLE)) as u32;
        let delta = c.lh(vt.wrapping_add(VT_RENDER_3D)) as u32;
        let func = c.lw(vt.wrapping_add(VT_RENDER_3D + 4)) as u32;
        call_guest(c, func, &[addr_arg((node as u32).wrapping_add(delta)), arg])?;
        node = c.lw((node as u32).wrapping_add(0x4));
    }
}

fn a_c_ui_group_v18(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = crate::abi::arg(c, 0);
    let arg = crate::abi::arg64(c, 1);
    let r = c_ui_group_v18(c, this, arg);
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// `void cUIGroup_UpdateAnim(group, event)` (0x398910): dispatch the low 16 bits of `event` to
/// every child node's vtable slot 0x98, then call `UIObject_UpdateAnim(group, event)`.
pub fn c_ui_group_update_anim(c: &mut Cpu, this: u64, event: u64) -> R<()> {
    let ev = event & EVENT_MASK;
    let p = this as u32;
    let mut node = call_guest(c, LIST_FIRST, &[addr_arg(p.wrapping_add(OBJ_CHILDREN))])?;
    if node != 0 {
        loop {
            if call_guest(c, LIST_NODE_IS_SENTINEL, &[node])? != 0 {
                break;
            }
            let vt = c.lw((node as u32).wrapping_add(OBJ_VTABLE)) as u32;
            let delta = c.lh(vt.wrapping_add(VT_UPDATE_ANIM)) as u32;
            let func = c.lw(vt.wrapping_add(VT_UPDATE_ANIM + 4)) as u32;
            call_guest(c, func, &[addr_arg((node as u32).wrapping_add(delta)), ev])?;
            node = c.lw((node as u32).wrapping_add(0x4));
        }
    }
    call_guest(c, UI_OBJECT_UPDATE_ANIM, &[this, ev])?;
    Ok(())
}

fn a_c_ui_group_update_anim(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = crate::abi::arg64(c, 0);
    let event = crate::abi::arg64(c, 1);
    let r = c_ui_group_update_anim(c, this, event);
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// `void UIIcon_Load(icon, data)` (0x398998): load the shared UI object, copy the clip/align
/// flags from `data+0x20`, find `data+0x24` in the scene's texture set, and store the scaled
/// width/height (`data+0x28`/`data+0x2a` times `gp - 0x2548`) as an unaligned doubleword at
/// `icon+0x80`.
pub fn ui_icon_load(c: &mut Cpu, this: u64, data: u64) -> R<()> {
    let p = this as u32;
    let d = data as u32;
    call_guest(c, UI_OBJECT_LOAD, &[this, data])?;
    let word = c.lw(d.wrapping_add(ICON_DATA_ALIGN));
    let mut flags = c.lw(p.wrapping_add(ICON_FLAGS)) as u32;
    let scene = c.lw(p.wrapping_add(OBJ_SCENE)) as u32;
    let bit1 = ((word as u32) >> 1) & 2;
    flags = (flags & !2) | bit1;
    c.sw(p.wrapping_add(ICON_FLAGS), flags as u64);
    let align = (c.lbu(d.wrapping_add(ICON_DATA_ALIGN)) as u32 & 3) << 2;
    let flags = (flags & !0xc) | align;
    c.sw(p.wrapping_add(ICON_FLAGS), flags as u64);
    let mid = c.lw(scene.wrapping_add(SCENE_RENDER_OBJ)) as u32;
    let id = c.lw(d.wrapping_add(ICON_DATA_ID));
    let iface = c.lw(mid.wrapping_add(RENDER_OBJ_IFACE)) as u32;
    let bank = iface.wrapping_add(TEXTURE_BANK);
    let found = call_guest(c, TEXTURE_SET_FIND, &[addr_arg(bank), sx(id as u32) as u64])?;
    c.sw(p.wrapping_add(ICON_ITEM), found);
    let scale_at = gp_back(c, GP_SCALE_ICON);
    let scale = rdf(c, scale_at);
    let h = c.lhu(d.wrapping_add(ICON_DATA_H)) as u32;
    let w = c.lhu(d.wrapping_add(ICON_DATA_W)) as u32;
    let sh = FpuF32::from_i32(h as i32) * scale;
    let sw = FpuF32::from_i32(w as i32) * scale;
    let value = (sw.0 as u64) | ((sh.0 as u64) << 32);
    Addr(p.wrapping_add(ICON_SIZE)).write_u64_unaligned(c, value);
    Ok(())
}

fn a_ui_icon_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = crate::abi::arg64(c, 0);
    let data = crate::abi::arg64(c, 1);
    let r = ui_icon_load(c, this, data);
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// `void UIIcon_SetTexture(icon, id)` (0x399730): find the texture `id` in the scene's texture
/// set and store it at `icon+0x7c`.
pub fn ui_icon_set_texture(c: &mut Cpu, this: u32, id: u64) -> R<()> {
    let scene = c.lw(this.wrapping_add(OBJ_SCENE)) as u32;
    let mid = c.lw(scene.wrapping_add(SCENE_RENDER_OBJ)) as u32;
    let iface = c.lw(mid.wrapping_add(RENDER_OBJ_IFACE)) as u32;
    let bank = iface.wrapping_add(TEXTURE_BANK);
    let found = call_guest(c, TEXTURE_SET_FIND, &[addr_arg(bank), id])?;
    c.sw(this.wrapping_add(ICON_ITEM), found);
    Ok(())
}

fn a_ui_icon_set_texture(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = crate::abi::arg(c, 0);
    let id = crate::abi::arg64(c, 1);
    let r = ui_icon_set_texture(c, this, id);
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// `void UIListBox_Load(listbox, data)` (0x399820): load the shared UI object, copy the 2-bit
/// mode from `data+0x20`, call the list box's vtable slot 0xb8 with `data+0x22 & 1`, and when
/// bit 2 of `+0x74` is then set store the RGBA colour from `data+0x24..+0x27` times
/// `gp - 0x2544` at `+0x78`; finally set bit 7 of `+0x14`.
pub fn uilistbox_load(c: &mut Cpu, this: u64, data: u64) -> R<()> {
    let p = this as u32;
    let d = data as u32;
    call_guest(c, UI_OBJECT_LOAD, &[this, data])?;
    let mode = c.lbu(d.wrapping_add(ICON_DATA_ALIGN)) as u32 & 3;
    let flags = c.lw(p.wrapping_add(LIST_BOX_MODE_FLAGS)) as u32;
    let vt = c.lw(p.wrapping_add(OBJ_VTABLE)) as u32;
    c.sw(
        p.wrapping_add(LIST_BOX_MODE_FLAGS),
        ((flags & !3) | mode) as u64,
    );
    let delta = c.lh(vt.wrapping_add(VT_LIST_BOX_VISIBLE)) as u32;
    let vis = c.lhu(d.wrapping_add(LIST_BOX_VIS)) as u32 & 1;
    let func = c.lw(vt.wrapping_add(VT_LIST_BOX_VISIBLE + 4)) as u32;
    call_guest(c, func, &[addr_arg(p.wrapping_add(delta)), vis as u64])?;
    let flags = c.lw(p.wrapping_add(LIST_BOX_MODE_FLAGS)) as u32;
    if (flags >> 2) & 1 != 0 {
        let a = c.lbu(d.wrapping_add(LIST_BOX_COLOR_OFFSETS + 3)) as u32;
        let r = c.lbu(d.wrapping_add(LIST_BOX_COLOR_OFFSETS)) as u32;
        let g = c.lbu(d.wrapping_add(LIST_BOX_COLOR_OFFSETS + 1)) as u32;
        let b = c.lbu(d.wrapping_add(LIST_BOX_COLOR_OFFSETS + 2)) as u32;
        let scale_at = gp_back(c, GP_SCALE_COLOR);
        let scale = rdf(c, scale_at);
        let fa = FpuF32::from_i32(a as i32) * scale;
        let fr = FpuF32::from_i32(r as i32) * scale;
        let fg = FpuF32::from_i32(g as i32) * scale;
        let fb = FpuF32::from_i32(b as i32) * scale;
        let first = (fr.0 as u64) | ((fg.0 as u64) << 32);
        Addr(p.wrapping_add(LIST_BOX_COLOR)).write_u64_unaligned(c, first);
        let second = (fb.0 as u64) | ((fa.0 as u64) << 32);
        Addr(p.wrapping_add(LIST_BOX_COLOR + 8)).write_u64_unaligned(c, second);
    }
    let v = c.lw(p.wrapping_add(OBJ_FLAGS14));
    c.sw(p.wrapping_add(OBJ_FLAGS14), v | 0x80);
    Ok(())
}

fn a_uilistbox_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = crate::abi::arg64(c, 0);
    let data = crate::abi::arg64(c, 1);
    let r = uilistbox_load(c, this, data);
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// `int UIListBox_GetModeEntry(listbox)` (0x399920): the `+0xc` word of entry `mode + 1` in the
/// state data's entry table (`stateData + 8`), or 0 without state data.
pub fn ui_list_box_get_mode_entry(c: &mut Cpu, this: u64) -> R<u32> {
    let p = this as u32;
    let state = call_guest(c, UI_OBJECT_GET_STATE_DATA, &[this])?;
    if state == 0 {
        return Ok(0);
    }
    let mode_byte = c.lbu(p.wrapping_add(OBJ_FLAGS74));
    let table = c.lw((state as u32).wrapping_add(STATE_DATA_TABLE)) as u32;
    let mode = mode_byte as u32 & 3;
    let at = table.wrapping_add(mode.wrapping_mul(12)).wrapping_add(12);
    Ok(c.lw(at) as u32)
}

fn a_ui_list_box_get_mode_entry(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = crate::abi::arg64(c, 0);
    let r = ui_list_box_get_mode_entry(c, this);
    if let Ok(v) = r {
        crate::abi::set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// `void UIListBox_SetItemWideString(listbox, index, str)` (0x399d80): when the state data has a
/// localisation object, replace entry `index & 0xff`'s wide string (`+0x9c + index*0x14`) with a
/// copy: free the old string, allocate `(USTR_length(str) + 1) * 2` bytes with tag 0x493dc0,
/// copy, store.
pub fn ui_list_box_set_item_wide_string(c: &mut Cpu, this: u32, index: u64, str_ptr: u64) -> R<()> {
    let scene = c.lw(this.wrapping_add(OBJ_SCENE)) as u32;
    let mid = c.lw(scene.wrapping_add(SCENE_RENDER_OBJ)) as u32;
    let iface = c.lw(mid.wrapping_add(RENDER_OBJ_IFACE)) as u32;
    let loc = c.lw(iface.wrapping_add(IFACE_STATE_DATA));
    if loc == 0 {
        return Ok(());
    }
    let idx = (index & 0xff) as u32;
    let entry = this
        .wrapping_add(LIST_BOX_STRING_TABLE)
        .wrapping_add(idx.wrapping_mul(LIST_BOX_ENTRY_STRIDE));
    let old = c.lw(entry) as u32;
    if old != 0 {
        call_guest(c, MEM_FREE, &[addr_arg(old)])?;
    }
    let len = call_guest(c, USTR_LENGTH, &[str_ptr])? as u32;
    let size = len.wrapping_add(1).wrapping_mul(2);
    let new_ptr = call_guest(
        c,
        OPERATOR_NEW_UI,
        &[addr_arg(size), addr_arg(WIDE_STRING_TAG), 0x100, 0],
    )?;
    call_guest(c, USTR_COPY, &[new_ptr, str_ptr])?;
    c.sw(entry, new_ptr);
    Ok(())
}

fn a_ui_list_box_set_item_wide_string(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = crate::abi::arg(c, 0);
    let index = crate::abi::arg64(c, 1);
    let str_ptr = crate::abi::arg64(c, 2);
    let r = ui_list_box_set_item_wide_string(c, this, index, str_ptr);
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// `void UIListBox_RefreshText(listbox)` (0x399e28): with the state data's localisation object,
/// look up every non-zero entry id through its slot 4 method and set the matching item's wide
/// string, then call the list box's own vtable slot 5 (`+0x28`) with flag 1.
pub fn uilistbox_refresh_text(c: &mut Cpu, this: u64) -> R<()> {
    let p = this as u32;
    let scene = c.lw(p.wrapping_add(OBJ_SCENE)) as u32;
    let mid = c.lw(scene.wrapping_add(SCENE_RENDER_OBJ)) as u32;
    let iface = c.lw(mid.wrapping_add(RENDER_OBJ_IFACE)) as u32;
    let loc = c.lw(iface.wrapping_add(IFACE_STATE_DATA));
    if loc == 0 {
        return Ok(());
    }
    let locp = loc as u32;
    let mut i: u32 = 0;
    let count = c.lbu(p.wrapping_add(LIST_BOX_COUNT)) as u32;
    if count != 0 {
        loop {
            let entry = p
                .wrapping_add(LIST_BOX_ENTRIES)
                .wrapping_add(i.wrapping_mul(LIST_BOX_ENTRY_STRIDE));
            let id = c.lw(entry.wrapping_add(LIST_BOX_ENTRY_ID));
            if id != 0 {
                let vt = c.lw(locp.wrapping_add(LOCALE_VTABLE)) as u32;
                let delta = c.lh(vt.wrapping_add(LOCALE_STRING_SLOT)) as u32;
                let func = c.lw(vt.wrapping_add(LOCALE_STRING_SLOT + 4)) as u32;
                let s = call_guest(
                    c,
                    func,
                    &[addr_arg(locp.wrapping_add(delta)), sx(id as u32) as u64],
                )?;
                if s != 0 {
                    call_guest(c, LIST_BOX_SET_ITEM_WIDE_STRING, &[this, i as u64, s])?;
                }
            }
            i = i.wrapping_add(1) & 0xff;
            let count = c.lbu(p.wrapping_add(LIST_BOX_COUNT)) as u32;
            if i >= count {
                break;
            }
        }
    }
    let vt = c.lw(p.wrapping_add(OBJ_VTABLE)) as u32;
    let delta = c.lh(vt.wrapping_add(VT_RELAYOUT)) as u32;
    let func = c.lw(vt.wrapping_add(VT_RELAYOUT + 4)) as u32;
    call_guest(c, func, &[addr_arg(p.wrapping_add(delta)), 1])?;
    Ok(())
}

fn a_uilistbox_refresh_text(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = crate::abi::arg64(c, 0);
    let r = uilistbox_refresh_text(c, this);
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// `void cUIGroup_Render(group, x, y)` (0x398868): for every child whose flags (`+0x14`) have
/// bit 6 set, call its vtable slot 0x88 (`render2D`) at the group's position (`+0x44`/`+0x48`)
/// plus `(x, y)` (PS2 FPU single adds).
pub fn c_ui_group_render(c: &mut Cpu, this: u32, x: FpuF32, y: FpuF32) -> R<()> {
    let mut node = call_guest(c, LIST_FIRST, &[addr_arg(this.wrapping_add(OBJ_CHILDREN))])?;
    if node == 0 {
        return Ok(());
    }
    let hook = GROUP_CHILD_HOOK.get().copied();
    loop {
        let flags = c.lw((node as u32).wrapping_add(OBJ_FLAGS14)) as u32;
        if (flags >> 6) & 1 != 0 {
            let vt = c.lw((node as u32).wrapping_add(OBJ_VTABLE)) as u32;
            let gx = rdf(c, this.wrapping_add(GROUP_POS_X));
            let gy = rdf(c, this.wrapping_add(GROUP_POS_Y));
            let delta = c.lh(vt.wrapping_add(VT_RENDER_2D)) as u32;
            let fx = gx + x;
            let fy = gy + y;
            let func = c.lw(vt.wrapping_add(VT_RENDER_2D + 4)) as u32;
            c.f[12] = fx.0;
            c.f[13] = fy.0;
            let _hook = hook.map(|hook| hook(c, node as u32, fx.to_f32(), fy.to_f32()));
            call_guest(c, func, &[addr_arg((node as u32).wrapping_add(delta))])?;
        }
        node = c.lw((node as u32).wrapping_add(0x4));
        if call_guest(c, LIST_NODE_IS_SENTINEL, &[node])? != 0 {
            return Ok(());
        }
    }
}

fn a_c_ui_group_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = crate::abi::arg(c, 0);
    let x = FpuF32(c.f[12]);
    let y = FpuF32(c.f[13]);
    let r = c_ui_group_render(c, this, x, y);
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
/// UIFontSet_AddFont called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_uifont_set_add_font(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003984b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_uifont_set_add_font)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let bank = x0;
        let index = x1;
        let name = x2;
        let key = x3;
        uifont_set_add_font(c, bank, index, name, key);
        crate::abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// UIEngine_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ui_engine_ctor(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00397b08;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ui_engine_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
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
        let this = ssx3_ee_rt::cpu::sx(x0);
        let r = ui_engine_ctor(c, this);
        if let Ok(v) = r {
            c.g[V0][0] = v;
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// UIEngine_LoadPackage called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ui_engine_load_package(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00397c40;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ui_engine_load_package)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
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
        let this = x0;
        let name = ssx3_ee_rt::cpu::sx(x1);
        let r = ui_engine_load_package(c, this, name);
        if let Ok(v) = r {
            crate::abi::set_ret(c, v);
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0039_7b08, a_ui_engine_ctor, "UIEngine_ctor"),
    (
        0x0039_7c40,
        a_ui_engine_load_package,
        "UIEngine_LoadPackage",
    ),
    (
        0x0039_8018,
        a_ui_engine_render_state_mgr,
        "UIEngine_RenderStateMgr",
    ),
    (
        0x0039_8078,
        a_ui_engine_texture_set_dtor,
        "UIEngine_TextureSet_dtor",
    ),
    (0x0039_83f0, a_ui_font_set_find_font, "UIFontSet_FindFont"),
    (0x0039_8438, a_ui_font_set_free_fonts, "UIFontSet_FreeFonts"),
    (0x0039_84b0, a_uifont_set_add_font, "UIFontSet_AddFont"),
    (0x0039_8638, a_cui_group_set_focus, "cUIGroup_SetFocus"),
    (0x0039_86b0, a_c_ui_group_find_by_id, "cUIGroup_FindById"),
    (0x0039_8738, a_ui_group_refresh_text, "cUIGroup_RefreshText"),
    (0x0039_87f8, a_c_ui_group_v18, "cUIGroup_v18"),
    (0x0039_8910, a_c_ui_group_update_anim, "cUIGroup_UpdateAnim"),
    (0x0039_8998, a_ui_icon_load, "UIIcon_Load"),
    (0x0039_9730, a_ui_icon_set_texture, "UIIcon_SetTexture"),
    (0x0039_9820, a_uilistbox_load, "UIListBox_Load"),
    (
        0x0039_9920,
        a_ui_list_box_get_mode_entry,
        "UIListBox_GetModeEntry",
    ),
    (
        0x0039_9d80,
        a_ui_list_box_set_item_wide_string,
        "UIListBox_SetItemWideString",
    ),
    (
        0x0039_9e28,
        a_uilistbox_refresh_text,
        "UIListBox_RefreshText",
    ),
    (0x0039_8868, a_c_ui_group_render, "cUIGroup_Render"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n28/gates.tsv` row `uiengine`).
    const GATE: u32 = DATA + 0x4000;
    const MAGIC: u32 = 0x5e28_0003;

    // Private fixture range DATA + 0x1740000 .. DATA + 0x1780000.
    const BASE: u32 = DATA + 0x174_0000;
    const CFG: u32 = BASE;
    const CFG_TEXTURE_RET: u32 = 0x00;
    const CFG_LOC_RET: u32 = 0x08;
    const CFG_FILE_RET: u32 = 0x10;
    const CFG_LEN_RET: u32 = 0x18;
    const CFG_NEW_RET: u32 = 0x20;
    const RESULT: u32 = BASE + 0x100;
    const JOURNAL: u32 = BASE + 0x200;
    const THIS: u32 = BASE + 0x1000;
    const DATA_OBJ: u32 = BASE + 0x2000;
    const SCENE: u32 = BASE + 0x3000;
    const MID: u32 = BASE + 0x4000;
    const IFACE: u32 = BASE + 0x5000;
    const FILE: u32 = BASE + 0x6000;
    const LISTS: u32 = BASE + 0x8000;
    const NODES: u32 = BASE + 0x9000;
    const VTABLE: u32 = BASE + 0xa000;
    const ARR: u32 = BASE + 0xb000;
    const RENDERER: u32 = BASE + 0x20000;
    const LOCALE: u32 = BASE + 0xe000;
    const FONT: u32 = BASE + 0xf000;
    const TABLE: u32 = BASE + 0x10000;
    const STRS: u32 = BASE + 0x12000;
    const NODE_STEP: u32 = 0x80;
    const SENTINEL_NODE: u32 = NODES + 0x300;
    const ENTRY_CTOR: u32 = 0x0039_7b08;
    const ENTRY_LOAD_PACKAGE: u32 = 0x0039_7c40;
    const ENTRY_RENDER_STATE_MGR: u32 = 0x0039_8018;
    const ENTRY_TEXTURE_SET_DTOR: u32 = 0x0039_8078;
    const ENTRY_FIND_FONT: u32 = 0x0039_83f0;
    const ENTRY_FREE_FONTS: u32 = 0x0039_8438;
    const ENTRY_ADD_FONT: u32 = 0x0039_84b0;
    const ENTRY_SET_FOCUS: u32 = 0x0039_8638;
    const ENTRY_FIND_BY_ID: u32 = 0x0039_86b0;
    const ENTRY_REFRESH_TEXT: u32 = 0x0039_8738;
    const ENTRY_V18: u32 = 0x0039_87f8;
    const ENTRY_UPDATE_ANIM: u32 = 0x0039_8910;
    const ENTRY_ICON_LOAD: u32 = 0x0039_8998;
    const ENTRY_ICON_SET_TEXTURE: u32 = 0x0039_9730;
    const ENTRY_LIST_BOX_LOAD: u32 = 0x0039_9820;
    const ENTRY_GET_MODE_ENTRY: u32 = 0x0039_9920;
    const ENTRY_SET_ITEM_WIDE: u32 = 0x0039_9d80;
    const ENTRY_LIST_BOX_REFRESH: u32 = 0x0039_9e28;
    const ENTRY_GROUP_RENDER: u32 = 0x0039_8868;

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }
    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }
    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }
    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    // --- Gated fakes. ---------------------------------------------------------------------------

    macro_rules! void_fake {
        ($name:ident, $shard:ident, $gen:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name));
                }
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    macro_rules! cfg_fake {
        ($name:ident, $shard:ident, $gen:ident, $offset:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name));
                }
                c.g[V0][0] = c.bus.read64(CFG + $offset);
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    void_fake!(fake_ui_object_load, s13, f_0039fe00__generated);
    cfg_fake!(
        fake_texture_set_find,
        s13,
        f_00398380__generated,
        CFG_TEXTURE_RET
    );
    void_fake!(fake_mem_free, s10, f_00317e98__generated);
    void_fake!(fake_operator_delete, s10, f_00317e50__generated);
    void_fake!(fake_font_dtor, s12, f_003916c0__generated);

    fn fake_accept_visitor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_accept_visitor));
        }
        let p = c.g[A1][0] as u32;
        let vt = c.bus.read32(p);
        let arg = c.bus.read32(p + 4);
        c.bus.write32(JOURNAL, vt);
        c.bus.write32(JOURNAL + 4, arg);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    void_fake!(fake_sprintf, s15, f_00417828__generated);
    cfg_fake!(fake_file_load, s14, f_003e18c8__generated, CFG_FILE_RET);
    void_fake!(fake_load_textures, s13, f_00398138__generated);
    cfg_fake!(fake_ustr_length, s14, f_003dbca0__generated, CFG_LEN_RET);
    cfg_fake!(
        fake_operator_new_ui,
        s10,
        f_00317e30__generated,
        CFG_NEW_RET
    );
    void_fake!(fake_ustr_copy, s14, f_003dbe20__generated);
    cfg_fake!(fake_felocale_v04, s02, f_00195eb8__generated, CFG_LOC_RET);
    void_fake!(fake_set_item_wide_string, s13, f_00399d80__generated);

    fn arm(c: &mut Cpu) {
        hook(
            0x0039_fe00,
            fake_ui_object_load,
            prev_cell(fake_ui_object_load),
        );
        hook(
            0x0039_8380,
            fake_texture_set_find,
            prev_cell(fake_texture_set_find),
        );
        hook(0x0031_7e98, fake_mem_free, prev_cell(fake_mem_free));
        hook(
            0x0031_7e50,
            fake_operator_delete,
            prev_cell(fake_operator_delete),
        );
        hook(0x0039_16c0, fake_font_dtor, prev_cell(fake_font_dtor));
        hook(
            0x0039_79f8,
            fake_accept_visitor,
            prev_cell(fake_accept_visitor),
        );
        hook(0x0041_7828, fake_sprintf, prev_cell(fake_sprintf));
        hook(0x003e_18c8, fake_file_load, prev_cell(fake_file_load));
        hook(
            0x0039_8138,
            fake_load_textures,
            prev_cell(fake_load_textures),
        );
        hook(0x003d_bca0, fake_ustr_length, prev_cell(fake_ustr_length));
        hook(
            0x0031_7e30,
            fake_operator_new_ui,
            prev_cell(fake_operator_new_ui),
        );
        hook(0x003d_be20, fake_ustr_copy, prev_cell(fake_ustr_copy));
        hook(0x0019_5eb8, fake_felocale_v04, prev_cell(fake_felocale_v04));
        hook(
            0x0039_9d80,
            fake_set_item_wide_string,
            prev_cell(fake_set_item_wide_string),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        for i in 0..(0x40 / 4) {
            put32(c, CFG + 4 * i, 0);
        }
        put64(c, RESULT, 0);
        put32(c, JOURNAL, 0);
        put32(c, JOURNAL + 4, 0);
        arm(c);
        r
    }

    macro_rules! old_v0 {
        () => {};
    }

    macro_rules! new_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    /// Build a list at `THIS+0x74` (`head` at `+0x78`), a chain of `len` nodes and a sentinel
    /// node whose `next` is itself. Each node's vtable has `slot` = `(delta, func)`.
    fn list_fixture(c: &mut Cpu, len: u32, slot: u32, delta: i16, func: u32) {
        put32(
            c,
            THIS + OBJ_CHILDREN + 4,
            if len == 0 { SENTINEL_NODE } else { NODES },
        );
        put32(c, SENTINEL_NODE, 0);
        put32(c, SENTINEL_NODE + 4, SENTINEL_NODE);
        put32(c, SENTINEL_NODE + OBJ_VTABLE, VTABLE + 0x100);
        put16(c, VTABLE + 0x100 + slot, delta as u16);
        put32(c, VTABLE + 0x100 + slot + 4, func);
        put16(c, VTABLE + slot, delta as u16);
        put32(c, VTABLE + slot + 4, func);
        for i in 0..len {
            let at = NODES + i * NODE_STEP;
            let next = if i + 1 == len {
                SENTINEL_NODE
            } else {
                NODES + (i + 1) * NODE_STEP
            };
            put32(c, at, 0);
            put32(c, at + 4, next);
            put32(c, at + OBJ_VTABLE, VTABLE);
        }
    }

    // 1. UIEngine_ctor. Branches: none; the engine pointer with canonical and high-bit-set
    // 64-bit values (returned whole), dirty engine memory; real UIList_ctor on both sides.
    old_v0!();
    new_v0!(new_ctor, a_ui_engine_ctor);

    #[test]
    fn ui_engine_ctor_boundary() {
        fakes::boundary_mapped(
            new_ctor,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_CTOR);
                fill(c, &mut r, THIS, 0x100 / 4);
                let hi = if seed % 4 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | THIS as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // 2. UIEngine_LoadPackage. Branches: none; random name pointers (including high words),
    // file offsets (signed/positive) and file pointers; sprintf, FILE_load and LoadTextures are
    // gated fakes; the stack name buffer is 0x70 bytes below the frame's saved ra (mapped stackly).
    old_v0!();
    new_v0!(new_load_package, a_ui_engine_load_package);

    #[test]
    fn ui_engine_load_package_boundary() {
        fakes::boundary_mapped(
            new_load_package,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_LOAD_PACKAGE);
                fill(c, &mut r, THIS, 0x100 / 4);
                fill(c, &mut r, FILE, 0x40 / 4);
                fill(c, &mut r, STRS, 0x40 / 4);
                put32(
                    c,
                    FILE + 0x8,
                    [0u32, 0x10, 0xffff_fff0, r.next_u32()][(seed % 4) as usize],
                );
                put32(
                    c,
                    FILE + 0x10,
                    [0u32, 0x20, 0xffff_ffd0, r.next_u32()][(seed % 4) as usize],
                );
                let hi = if seed % 4 == 0 {
                    0x1234_5678_0000_0000u64
                } else {
                    0
                };
                put64(c, CFG + CFG_FILE_RET, hi | FILE as u64);
                c.g[A0][0] = THIS as u64;
                let name_hi = if seed % 3 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A1][0] = name_hi | STRS as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // 3. UIEngine_RenderStateMgr. Branches: none; the manager pointer at `+0x18` forwarded to the
    // real no-op UIStateMgr_RenderStub, with high-bit-set incoming values.
    #[test]
    fn ui_engine_render_state_mgr_boundary() {
        fakes::boundary_mapped(
            a_ui_engine_render_state_mgr,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_RENDER_STATE_MGR);
                let hi = if seed % 2 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | THIS as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // 4. UIEngine_TextureSet_dtor. Branches: count <= 0 and positive (one to four textures);
    // first array null/non-null, second array null/non-null, flag bit 0 clear/set (with high
    // 64-bit words); the renderer vtable slot has positive/zero/negative deltas.
    #[test]
    fn ui_engine_texture_set_dtor_boundary() {
        fakes::boundary_mapped(
            a_ui_engine_texture_set_dtor,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_TEXTURE_SET_DTOR);
                fill(c, &mut r, THIS, 0x40 / 4);
                fill(c, &mut r, ARR, 0x40 / 4);
                fill(c, &mut r, VTABLE, 0x200 / 4);
                for off in (0..0x1100u32).step_by(4) {
                    put32(c, RENDERER + off, r.next_u32());
                }
                put32(c, GAME_GP - RENDERER_GP_BACK, RENDERER);
                put32(c, RENDERER + RENDERER_VTABLE, VTABLE);
                let delta = [0i16, 0x10, -0x10, 0x20][(seed % 4) as usize];
                put16(c, VTABLE + RENDERER_RELEASE_SLOT, delta as u16);
                put32(c, VTABLE + RENDERER_RELEASE_SLOT + 4, 0x003a_4bf0);
                let count = [0u32, 1, 2, 3, 5, 0xffff_ffff, 0x8000_0000][(seed % 7) as usize];
                put32(c, THIS + 8, count);
                put32(c, THIS + 4, if seed % 5 == 0 { 0 } else { ARR });
                put32(c, THIS + 0xc, if seed % 2 == 0 { 0 } else { ARR + 0x20 });
                let flags = match seed % 4 {
                    0 => 0u64,
                    1 => 1,
                    2 => 2,
                    _ => 0x8000_0000_0000_0001,
                };
                let hi = if seed % 3 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | THIS as u64;
                c.g[A1][0] = flags;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // 5. UIFontSet_FindFont. Branches: count negative/zero/positive; match at first, middle,
    // last or none; key high words matching and non-matching the sign-extended entry key.
    old_v0!();
    new_v0!(new_find_font, a_ui_font_set_find_font);

    #[test]
    fn ui_font_set_find_font_boundary() {
        fakes::boundary_mapped(
            new_find_font,
            128,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_FIND_FONT);
                fill(c, &mut r, FONT, 0x100 / 4);
                let count: i8 = [0i8, 1, 2, 3, 4, -1, -128, 0x7f][(seed % 8) as usize];
                put8(c, FONT + FONT_COUNT, count as u8);
                let n = count.max(0).min(4) as u32;
                let keys: Vec<u32> = (0..4).map(|_| r.next_u32()).collect();
                for i in 0..n {
                    put32(
                        c,
                        FONT + FONT_ENTRIES + i * FONT_ENTRY_STRIDE,
                        keys[i as usize],
                    );
                    put32(
                        c,
                        FONT + FONT_ENTRIES + i * FONT_ENTRY_STRIDE + FONT_ENTRY_VALUE,
                        r.next_u32(),
                    );
                }
                let key = match seed % 5 {
                    0 => 0u64,
                    1 => {
                        if n > 0 {
                            sx(keys[0])
                        } else {
                            0
                        }
                    }
                    2 => {
                        if n > 1 {
                            sx(keys[1])
                        } else {
                            0
                        }
                    }
                    3 => {
                        if n > 0 {
                            sx(keys[(n - 1) as usize])
                        } else {
                            0
                        }
                    }
                    _ => 0xdead_beef_0000_0000u64 | r.next_u32() as u64,
                };
                let key = if seed % 11 == 0 {
                    key | 0x0000_0001_0000_0000
                } else {
                    key
                };
                c.g[A0][0] = FONT as u64;
                c.g[A1][0] = key;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // 6. UIFontSet_FreeFonts. Branches: count negative/zero/positive; null and non-null font
    // entries; multiple entries so the count is re-read and entries are cleared.
    #[test]
    fn ui_font_set_free_fonts_boundary() {
        fakes::boundary_mapped(
            a_ui_font_set_free_fonts,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_FREE_FONTS);
                fill(c, &mut r, FONT, 0x100 / 4);
                let count: i8 = [0i8, 1, 2, 3, -1, -128][(seed % 6) as usize];
                put8(c, FONT + FONT_COUNT, count as u8);
                let n = count.max(0).min(3) as u32;
                for i in 0..n {
                    let e = FONT + FONT_ENTRIES + i * FONT_ENTRY_STRIDE;
                    put32(c, e + FONT_ENTRY_KEY, r.next_u32());
                    put32(c, e + FONT_ENTRY_A, r.next_u32());
                    let val = if (seed + i) % 3 == 0 {
                        0
                    } else {
                        0x1000 + r.next_u32()
                    };
                    put32(c, e + FONT_ENTRY_VALUE, val);
                }
                c.g[A0][0] = FONT as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // 7. UIFontSet_AddFont. Branches: signed count below 4 (0..3, -1, -128) and at/above 4
    // (4, 5, 127); byte wrap of the zero-extended increment; arbitrary indices (including
    // negative/high 32 bits) and 32-bit name/key words.
    #[test]
    fn uifont_set_add_font_boundary() {
        fakes::boundary_mapped(
            a_uifont_set_add_font,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_ADD_FONT);
                fill(c, &mut r, FONT, 0x100 / 4);
                let count: i8 = [0i8, 1, 2, 3, 4, 5, 127, -1, -128][(seed % 9) as usize];
                put8(c, FONT + FONT_COUNT, count as u8);
                let idx = [0u32, 1, 2, 3, 0x8000_0001, 0xffff_ffff][(seed % 6) as usize];
                c.g[A0][0] = FONT as u64;
                c.g[A1][0] = if seed % 4 == 0 {
                    0xdead_beef_0000_0000u64 | idx as u64
                } else {
                    idx as u64
                };
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // 8. cUIGroup_SetFocus. Branches: `on` zero, positive, negative/high-bit whole 64-bit values
    // (all nonzero set bit 4); existing flags bit 4 clear/set; functor bytes verified through the
    // accept-visitor fake's journal.
    #[test]
    fn cui_group_set_focus_boundary() {
        fakes::boundary_mapped(
            a_cui_group_set_focus,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_SET_FOCUS);
                fill(c, &mut r, THIS, 0x100 / 4);
                put32(c, THIS + OBJ_CHILDREN, LISTS);
                let on = [
                    0u64,
                    1,
                    2,
                    0x8000_0000_0000_0000,
                    0xdead_beef_0000_0000,
                    0x0000_0001_0000_0000,
                    sx(r.next_u32()),
                ][(seed % 7) as usize];
                c.g[A0][0] = THIS as u64;
                c.g[A1][0] = on;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // 9. cUIGroup_FindById. Branches: base FindById hits (returns the whole incoming group
    // pointer) or misses; empty list; child chain of 0..3 nodes matching at first/middle/last or
    // none; node vtable deltas zero/positive/negative; high-bit and sign-extended ids.
    old_v0!();
    new_v0!(new_find_by_id, a_c_ui_group_find_by_id);

    #[test]
    fn c_ui_group_find_by_id_boundary() {
        fakes::boundary_mapped(
            new_find_by_id,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_FIND_BY_ID);
                fill(c, &mut r, THIS, 0x100 / 4);
                fill(c, &mut r, NODES, 0x400 / 4);
                fill(c, &mut r, VTABLE, 0x200 / 4);
                let id_word = r.next_u32();
                let id = if seed % 4 == 0 {
                    0xdead_beef_0000_0000u64 | r.next_u32() as u64
                } else {
                    sx(id_word)
                };
                let match_word = id_word;
                let parent_matches = seed % 6 == 0;
                put32(
                    c,
                    THIS + OBJ_ID,
                    if parent_matches {
                        match_word
                    } else {
                        match_word.wrapping_add(1)
                    },
                );
                let len = (seed / 3) % 4;
                put32(
                    c,
                    THIS + OBJ_CHILDREN + 4,
                    if len == 0 { SENTINEL_NODE } else { NODES },
                );
                put32(c, SENTINEL_NODE, 0);
                put32(c, SENTINEL_NODE + 4, SENTINEL_NODE);
                put32(c, SENTINEL_NODE + OBJ_VTABLE, VTABLE + 0x100);
                put16(c, VTABLE + 0x100 + VT_FIND_BY_ID, 0);
                put32(c, VTABLE + 0x100 + VT_FIND_BY_ID + 4, UI_OBJECT_FIND_BY_ID);
                let delta = [0i16, 0x10, -0x10][(seed % 3) as usize];
                put16(c, VTABLE + VT_FIND_BY_ID, delta as u16);
                put32(c, VTABLE + VT_FIND_BY_ID + 4, UI_OBJECT_FIND_BY_ID);
                let hit = if len == 0 {
                    u32::MAX
                } else {
                    (seed / 12) % len
                };
                for i in 0..len {
                    let at = NODES + i * NODE_STEP;
                    let next = if i + 1 == len {
                        SENTINEL_NODE
                    } else {
                        NODES + (i + 1) * NODE_STEP
                    };
                    put32(c, at, 0);
                    put32(c, at + 4, next);
                    put32(c, at + OBJ_VTABLE, VTABLE);
                    let adjusted = (at as i32 + delta as i32) as u32;
                    let word = if i == hit {
                        match_word
                    } else {
                        match_word.wrapping_add(1 + i)
                    };
                    put32(c, adjusted.wrapping_add(OBJ_ID), word);
                }
                let hi = if seed % 3 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | THIS as u64;
                c.g[A1][0] = id;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // 10. cUIGroup_RefreshText. Branches: empty list and 1..3 child nodes; node vtable slot 0x80
    // to the real no-op UIObject_RefreshText with zero/positive/negative deltas.
    #[test]
    fn ui_group_refresh_text_boundary() {
        fakes::boundary_mapped(
            a_ui_group_refresh_text,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_REFRESH_TEXT);
                fill(c, &mut r, THIS, 0x100 / 4);
                fill(c, &mut r, NODES, 0x400 / 4);
                fill(c, &mut r, VTABLE, 0x200 / 4);
                let len = (seed / 2) % 4;
                let delta = [0i16, 0x10, -0x10][(seed % 3) as usize];
                list_fixture(c, len, VT_REFRESH_TEXT, delta, 0x003a_4be0);
                c.g[A0][0] = THIS as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // 11. cUIGroup_v18. Branches: empty list and 1..3 children; slot 0x90 to the real no-op
    // UIObject render3D with zero/positive/negative deltas; whole 64-bit arg words.
    #[test]
    fn c_ui_group_v18_boundary() {
        fakes::boundary_mapped(
            a_c_ui_group_v18,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_V18);
                fill(c, &mut r, THIS, 0x100 / 4);
                fill(c, &mut r, NODES, 0x400 / 4);
                fill(c, &mut r, VTABLE, 0x200 / 4);
                let len = (seed / 2) % 4;
                let delta = [0i16, 0x10, -0x10, 0x20][(seed % 4) as usize];
                list_fixture(c, len, VT_RENDER_3D, delta, 0x003a_4bf0);
                let arg = [0u64, 1, 0xdead_beef_0000_0000, sx(r.next_u32())][(seed % 4) as usize];
                c.g[A0][0] = THIS as u64;
                c.g[A1][0] = arg;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // 12. cUIGroup_UpdateAnim. Branches: empty list and 1..3 children; slot 0x98 to the real
    // UIObject_UpdateAnim with animation pointer 0 (no inner calls); event low-16 masking from
    // whole 64-bit incoming values; final UIObject_UpdateAnim receives the whole group pointer.
    #[test]
    fn c_ui_group_update_anim_boundary() {
        fakes::boundary_mapped(
            a_c_ui_group_update_anim,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_UPDATE_ANIM);
                fill(c, &mut r, THIS, 0x100 / 4);
                fill(c, &mut r, NODES, 0x400 / 4);
                fill(c, &mut r, VTABLE, 0x200 / 4);
                put32(c, THIS + 0xc, 0);
                let len = (seed / 2) % 4;
                let delta = [0i16, 0x10, -0x10][(seed % 3) as usize];
                list_fixture(c, len, VT_UPDATE_ANIM, delta, 0x003a_0000);
                for i in 0..len {
                    let at = NODES + i * NODE_STEP;
                    let adjusted = (at as i32 + delta as i32) as u32;
                    put32(c, adjusted.wrapping_add(0xc), 0);
                }
                let ev = [
                    0u64,
                    1,
                    0x1234,
                    0xdead_beef_0000_0001,
                    0xffff_ffff_ffff_ffff,
                ][(seed % 5) as usize];
                let hi = if seed % 4 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | THIS as u64;
                c.g[A1][0] = ev;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // 13. UIIcon_Load. Branches: data/this aliasing (data = this+0x54) and distinct; flags word
    // bits varying; texture lookup result; global scale and size words including 0/65535; PS2 FPU
    // convert/multiply written as an unaligned doubleword at +0x80. UIObject_Load and
    // UITextureSet_Find are gated fakes.
    #[test]
    fn ui_icon_load_boundary() {
        fakes::boundary_mapped(
            a_ui_icon_load,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_ICON_LOAD);
                fill(c, &mut r, THIS, 0x100 / 4);
                fill(c, &mut r, DATA_OBJ, 0x40 / 4);
                fill(c, &mut r, SCENE, 0x20 / 4);
                fill(c, &mut r, MID, 0x20 / 4);
                fill(c, &mut r, IFACE, 0x40 / 4);
                let scale = match seed % 4 {
                    0 => 0x3f80_0000,
                    1 => 0,
                    2 => r.edge_f32(),
                    _ => r.next_u32(),
                };
                put32(c, GAME_GP - GP_SCALE_ICON, scale);
                put32(c, THIS + OBJ_SCENE, SCENE);
                put32(c, SCENE + SCENE_RENDER_OBJ, MID);
                put32(c, MID + RENDER_OBJ_IFACE, IFACE);
                let data = if seed % 8 == 0 { THIS + 0x54 } else { DATA_OBJ };
                let d = data;
                put32(c, d + ICON_DATA_ALIGN, r.next_u32());
                put8(c, d + ICON_DATA_ALIGN, (seed & 3) as u8);
                put32(c, d + ICON_DATA_ID, r.next_u32());
                put16(
                    c,
                    d + ICON_DATA_W,
                    [0u16, 1, 100, 0xffff][(seed % 4) as usize],
                );
                put16(
                    c,
                    d + ICON_DATA_H,
                    [1u16, 0, 200, 0xffff][((seed + 1) % 4) as usize],
                );
                let hi = if seed % 3 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                put64(
                    c,
                    CFG + CFG_TEXTURE_RET,
                    hi | (0x0080_0000 + (r.next_u32() & 0x3fff0)) as u64,
                );
                c.g[A0][0] = hi | THIS as u64;
                c.g[A1][0] = if seed % 5 == 0 {
                    0x1234_5678_0000_0000u64 | data as u64
                } else {
                    data as u64
                };
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // 14. UIIcon_SetTexture. Branches: none; scene chain pointer with zero/positive deltas not
    // involved here; whole 64-bit id words forwarded to the gated UITextureSet_Find fake.
    #[test]
    fn ui_icon_set_texture_boundary() {
        fakes::boundary_mapped(
            a_ui_icon_set_texture,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_ICON_SET_TEXTURE);
                fill(c, &mut r, THIS, 0x100 / 4);
                fill(c, &mut r, SCENE, 0x20 / 4);
                fill(c, &mut r, MID, 0x20 / 4);
                fill(c, &mut r, IFACE, 0x20 / 4);
                put32(c, THIS + OBJ_SCENE, SCENE);
                put32(c, SCENE + SCENE_RENDER_OBJ, MID);
                put32(c, MID + RENDER_OBJ_IFACE, IFACE);
                let id = [0u64, 1, 0xdead_beef_0000_0000, sx(r.next_u32())][(seed % 4) as usize];
                put64(
                    c,
                    CFG + CFG_TEXTURE_RET,
                    (r.next_u32() as u64) << 32 | r.next_u32() as u64,
                );
                c.g[A0][0] = THIS as u64;
                c.g[A1][0] = id;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // 15. UIListBox_Load. Branches: vis bit 0 clear/set (the real UIListBox_v23 slot 0xb8 sets
    // bit 2 of the adjusted flags word); vtable delta zero/positive/negative; colour branch with
    // edge/random PS2 scale float and bytes 0..255; flags `+0x14` OR 0x80. UIObject_Load is fake.
    #[test]
    fn uilistbox_load_boundary() {
        fakes::boundary_mapped(
            a_uilistbox_load,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_LIST_BOX_LOAD);
                fill(c, &mut r, THIS, 0x100 / 4);
                fill(c, &mut r, DATA_OBJ, 0x40 / 4);
                fill(c, &mut r, VTABLE, 0x200 / 4);
                let scale = match seed % 4 {
                    0 => 0x3b80_8081,
                    1 => 0,
                    2 => r.edge_f32(),
                    _ => r.next_u32(),
                };
                put32(c, GAME_GP - GP_SCALE_COLOR, scale);
                put32(c, THIS + OBJ_VTABLE, VTABLE);
                let delta = [0i16, 0x10, -0x10][(seed % 3) as usize];
                put16(c, VTABLE + VT_LIST_BOX_VISIBLE, delta as u16);
                put32(c, VTABLE + VT_LIST_BOX_VISIBLE + 4, 0x003a_56d8);
                put8(c, DATA_OBJ + ICON_DATA_ALIGN, (seed & 3) as u8);
                put16(
                    c,
                    DATA_OBJ + LIST_BOX_VIS,
                    [0u16, 1, 0xff00, 0x8001][(seed % 4) as usize],
                );
                for k in 0..4 {
                    put8(c, DATA_OBJ + LIST_BOX_COLOR_OFFSETS + k, r.next_u32() as u8);
                }
                let hi = if seed % 4 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | THIS as u64;
                c.g[A1][0] = if seed % 5 == 0 {
                    0x1234_5678_0000_0000u64 | DATA_OBJ as u64
                } else {
                    DATA_OBJ as u64
                };
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // 16. UIListBox_GetModeEntry. Branches: state data null (0) and present; mode flags low 2
    // bits 0..3 with higher bits; table values random; whole group pointer passed to the real
    // leaf UIObject_GetStateData.
    old_v0!();
    new_v0!(new_get_mode_entry, a_ui_list_box_get_mode_entry);

    #[test]
    fn ui_list_box_get_mode_entry_boundary() {
        fakes::boundary_mapped(
            new_get_mode_entry,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_GET_MODE_ENTRY);
                fill(c, &mut r, THIS, 0x100 / 4);
                fill(c, &mut r, SCENE, 0x20 / 4);
                fill(c, &mut r, MID, 0x20 / 4);
                fill(c, &mut r, IFACE, 0x20 / 4);
                fill(c, &mut r, TABLE, 0x80 / 4);
                put32(c, THIS + OBJ_SCENE, SCENE);
                put32(c, SCENE + SCENE_RENDER_OBJ, MID);
                let has_state = seed % 4 != 0;
                put32(c, MID + RENDER_OBJ_IFACE, if has_state { IFACE } else { 0 });
                put32(c, IFACE + STATE_DATA_TABLE, TABLE);
                put8(
                    c,
                    THIS + OBJ_FLAGS74,
                    (seed as u8) | (((seed & 3) as u8) << 6),
                );
                let hi = if seed % 3 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | THIS as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // 17. UIListBox_SetItemWideString. Branches: state locale pointer null (no calls, no writes)
    // and present; entry index masked with whole high words; existing string null/non-null (free
    // skipped/called); fake USTR_length/operator_new/USTr_copy answers; high halves of string and
    // new pointers forwarded whole.
    #[test]
    fn ui_list_box_set_item_wide_string_boundary() {
        fakes::boundary_mapped(
            a_ui_list_box_set_item_wide_string,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_SET_ITEM_WIDE);
                fill(c, &mut r, THIS, 0x100 / 4);
                fill(c, &mut r, SCENE, 0x20 / 4);
                fill(c, &mut r, MID, 0x20 / 4);
                fill(c, &mut r, IFACE, 0x20 / 4);
                fill(c, &mut r, STRS, 0x40 / 4);
                put32(c, THIS + OBJ_SCENE, SCENE);
                put32(c, SCENE + SCENE_RENDER_OBJ, MID);
                put32(c, MID + RENDER_OBJ_IFACE, IFACE);
                let has_loc = seed % 5 != 0;
                put32(
                    c,
                    IFACE + IFACE_STATE_DATA,
                    if has_loc { LOCALE } else { 0 },
                );
                let idx_low = (seed / 2) % 4;
                let index = if seed % 3 == 0 {
                    0xdead_beef_0000_0000u64 | idx_low as u64
                } else {
                    ((r.next_u32() as u64) << 8) | idx_low as u64
                };
                for i in 0..4u32 {
                    let e = THIS + LIST_BOX_STRING_TABLE + i * LIST_BOX_ENTRY_STRIDE;
                    let val = if (seed + i) % 2 == 0 {
                        0
                    } else {
                        0x100 + r.next_u32()
                    };
                    put32(c, e, val);
                }
                put64(
                    c,
                    CFG + CFG_LEN_RET,
                    (r.next_u32() as u64) << 32 | (r.next_u32() as u64),
                );
                let new_hi = if seed % 4 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                let new_ptr = new_hi | (0x0080_0000 + (r.next_u32() & 0x3fff0)) as u64;
                put64(c, CFG + CFG_NEW_RET, new_ptr);
                let str_hi = if seed % 3 == 0 {
                    0x8000_0000_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = THIS as u64;
                c.g[A1][0] = index;
                c.g[A2][0] = str_hi | STRS as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // 18. UIListBox_RefreshText. Branches: locale object null (no loop, no relayout) and present;
    // count 0 and 1..4; entry id zero (skip lookup) and nonzero; locale lookup answer zero,
    // high-word-only nonzero and real pointer; vtable delta zero/positive/negative for the locale
    // slot 0x20 (fake FELocale_v04) and list-box slot 0x28 (real flag setter); SetItem is a fake.
    #[test]
    fn uilistbox_refresh_text_boundary() {
        fakes::boundary_mapped(
            a_uilistbox_refresh_text,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_LIST_BOX_REFRESH);
                fill(c, &mut r, THIS, 0x400 / 4);
                fill(c, &mut r, SCENE, 0x20 / 4);
                fill(c, &mut r, MID, 0x20 / 4);
                fill(c, &mut r, IFACE, 0x20 / 4);
                fill(c, &mut r, LOCALE, 0x40 / 4);
                fill(c, &mut r, VTABLE, 0x300 / 4);
                put32(c, THIS + OBJ_SCENE, SCENE);
                put32(c, SCENE + SCENE_RENDER_OBJ, MID);
                put32(c, MID + RENDER_OBJ_IFACE, IFACE);
                let has_loc = seed % 6 != 0;
                put32(
                    c,
                    IFACE + IFACE_STATE_DATA,
                    if has_loc { LOCALE } else { 0 },
                );
                put32(c, LOCALE + LOCALE_VTABLE, VTABLE);
                let d_loc = [0i16, 0x10, -0x10][(seed % 3) as usize];
                put16(c, VTABLE + LOCALE_STRING_SLOT, d_loc as u16);
                put32(c, VTABLE + LOCALE_STRING_SLOT + 4, 0x0019_5eb8);
                put32(c, THIS + OBJ_VTABLE, VTABLE + 0x200);
                let d_this = [0i16, 0x10, -0x10][((seed / 3) % 3) as usize];
                put16(c, VTABLE + 0x200 + VT_RELAYOUT, d_this as u16);
                put32(c, VTABLE + 0x200 + VT_RELAYOUT + 4, 0x003a_4a08);
                let count = [0u8, 1, 2, 3, 4][(seed % 5) as usize];
                put8(c, THIS + LIST_BOX_COUNT, count);
                for i in 0..4u32 {
                    let e = THIS + LIST_BOX_ENTRIES + i * LIST_BOX_ENTRY_STRIDE;
                    let id = if (seed as u32 + i) % 3 == 0 {
                        0
                    } else {
                        r.next_u32() | 1
                    };
                    put32(c, e + LIST_BOX_ENTRY_ID, id);
                    put32(c, e + 4, r.next_u32());
                }
                let answer = if seed % 5 == 0 {
                    0u64
                } else if seed % 5 == 1 {
                    0x0000_0001_0000_0000u64
                } else {
                    (r.next_u32() as u64) << 32 | (0x0080_0000 + (r.next_u32() & 0x3fff0)) as u64
                };
                put64(c, CFG + CFG_LOC_RET, answer);
                let hi = if seed % 4 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | THIS as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // 19. cUIGroup_Render. Branches: empty list and 1..3 children; child flags bit 6 clear/set;
    // vtable slot 0x88 to the real no-op UIObject render2D with zero/positive/negative deltas;
    // group position and incoming x/y edge floats through PS2 FPU add into f12/f13.
    #[test]
    fn c_ui_group_render_boundary() {
        fakes::boundary_mapped(
            a_c_ui_group_render,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_GROUP_RENDER);
                fill(c, &mut r, THIS, 0x100 / 4);
                fill(c, &mut r, NODES, 0x400 / 4);
                fill(c, &mut r, VTABLE, 0x200 / 4);
                put32(c, THIS + GROUP_POS_X, r.edge_f32());
                put32(c, THIS + GROUP_POS_Y, r.edge_f32());
                let len = (seed / 3) % 4;
                let delta = [0i16, 0x10, -0x10][(seed % 3) as usize];
                list_fixture(c, len, VT_RENDER_2D, delta, 0x003a_4be8);
                for i in 0..len {
                    let at = NODES + i * NODE_STEP;
                    let visible = ((seed >> 2) + i) % 2 == 0;
                    let flags = (r.next_u32() & !0x40) | if visible { 0x40 } else { 0 };
                    put32(c, at + OBJ_FLAGS14, flags);
                }
                c.g[A0][0] = THIS as u64;
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }
}
