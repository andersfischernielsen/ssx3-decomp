//! `uiengine_3` (ui), native (`docs/plans/single-loop.md`, cluster n28, list
//! `list-n28-ui-uiengine-3`): the group data forwarder, the list-box constructor, the
//! font-set loader and font-pack parser, and the float-word swap.
//!
//! Guest objects stay in RAM at their real layouts through the named offsets below (`cUIFontSet`
//! count at `+0x34` and `0xc`-byte entries from `+4`; the font pack count at `+0` and
//! `8 + step`-byte entries from `+4`; `cUIListBox` flags at `+0x74`, entries at `+0x98`, count and
//! current entry at `+0x318`/`+0x319`, static colour at `+0x88`). Calls into code that is still
//! register-level stay `call_full` calls by address with whole 64-bit argument lanes (same-unit
//! calls included), so the call logs match the generated bodies'. The list-box colour copy keeps
//! the old unaligned `ldl`/`ldr` and `sdl`/`sdr` grouping through
//! [`Addr::read_u64_unaligned`]/[`Addr::write_u64_unaligned`], and the pack parser keeps the
//! re-read of `*self` across the `UIFontSet_AddFont` calls.
//!
//! `UIEngine_LoadTextures` (0x0039_8138) formats the pack name with the owned `sprintf`
//! (`ssx3_game_sys::printf`) into a `with_stack` frame of the old size (`0xe0` bytes, the name
//! at `frame+0`, `0x70` bytes) that is lent to `FILE_loadpack`; every other value (the pack
//! pointer, the counts, the element records) is a Rust value or read through the bank.
//!
//! `UIListBox_Render` (0x0039_9f00) measures the selected string with the owned
//! `uitext::font_measure_value` core and aligns with `uitext::align_value`; the measured
//! rectangle, the aligned text position, the outline corner and the 5/4 outline vertices are Rust
//! values. Real boundaries: the vertex buffer lent to the renderer's draw slots (`+0x248` for the
//! line strip, `+0x238` for the filled quad) is a `with_stack` frame, and `Font_DrawTextW` and
//! `UIListBox_GetModeEntry` stay calls by address. No function is held out.
//!
//! Floats: the element records are initialised and copied as raw words. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, stale argument registers for callees that ignore them, and event back-edge delivery
//! timing in the fixed loops (native code charges no cycles, so the 60 Hz boundary fixtures never
//! make an event due). Kernel services: none.

use crate::abi::{arg, arg64, farg, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use crate::uitext::{
    align_value, bit, draw_text, font_measure_value, set_draw_layer, set_font_shadow,
};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_sys::printf::{Arg, sprintf_guest_format};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const UI_OBJECT_LOAD: u32 = 0x0039_fe00;
const UI_OBJECT_CTOR: u32 = 0x0039_fb30;
const MEMSET: u32 = 0x0041_6210;
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const FONT_CTOR: u32 = 0x0039_15e8;
const FONT_SET_ADD_FONT: u32 = 0x0039_84b0;
const FILE_LOADPACK: u32 = 0x003e_22f0;
const OPERATOR_NEW: u32 = 0x0031_7e30;
const MEM_FREE: u32 = 0x0025_23a8;

/// `UIEngine_LoadTextures`: the pack-name format (`0x493d90`), the allocation tags of the id
/// array (`0x493da0`) and of the element records (`0x493db0`), the pack flags, the shape page
/// argument (`0x4a4778`) and the engine (`gp - 0x854`) whose vtable slot `0x170` uploads a shape.
const TEXTURE_NAME_FORMAT: u32 = 0x0049_3d90;
const TEXTURE_IDS_TAG: u64 = 0x0049_3da0;
const TEXTURE_ELEMS_TAG: u64 = 0x0049_3db0;
const PACK_FLAGS: u64 = 0x0300_0100;
const SHAPE_PAGE: u64 = 0x004a_4778;
const GP_UI_ENGINE: u32 = 0x854;
const ENGINE_VTABLE: u32 = 0x10d8;
const VT_LOAD_SHAPE: u32 = 0x170;
/// The old frame (`0xe0` bytes) with the `0x70`-byte pack name at its base.
const LOAD_TEXTURES_FRAME: u32 = 0xe0;
const PACK_NAME_BYTES: usize = 0x70;
/// `UITextureBank`: source data at `+0`, shape id array at `+4` (count at `+8`), element records
/// (`0x20` bytes) at `+0xc` (count at `+0x10`).
const BANK_DATA: u32 = 0x0;
const BANK_IDS: u32 = 0x4;
const BANK_ID_COUNT: u32 = 0x8;
const BANK_ELEMS: u32 = 0xc;
const BANK_ELEM_COUNT: u32 = 0x10;
const ELEM_STRIDE: u32 = 0x20;
/// The shape pack: shape count at `+8`, `(offset, _)` directory entries from `+0x14`.
const PACK_SHAPE_COUNT: u32 = 0x8;
const PACK_DIRECTORY: u32 = 0x14;
const PACK_DIR_STRIDE: u32 = 8;
/// The source data: element count at `+0`, `0x18`-byte source records from `+4`.
const SRC_FIRST: u32 = 0x4;
const SRC_STRIDE: u32 = 0x18;
const ONE_BITS: u64 = 0x3f80_0000;

// --- Guest data and layouts. -------------------------------------------------------------------

/// `cUIListBox`: vtable at `+8`, flags byte at `+0x74`, static colour at `+0x88`, 32
/// `0x14`-byte entries from `+0x98`, entry count and current entry bytes at `+0x318`/`+0x319`.
const OBJ_VTABLE: u32 = 0x08;
const LIST_BOX_FLAGS: u32 = 0x74;
const LIST_BOX_STATIC_COLOUR: u32 = 0x88;
const LIST_BOX_ENTRIES: u32 = 0x98;
const LIST_BOX_ENTRY_STRIDE: u32 = 0x14;
const LIST_BOX_ENTRY_COUNT: u32 = 32;
const LIST_BOX_ROW_BYTES: u64 = 0x280;
const LIST_BOX_COUNT: u32 = 0x318;
const LIST_BOX_CURRENT: u32 = 0x319;
const VT_LIST_BOX: u32 = 0x0049_4798;
/// The shared static colour word copied to `+0x88` (`gStaticColour`).
const STATIC_COLOUR: u32 = 0x004c_66c8;

/// `cUIFontSet`: signed count byte at `+0x34`, `0xc`-byte entries from `+4`; each entry has its
/// name pointer at `+4` and its created font at `+8`.
const FONT_SET_COUNT: u32 = 0x34;
const FONT_SET_ENTRIES: u32 = 0x4;
const FONT_SET_ENTRY_STRIDE: u32 = 0xc;
const FONT_SET_ENTRY_NAME: u32 = 0x4;
const FONT_SET_ENTRY_FONT: u32 = 0x8;

/// Font pack (`UIFontSet_ParseFontPack`): `8 + step`-byte entries from `+4`; each entry has its
/// key at `+0`, its step at `+4` and its name pointer at `+8`.
const PACK_FIRST_ENTRY: u32 = 0x4;
const PACK_ENTRY_KEY: u32 = 0x0;
const PACK_ENTRY_STEP: u32 = 0x4;
const PACK_ENTRY_NAME: u32 = 0x8;
const PACK_ENTRY_HEADER: u32 = 0x8;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`, unset lanes zeroed)
/// and return its whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- cUIGroup_Load (0x398618). -----------------------------------------------------------------

/// `void cUIGroup_Load(cUIGroup* self, tUIBaseObject* data)` (0x398618): forward the whole
/// incoming `self` and `data` lanes to `UIObject_Load` (0x39fe00), returning its whole `v0`.
pub fn ui_group_load(c: &mut Cpu, this: u64, data: u64) -> R<u64> {
    call_full(c, UI_OBJECT_LOAD, [this, data, 0, 0, 0, 0, 0, 0])
}

fn a_c_ui_group_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_group_load(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

// --- UIListBox_ctor (0x399768). ----------------------------------------------------------------

/// `UIListBox* UIListBox_ctor(UIListBox* self, a1, a2)` (0x399768): `UIObject_ctor(self, a1, a2)`,
/// the list-box vtable at `+8`, flags `(flags | 4) & 0xc4` at `+0x74`, clear the 32 `0x14`-byte
/// entries from `+0x98`, clear the count/current bytes at `+0x318`/`+0x319`, `memset(entries, 0,
/// 0x280)` and copy the 16-byte static colour to `+0x88`; returns the whole incoming `self`.
pub fn ui_list_box_ctor_w244(c: &mut Cpu, this_full: u64, a1: u64, a2: u64) -> R<u64> {
    let this = this_full as u32;
    call_full(c, UI_OBJECT_CTOR, [this_full, a1, a2, 0, 0, 0, 0, 0])?;
    let flags = c.lbu(this.wrapping_add(LIST_BOX_FLAGS)) as u32;
    let flags = (flags | 0x4) & 0xc4;
    c.sw(this.wrapping_add(OBJ_VTABLE), VT_LIST_BOX as u64);
    c.sb(this.wrapping_add(LIST_BOX_FLAGS), flags as u64);
    let mut entry = this.wrapping_add(LIST_BOX_ENTRIES);
    for _ in 0..LIST_BOX_ENTRY_COUNT {
        c.sw(entry, 0);
        c.sw(entry.wrapping_add(0x4), 0);
        c.sw(entry.wrapping_add(0x8), 0);
        c.sw(entry.wrapping_add(0xc), 0);
        c.sb(entry.wrapping_add(0x10), 0);
        entry = entry.wrapping_add(LIST_BOX_ENTRY_STRIDE);
    }
    c.sb(this.wrapping_add(LIST_BOX_COUNT), 0);
    c.sb(this.wrapping_add(LIST_BOX_CURRENT), 0);
    let rows = sx(this.wrapping_add(LIST_BOX_ENTRIES));
    call_full(c, MEMSET, [rows, 0, LIST_BOX_ROW_BYTES, 0, 0, 0, 0, 0])?;
    let lo = Addr(STATIC_COLOUR).read_u64_unaligned(c);
    let hi = Addr(STATIC_COLOUR.wrapping_add(8)).read_u64_unaligned(c);
    Addr(this.wrapping_add(LIST_BOX_STATIC_COLOUR)).write_u64_unaligned(c, lo);
    Addr(this.wrapping_add(LIST_BOX_STATIC_COLOUR.wrapping_add(8))).write_u64_unaligned(c, hi);
    Ok(this_full)
}

fn a_ui_list_box_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_list_box_ctor_w244(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

// --- UIFontSet_LoadFonts (0x398568). -----------------------------------------------------------

/// `void UIFontSet_LoadFonts(cUIFontSet* self)` (0x398568): for each of the signed `+0x34` count
/// entries, allocate `0x84` bytes with tag `0x4a4780` through `EA_MemAllocNamed`, construct the
/// font from the entry's name pointer (`+4`) with `FONT_CTOR(font, name, 0)` and store the
/// constructor's `v0` at the entry's font slot (`+8`); leaves the loop's final `v0` (the signed
/// count when skipped, 0 after the loop).
pub fn ui_font_set_load_fonts_811(c: &mut Cpu, this: u32) -> R<u64> {
    let count = c.lb(this.wrapping_add(FONT_SET_COUNT));
    let mut v0 = count;
    let mut i: u32 = 0;
    let mut entry = this.wrapping_add(FONT_SET_ENTRIES);
    if count as i64 > 0 {
        loop {
            let j = ((i << 24) as i32 >> 24) as u32;
            let font = call_full(c, EA_MEM_ALLOC_NAMED, [0x84, 0x004a_4780, 0, 0, 0, 0, 0, 0])?;
            i = i.wrapping_add(1);
            let name = c.lw(entry.wrapping_add(FONT_SET_ENTRY_NAME));
            let ctor = call_full(c, FONT_CTOR, [font, name, 0, 0, 0, 0, 0, 0])?;
            let entry_at = this
                .wrapping_add(j.wrapping_mul(FONT_SET_ENTRY_STRIDE))
                .wrapping_add(FONT_SET_ENTRIES);
            c.sw(entry_at.wrapping_add(FONT_SET_ENTRY_FONT), ctor);
            let count = c.lb(this.wrapping_add(FONT_SET_COUNT)) as i64;
            let more = (sx(i) as i64) < count;
            entry = entry.wrapping_add(FONT_SET_ENTRY_STRIDE);
            v0 = more as u64;
            if !more {
                break;
            }
        }
    }
    Ok(v0)
}

fn a_ui_font_set_load_fonts(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_font_set_load_fonts_811(c, arg(c, 0));
    done_u64(c, ra, r);
}

// --- UIFontSet_ParseFontPack (0x3984e8). -------------------------------------------------------

/// `void UIFontSet_ParseFontPack(cUIFontSet* self, u32* pack)` (0x3984e8): store `*self = pack`
/// (low word), then while the pack count (`pack[0]`, re-read through `*self` each round) is
/// nonzero and `i < count`, call `UIFontSet_AddFont(self, i, entry+8, entry[0])` for the current
/// `step + 8`-byte entry and advance to the next. Leaves `v0` as the initial count when skipped or
/// the last `*self` pack pointer when the loop ran.
pub fn ui_font_set_parse_font_pack(c: &mut Cpu, this_full: u64, pack_full: u64) -> R<u64> {
    let set = this_full as u32;
    let pack = pack_full as u32;
    c.sw(set, pack_full);
    let mut entry = pack.wrapping_add(PACK_FIRST_ENTRY);
    let mut v0 = c.lw(pack);
    let mut i: u32 = 0;
    if v0 != 0 {
        loop {
            let key = c.lw(entry.wrapping_add(PACK_ENTRY_KEY));
            let name = sx(entry.wrapping_add(PACK_ENTRY_NAME));
            call_full(
                c,
                FONT_SET_ADD_FONT,
                [this_full, sx(i), name, key, 0, 0, 0, 0],
            )?;
            i = i.wrapping_add(1);
            let pack_now = c.lw(set);
            let step = c.lw(entry.wrapping_add(PACK_ENTRY_STEP));
            let count = c.lw(pack_now as u32);
            let more = sx(i) < count;
            entry = entry.wrapping_add((step as u32).wrapping_add(PACK_ENTRY_HEADER));
            v0 = pack_now;
            if !more {
                break;
            }
        }
    }
    Ok(v0)
}

fn a_ui_font_set_parse_font_pack(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_font_set_parse_font_pack(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

// --- UIIcon_SwapWords (0x398a60). --------------------------------------------------------------

/// `void SwapFloats(float* a, float* b)` (0x398a60): load both 32-bit words, then store the
/// second word at `a` and the first at `b` (aliasing pointers leave the word unchanged). Leaves
/// `v0` untouched.
pub fn ui_icon_swap_words(c: &mut Cpu, a: u32, b: u32) {
    let b_word = c.lw(b) as u32;
    let a_word = c.lw(a) as u32;
    c.sw(a, b_word as u64);
    c.sw(b, a_word as u64);
}

fn a_ui_icon_swap_words(c: &mut Cpu) {
    ui_icon_swap_words(c, arg(c, 0), arg(c, 1));
    ret(c);
}

// --- UIEngine_LoadTextures (0x398138). ---------------------------------------------------------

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

/// `void UIEngine_LoadTextures(UITextureBank* bank, int id, UITexData* data)` (0x398138,
/// `cUITextureBank_setData`): load the screen's pack (`FILE_loadpack(sprintf(fmt, id),
/// 0x3000100)`), allocate the bank's shape id array (`bank+4`, count at `bank+8` from the pack)
/// filled with `-1`, upload every shape with a nonzero directory offset through the UI engine's
/// vtable slot `0x170` into it, free the pack, then store `data` at `bank+0`, allocate and
/// initialise `count` 32-byte element records (`bank+0xc`, count at `bank+0x10`: id `-1`, scales
/// `1.0`, zero offsets), `memset` them to `0xff` (`count * 4` bytes, as the old body does) and
/// fill each from its `0x18`-byte source record (the shape id looked up by the byte at `+5`).
/// The shape and element loops re-read the bank words each round, as the old body does.
pub fn ui_engine_load_textures(c: &mut Cpu, bank_full: u64, id_full: u64, data_full: u64) -> R<()> {
    let bank = bank_full as u32;
    let data = data_full as u32;

    // sprintf(name, fmt, id); FILE_loadpack(name, 0x3000100). The name buffer is lent to the call.
    let name_text = sprintf_guest_format(c, TEXTURE_NAME_FORMAT, &[Arg::Int(id_full)]);
    let pack = with_stack(c, LOAD_TEXTURES_FRAME, |c, name| {
        if name_text.len() + 1 > PACK_NAME_BYTES {
            let pc = c.pc;
            c.fatal(
                pc,
                "UIEngine_LoadTextures: a pack name overran its 0x70-byte buffer",
            );
            return Ok(0);
        }
        for (i, b) in name_text.iter().enumerate() {
            c.sb(name.wrapping_add(i as u32), *b as u64);
        }
        c.sb(name.wrapping_add(name_text.len() as u32), 0);
        call_full(c, FILE_LOADPACK, [sx(name), PACK_FLAGS, 0, 0, 0, 0, 0, 0])
    })?;
    let pack_lo = pack as u32;

    // The shape id array: one word per shape, all 0xffffffff.
    let shapes = c.lw(pack_lo.wrapping_add(PACK_SHAPE_COUNT));
    c.sw(bank.wrapping_add(BANK_ID_COUNT), shapes);
    let ids = call_full(
        c,
        OPERATOR_NEW,
        [sx((shapes as u32) << 2), TEXTURE_IDS_TAG, 0, 0, 0, 0, 0, 0],
    )?;
    c.sw(bank.wrapping_add(BANK_IDS), ids);
    let id_bytes = sx((c.lw(bank.wrapping_add(BANK_ID_COUNT)) as u32) << 2);
    call_full(c, MEMSET, [ids, 0xff, id_bytes, 0, 0, 0, 0, 0])?;

    // Upload every shape that has a directory offset.
    let mut entry = pack_lo.wrapping_add(PACK_DIRECTORY);
    if (c.lw(bank.wrapping_add(BANK_ID_COUNT)) as i64) > 0 {
        let mut i: u32 = 0;
        loop {
            let offset = c.lw(entry) as u32;
            let shape = sx(pack_lo.wrapping_add(offset));
            let engine = c.lw((c.g[GP][0] as u32).wrapping_sub(GP_UI_ENGINE)) as u32;
            if shape != 0 {
                let vt = c.lw(engine.wrapping_add(ENGINE_VTABLE)) as u32;
                let delta = c.lh(vt.wrapping_add(VT_LOAD_SHAPE)) as u32;
                let func = c.lw(vt.wrapping_add(VT_LOAD_SHAPE + 4)) as u32;
                // The engine's slot-0x170 method: (engine, shape, page, 0, 1, -1).
                let tex = call_full(
                    c,
                    func,
                    [
                        sx(engine.wrapping_add(delta)),
                        shape,
                        SHAPE_PAGE,
                        0,
                        1,
                        u64::MAX,
                        0,
                        0,
                    ],
                )?;
                let ids = c.lw(bank.wrapping_add(BANK_IDS)) as u32;
                c.sw(ids.wrapping_add(i << 2), tex);
            }
            i = i.wrapping_add(1);
            let more = (sx(i) as i64) < (c.lw(bank.wrapping_add(BANK_ID_COUNT)) as i64);
            entry = entry.wrapping_add(PACK_DIR_STRIDE);
            if !more {
                break;
            }
        }
    }
    call_full(c, MEM_FREE, [pack, 0, 0, 0, 0, 0, 0, 0])?;

    // The element records.
    c.sw(bank.wrapping_add(BANK_DATA), data_full);
    let count = c.lw(data);
    c.sw(bank.wrapping_add(BANK_ELEM_COUNT), count);
    let elems = call_full(
        c,
        OPERATOR_NEW,
        [sx((count as u32) << 5), TEXTURE_ELEMS_TAG, 0, 0, 0, 0, 0, 0],
    )?;
    if count != 0 {
        // Initialise every record: id -1, 1.0 scales, zero offsets (+0x1c is left alone).
        let mut rec = elems as u32;
        let mut left = (count as u32).wrapping_sub(1);
        loop {
            c.sw(rec, u64::MAX);
            c.sw(rec.wrapping_add(0x4), ONE_BITS);
            c.sw(rec.wrapping_add(0x8), ONE_BITS);
            c.sw(rec.wrapping_add(0xc), 0);
            c.sw(rec.wrapping_add(0x10), 0);
            c.sw(rec.wrapping_add(0x14), ONE_BITS);
            c.sw(rec.wrapping_add(0x18), ONE_BITS);
            left = left.wrapping_sub(1);
            rec = rec.wrapping_add(ELEM_STRIDE);
            if left == u32::MAX {
                break;
            }
        }
    }
    c.sw(bank.wrapping_add(BANK_ELEMS), elems);
    let elem_bytes = sx((c.lw(bank.wrapping_add(BANK_ELEM_COUNT)) as u32) << 2);
    let elems_now = c.lw(bank.wrapping_add(BANK_ELEMS));
    call_full(c, MEMSET, [elems_now, 0xff, elem_bytes, 0, 0, 0, 0, 0])?;

    // Fill each record from its source record.
    if (c.lw(bank.wrapping_add(BANK_ELEM_COUNT)) as i64) > 0 {
        let mut src = data.wrapping_add(SRC_FIRST);
        let mut j: u32 = 0;
        loop {
            let at = j << 5;
            let rec = |c: &mut Cpu| (c.lw(bank.wrapping_add(BANK_ELEMS)) as u32).wrapping_add(at);
            for (from, to) in [(0xc, 0xc), (0x8, 0x10), (0x14, 0x18), (0x10, 0x14)] {
                let word = c.lw(src.wrapping_add(from));
                let dst = rec(c);
                c.sw(dst.wrapping_add(to), word);
            }
            j = j.wrapping_add(1);
            let key = c.lw(src);
            let dst = rec(c);
            c.sw(dst.wrapping_add(0x1c), key);
            let tex = c.lbu(src.wrapping_add(5)) as u32;
            let ids = c.lw(bank.wrapping_add(BANK_IDS)) as u32;
            let dst = rec(c);
            let shape_id = c.lw(ids.wrapping_add(tex << 2));
            c.sw(dst, shape_id);
            let more = (j as i32 as i64) < (c.lw(bank.wrapping_add(BANK_ELEM_COUNT)) as i64);
            src = src.wrapping_add(SRC_STRIDE);
            if !more {
                break;
            }
        }
    }
    Ok(())
}

fn a_ui_engine_load_textures(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_engine_load_textures(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- UIListBox_Render (0x399f00). --------------------------------------------------------------

const LIST_BOX_GET_MODE_ENTRY: u32 = 0x0039_9920;
const GP_RENDERER: u32 = 0x854;
const RENDERER_VTABLE: u32 = 0x10d8;
const VT_DRAW_STRIP: u32 = 0x248;
const VT_DRAW_QUAD: u32 = 0x238;
const RENDER_FRAME: u32 = 0x1d0;
const RENDER_VERTS: u32 = 0x50;
const VERT_STRIDE: u32 = 0x30;
const ONE_WORD: u32 = 0x3f80_0000;

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn rf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.lw(a) as u32)
}

fn wf(c: &mut Cpu, a: u32, v: FpuF32) {
    c.sw(a, v.0 as u64);
}

/// `void UIListBox_Render(UIListBox* self, float x, float y)` (0x399f00): draw the selected
/// string (the first one when flag `+0x74` bit 4 is set) with the mode's font: the font's scaled
/// size (`+0x38/+0x3c` = `+0x30/+0x34` times the box scale), colour (highlight `+0x88` when
/// flags `+0x14` bit 5 and `+0x74` bit 5, else `+0x1c`) and shadow (`+0x74` bit 2: colour from
/// `+0x78` with the red of `+0x1c`, offset `(2, 2)`; else offset 0), aligned at `pos + (x, y)`.
/// When the owner's state data has bit 26 set, also draw the box outline at the aligned
/// position: a closed five-vertex red line strip (slot `+0x248`), or, when the text is wider than
/// the box, a four-vertex dark red quad (slot `+0x238`, after storing `-1` at the render state's
/// `+0x10`). Nothing happens without a font or without items (`+0x318`).
pub fn ui_list_box_render(c: &mut Cpu, this_full: u64, x: FpuF32, y: FpuF32) -> R<()> {
    let this = this_full as u32;
    let font_full = call_full(c, LIST_BOX_GET_MODE_ENTRY, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    if font_full == 0 || c.lbu(this.wrapping_add(0x318)) == 0 {
        return Ok(());
    }
    let font = font_full as u32;

    // Scale, colour and shadow of the font.
    let scale = [
        rf(c, this.wrapping_add(0x50)),
        rf(c, this.wrapping_add(0x54)),
    ];
    let (f30, f34) = (
        rf(c, font.wrapping_add(0x30)),
        rf(c, font.wrapping_add(0x34)),
    );
    wf(c, font.wrapping_add(0x38), f30 * scale[0]);
    wf(c, font.wrapping_add(0x3c), f34 * scale[1]);
    let mut highlight = bit(rd32(c, this.wrapping_add(0x14)), 5);
    if highlight {
        highlight = bit(rd32(c, this.wrapping_add(0x74)), 5);
    }
    crate::uitext::copy16(
        c,
        this.wrapping_add(if highlight { 0x88 } else { 0x1c }),
        font.wrapping_add(0x40),
    );
    if bit(rd32(c, this.wrapping_add(0x74)), 2) {
        set_font_shadow(c, this, font, 0x4000_0000_4000_0000);
    } else {
        Addr(font.wrapping_add(0x28)).write_u64_unaligned(c, 0);
    }

    // The string: the first, or the selected entry (0x14 bytes each from +0x9c).
    let text_full = if rd32(c, this.wrapping_add(0x74)) & 0x10 == 0 {
        let index = c.lbu(this.wrapping_add(0x319)) as u32;
        c.lw(this
            .wrapping_add(index.wrapping_mul(0x14))
            .wrapping_add(0x9c))
    } else {
        c.lw(this.wrapping_add(0x9c))
    };
    let text = text_full as u32;

    // Measure (an owned core), then align and draw.
    set_draw_layer(c, this);
    let rect = font_measure_value(c, font, text, false, scale[0], scale[1]);
    let over = rf(c, this.wrapping_add(0x60)).lt(rect.x1);
    let height = FpuF32::from_i32(rd32(c, font.wrapping_add(0x14)) as i32);
    let font_scale_y = rf(c, font.wrapping_add(0x34));
    let box_scale_y = rf(c, this.wrapping_add(0x54));
    let (own_x, own_y) = (
        rf(c, this.wrapping_add(0x44)),
        rf(c, this.wrapping_add(0x48)),
    );
    let line_height = height * font_scale_y;
    let at = align_value(
        rd32(c, this.wrapping_add(0x14)),
        [own_x + x, own_y + y],
        [rect.x1, box_scale_y * line_height],
    );
    draw_text(c, font_full, text_full, at)?;

    // The debug outline: owner -> engine +0xd0 -> state data +0x10 -> word +0x10, bit 26.
    let engine = rd32(c, this.wrapping_add(0x5c));
    let state = rd32(c, engine.wrapping_add(0xd0));
    let data = rd32(c, state.wrapping_add(0x10));
    let loc = rd32(c, data.wrapping_add(0x10));
    if loc == 0 || !bit(rd32(c, loc), 26) {
        return Ok(());
    }
    let corner = [
        FpuF32(rd32(c, this.wrapping_add(0x44))) + x,
        FpuF32(rd32(c, this.wrapping_add(0x48))) + y,
    ];
    let z = rd32(c, this.wrapping_add(0x4c));
    let size = [
        rf(c, this.wrapping_add(0x60)),
        rf(c, this.wrapping_add(0x64)),
    ];
    let q = align_value(rd32(c, this.wrapping_add(0x14)), corner, size);
    set_draw_layer(c, this);

    let (n, alpha, red, slot) = if over {
        let renderer = rd32(c, (c.g[GP][0] as u32).wrapping_sub(GP_RENDERER));
        let state = rd32(c, renderer.wrapping_add(0xe84));
        c.sh(state.wrapping_add(0x10), u64::MAX);
        (4u32, 0x40u32, 0x80u32, VT_DRAW_QUAD)
    } else {
        (5u32, 0xff, 0xff, VT_DRAW_STRIP)
    };
    // The vertex positions (the closed outline: all at the corner, then widened).
    let mut pos = [[q[0], q[1]]; 5];
    let (w, h) = (
        rf(c, this.wrapping_add(0x60)),
        rf(c, this.wrapping_add(0x64)),
    );
    if over {
        pos[1][0] = pos[1][0] + w;
        pos[2][1] = pos[2][1] + h;
        pos[3][0] = pos[3][0] + w;
        pos[3][1] = pos[3][1] + h;
    } else {
        pos[1][0] = pos[1][0] + w;
        pos[2][0] = pos[2][0] + w;
        pos[2][1] = pos[2][1] + h;
        pos[3][1] = pos[3][1] + h;
    }
    with_stack(c, RENDER_FRAME, |c, sp0| {
        // Real boundary: the renderer's draw slot reads this vertex buffer.
        let verts = sp0.wrapping_add(RENDER_VERTS);
        for (i, p) in pos.iter().enumerate().take(n as usize) {
            let v = verts.wrapping_add(VERT_STRIDE * i as u32);
            c.sw(v, 0);
            c.sw(v.wrapping_add(4), 0);
            c.sw(v.wrapping_add(8), ONE_WORD as u64);
            c.sw(v.wrapping_add(0x10), red as u64);
            c.sw(v.wrapping_add(0x14), 0);
            c.sw(v.wrapping_add(0x18), 0);
            c.sw(v.wrapping_add(0x1c), alpha as u64);
            c.sw(v.wrapping_add(0x20), p[0].0 as u64);
            c.sw(v.wrapping_add(0x24), p[1].0 as u64);
            c.sw(v.wrapping_add(0x28), z as u64);
            c.sw(v.wrapping_add(0x2c), ONE_WORD as u64);
        }
        let renderer = rd32(c, (c.g[GP][0] as u32).wrapping_sub(GP_RENDERER));
        let vt = rd32(c, renderer.wrapping_add(RENDERER_VTABLE));
        let delta = c.lh(vt.wrapping_add(slot)) as u32;
        let draw = rd32(c, vt.wrapping_add(slot + 4));
        call_full(
            c,
            draw,
            [
                sx(renderer.wrapping_add(delta)),
                n as u64,
                sx(verts),
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        Ok(())
    })
}

fn a_ui_list_box_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_list_box_render(c, arg64(c, 0), farg(c, 0), farg(c, 1));
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0039_8618, a_c_ui_group_load, "cUIGroup_Load"),
    (0x0039_9768, a_ui_list_box_ctor, "UIListBox_ctor"),
    (0x0039_8568, a_ui_font_set_load_fonts, "UIFontSet_LoadFonts"),
    (
        0x0039_84e8,
        a_ui_font_set_parse_font_pack,
        "UIFontSet_ParseFontPack",
    ),
    (0x0039_8a60, a_ui_icon_swap_words, "UIIcon_SwapWords"),
    (0x0039_9f00, a_ui_list_box_render, "UIListBox_Render"),
    (
        0x0039_8138,
        a_ui_engine_load_textures,
        "UIEngine_LoadTextures",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n28/gates.tsv` row `uiengine_3`).
    const GATE: u32 = DATA + 0x4020;
    const MAGIC: u32 = 0x5e28_0005;

    /// Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const BASE: u32 = DATA + 0x174_0000;
    const CFG: u32 = BASE;
    const CFG_ALLOC_RET: u32 = CFG + 0x00;
    const CFG_FONT_RET: u32 = CFG + 0x08;
    const CFG_MUTATE: u32 = CFG + 0x10;
    const CFG_NEXT_PACK: u32 = CFG + 0x14;
    const RESULT: u32 = BASE + 0x100;
    const THIS: u32 = BASE + 0x1000;
    const TEXT: u32 = BASE + 0x2000;
    const PACK: u32 = BASE + 0x3000;
    const PACK2: u32 = BASE + 0x3400;
    const FONT: u32 = BASE + 0x4000;
    /// The font-pack count word (the body only reads it through the pack pointer).
    const PACK_COUNT: u32 = 0x0;
    /// The live static-colour global read by the list-box constructor.
    const COLOUR: u32 = 0x004c_66c8;

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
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

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT + 8, 0);
        for i in 0..(0x40 / 4) {
            put32(c, CFG + 4 * i, 0);
        }
        arm(c);
        r
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_ui_object_load(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ui_object_load),
                ssx3_ee::s13::f_0039fe00__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        c.g[V0][0] = fakes::mix(a0 ^ a1.rotate_left(17) ^ 0x1111);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ui_object_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ui_object_ctor),
                ssx3_ee::s13::f_0039fb30__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        let t = a0 as u32;
        let v = fakes::mix(a0 ^ a1.rotate_left(17) ^ a2.rotate_left(41) ^ 0x2468);
        c.bus.write32(t.wrapping_add(0x08), v as u32);
        c.bus.write8(t.wrapping_add(0x74), (v >> 8) as u8);
        c.bus.write32(t.wrapping_add(0x98), v as u32);
        c.bus.write32(t.wrapping_add(0x318), v as u32);
        c.g[V0][0] = a0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_memset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_memset),
                ssx3_ee::s15::f_00416210__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        let v = fakes::mix(a0 ^ a1 ^ a2 ^ 0x3344);
        c.bus.write32(a0 as u32, v as u32);
        c.g[V0][0] = a0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_mem_alloc_named(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mem_alloc_named),
                ssx3_ee::s10::f_00317d70__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG_ALLOC_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_font_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_font_ctor),
                ssx3_ee::s12::f_003915e8__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG_FONT_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_add_font(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_add_font),
                ssx3_ee::s13::f_003984b0__generated,
            );
        }
        if c.bus.read32(CFG_MUTATE) != 0 {
            let next = c.bus.read32(CFG_NEXT_PACK);
            let set = c.g[A0][0] as u32;
            c.bus.write32(set, next);
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        let a3 = c.g[A3][0];
        c.g[V0][0] = fakes::mix(a0 ^ a1 ^ a2 ^ a3 ^ 0x4455);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FE00),
            fake_ui_object_load,
            prev_cell(fake_ui_object_load),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FB30),
            fake_ui_object_ctor,
            prev_cell(fake_ui_object_ctor),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416210),
            fake_memset,
            prev_cell(fake_memset),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
            fake_mem_alloc_named,
            prev_cell(fake_mem_alloc_named),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s12::OVERRIDE_003915E8),
            fake_font_ctor,
            prev_cell(fake_font_ctor),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s13::OVERRIDE_003984B0),
            fake_add_font,
            prev_cell(fake_add_font),
        );
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! pair_u64 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
                c.bus.write64(RESULT + 8, c.pc as u64);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
                c.bus.write64(RESULT + 8, c.pc as u64);
            }
        };
    }

    // --- cUIGroup_Load. ------------------------------------------------------------------------
    // Branches: none in the wrapper; whole 64-bit self/data lanes (canonical and noncanonical
    // high halves) forwarded to the gated UIObject_Load fake, whose whole v0 is returned.
    pair_u64!(
        old_ui_group_load,
        new_ui_group_load,
        ssx3_ee::s13::f_00398618__generated,
        a_c_ui_group_load
    );

    #[test]
    fn c_ui_group_load_boundary() {
        fakes::boundary_mapped(
            old_ui_group_load,
            new_ui_group_load,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_8618);
                c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2 + 1) | TEXT as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UIListBox_ctor. -----------------------------------------------------------------------
    // Branches: fixed 32-row entry loop; flags byte `(b | 4) & 0xc4` from the ctor fake's write;
    // 4- and 8-byte-aligned objects (unaligned colour copy); colour copy of both qwords; ctor and
    // memset call order (the fakes write markers the body must overwrite/keep in order); whole
    // a0/a1/a2 lanes forwarded and whole a0 returned.
    pair_u64!(
        old_ui_list_box_ctor,
        new_ui_list_box_ctor,
        ssx3_ee::s13::f_00399768__generated,
        a_ui_list_box_ctor
    );

    #[test]
    fn ui_list_box_ctor_boundary() {
        fakes::boundary_mapped(
            old_ui_list_box_ctor,
            new_ui_list_box_ctor,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_9768);
                let this = THIS + 4 * (seed % 2);
                fill(c, &mut r, THIS, 0x360 / 4);
                put64(c, COLOUR, full64(&mut r));
                put64(c, COLOUR + 8, full64(&mut r));
                let a1 = high_bits(&mut r, seed / 3 + 1) | (r.next_u32() as u64 | 1);
                let a2 = high_bits(&mut r, seed / 5 + 2) | (r.next_u32() as u64 | 1);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = a1;
                c.g[A2][0] = a2;
                c.g[A3][0] = 0;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UIFontSet_LoadFonts. ------------------------------------------------------------------
    // Branches: signed count -1, -128, 0 (skip; v0 keeps the signed count) and 1, 2, 3, 4
    // iterations (v0 = 0); zero/nonzero entry name pointers; whole 64-bit allocator result
    // forwarded to the font constructor; the constructor's result (distinct from the allocation,
    // with high bits) stored as its low word at the entry's +8 font slot.
    pair_u64!(
        old_ui_font_set_load_fonts,
        new_ui_font_set_load_fonts,
        ssx3_ee::s13::f_00398568__generated,
        a_ui_font_set_load_fonts
    );

    #[test]
    fn ui_font_set_load_fonts_boundary() {
        fakes::boundary_mapped(
            old_ui_font_set_load_fonts,
            new_ui_font_set_load_fonts,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_8568);
                fill(c, &mut r, THIS, 0x100 / 4);
                let count: i8 = [-1, -128, 0, 1, 2, 3, 4][(seed % 7) as usize];
                put8(c, THIS + FONT_SET_COUNT, count as u8);
                let n = count.max(0).min(4) as u32;
                for i in 0..n {
                    let e = THIS + FONT_SET_ENTRIES + i * FONT_SET_ENTRY_STRIDE;
                    let name = if (seed + i) % 5 == 0 { 0 } else { TEXT + 4 * i };
                    put32(c, e + FONT_SET_ENTRY_NAME, name);
                }
                let alloc = high_bits(&mut r, seed) | ((FONT + 0x40 * (seed % 4)) as u64);
                let font =
                    high_bits(&mut r, seed / 3 + 1) | ((FONT + 0x10 + 0x20 * (seed % 5)) as u64);
                put64(c, CFG_ALLOC_RET, alloc);
                put64(c, CFG_FONT_RET, font);
                c.g[A0][0] = high_bits(&mut r, seed / 5 + 2) | THIS as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = 0;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UIFontSet_ParseFontPack. --------------------------------------------------------------
    // Branches: pack count 0 (skip; v0 = 0) and 1..3 entries; entry steps 0, 4, 0x10, 0x18; a
    // fake AddFont that rewrites `*self` to a second pack (count 1 or 2) for some seeds, exercising
    // the pack-pointer re-read, the loop bound and the final v0 = the last `*self` pointer; whole
    // incoming a0 forwarded with the key/i/name arguments; noncanonical pack high halves ignored.
    // Unreached: a negative/nonzero initial count would spin in the old body.
    pair_u64!(
        old_ui_font_set_parse_font_pack,
        new_ui_font_set_parse_font_pack,
        ssx3_ee::s13::f_003984e8__generated,
        a_ui_font_set_parse_font_pack
    );

    #[test]
    fn ui_font_set_parse_font_pack_boundary() {
        fakes::boundary_mapped(
            old_ui_font_set_parse_font_pack,
            new_ui_font_set_parse_font_pack,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_84e8);
                fill(c, &mut r, THIS, 0x40 / 4);
                fill(c, &mut r, PACK, 0x200 / 4);
                fill(c, &mut r, PACK2, 0x40 / 4);
                let count = [0u32, 1, 2, 3][(seed % 4) as usize];
                put32(c, PACK + PACK_COUNT, count);
                let mut e = PACK + PACK_FIRST_ENTRY;
                for i in 0..3 {
                    let step = [0u32, 4, 0x10, 0x18][(seed as usize + i) % 4];
                    put32(c, e + PACK_ENTRY_KEY, r.next_u32());
                    put32(c, e + PACK_ENTRY_STEP, step);
                    e = e.wrapping_add(PACK_ENTRY_HEADER + step);
                }
                let mutate = seed % 5 == 0 && count != 0;
                put32(c, CFG_MUTATE, mutate as u32);
                put32(c, PACK2 + PACK_COUNT, [1u32, 2][(seed % 2) as usize]);
                put32(c, CFG_NEXT_PACK, PACK2);
                c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 3 + 1) | PACK as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UIEngine_LoadTextures. ----------------------------------------------------------------
    // Branches: shape counts -1, 0 (skipped) and 1..4; directory offsets that make the shape
    // pointer zero (the upload is skipped) and nonzero ones (uploads through the engine's slot
    // 0x170 with signed vtable deltas); element counts 0..3 (the record init loop and the copy
    // loop) with random source records; whole 64-bit bank/id/data lanes. The real `sprintf` runs
    // folded inside the old body; the pack pointer is the deterministic fake's answer to the first
    // call (`FILE_loadpack`), so its words are written there. Unreached: a negative element count
    // (the old init loop would run 2^32 rounds).
    const GATE_TEX: u32 = BASE + 0x7000;
    const MAGIC_TEX: u32 = 0x5e47_0001;
    const TEX_BANK: u32 = BASE + 0x5000;
    const TEX_ID: u32 = BASE + 0x5040;
    const TEX_NAME: u32 = BASE + 0x5080;
    const TEX_SRC: u32 = BASE + 0x5100;
    const TEX_ENGINE: u32 = BASE + 0x5800;
    const TEX_VT: u32 = BASE + 0x5a00;

    macro_rules! tex_fake {
        ($name:ident, $target:expr, $shard:ident, $generated:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE_TEX) != MAGIC_TEX {
                    return fall_back(c, prev_cell($name), ssx3_ee::$shard::$generated);
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $target, ra);
            }
        };
    }

    fn tex_fake_loadpack(c: &mut Cpu) {
        if c.bus.read32(GATE_TEX) != MAGIC_TEX {
            return fall_back(
                c,
                prev_cell(tex_fake_loadpack),
                ssx3_ee::s14::f_003e22f0__generated,
            );
        }
        // The comparison skips the stack. Save the name while FILE_loadpack can see it.
        let name = c.g[A0][0] as u32;
        for i in 0..PACK_NAME_BYTES as u32 {
            let b = c.bus.read8(name + i);
            c.bus.write8(TEX_NAME + i, b);
            if b == 0 {
                break;
            }
        }
        fakes::fake(c, FILE_LOADPACK, c.g[RA][0] as u32);
    }

    tex_fake!(tex_fake_new, 0x0031_7e30, s10, f_00317e30__generated);
    tex_fake!(tex_fake_memset, 0x0041_6210, s15, f_00416210__generated);
    tex_fake!(tex_fake_free, 0x0025_23a8, s06, f_002523a8__generated);

    /// `sprintf` runs for real inside the old body (its call subtree is folded away); the typed
    /// side formats natively.
    fn tex_fold_sprintf(c: &mut Cpu) {
        if c.bus.read32(GATE_TEX) != MAGIC_TEX {
            return fall_back(
                c,
                prev_cell(tex_fold_sprintf),
                ssx3_ee::s15::f_00417828__generated,
            );
        }
        fakes::fold(c, ssx3_ee::s15::f_00417828__generated)
    }

    fn arm_tex() {
        use std::ptr::addr_of_mut;
        hook(
            addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E22F0),
            tex_fake_loadpack,
            prev_cell(tex_fake_loadpack),
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
            tex_fake_new,
            prev_cell(tex_fake_new),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416210),
            tex_fake_memset,
            prev_cell(tex_fake_memset),
        );
        hook(
            addr_of_mut!(ssx3_ee::s06::OVERRIDE_002523A8),
            tex_fake_free,
            prev_cell(tex_fake_free),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_00417828),
            tex_fold_sprintf,
            prev_cell(tex_fold_sprintf),
        );
    }

    /// The deterministic fake's answer to call number `n` (see `fakes::fake_det`).
    fn tex_fake_answer(n: u64, target: u32) -> u32 {
        0x0080_0000 + (fakes::mix(n << 32 ^ target as u64) & 0x3fff0) as u32
    }

    fn old_ui_engine_load_textures(c: &mut Cpu) {
        ssx3_ee::s13::f_00398138__generated(c);
    }

    fn new_ui_engine_load_textures(c: &mut Cpu) {
        a_ui_engine_load_textures(c);
    }

    #[test]
    fn ui_engine_load_textures_boundary() {
        arm_tex();
        fakes::boundary(
            old_ui_engine_load_textures,
            new_ui_engine_load_textures,
            96,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC_TEX as u64, 0);
                elf_image(c);
                crate::difftest::put_c_str(c, TEXTURE_NAME_FORMAT, "%s_t.pic");
                c.pc = 0x0039_8138;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                put32(c, GATE_TEX, MAGIC_TEX);
                let pack = tex_fake_answer(0, 0x003e_22f0);
                let shapes: i32 = [0, 1, 2, 3, -1, 4][(seed % 6) as usize];
                put32(c, pack + 8, shapes as u32);
                for i in 0..4u32 {
                    let off = if (seed + i) % 3 == 0 {
                        0u32.wrapping_sub(pack)
                    } else {
                        0x100 + 0x40 * i
                    };
                    put32(c, pack + 0x14 + 8 * i, off);
                }
                put32(c, GAME_GP.wrapping_sub(0x854), TEX_ENGINE);
                put32(c, TEX_ENGINE + 0x10d8, TEX_VT);
                let delta = [0i16, 4, -4, 0x7ffc][(seed / 5 % 4) as usize];
                c.bus.write16(TEX_VT + 0x170, delta as u16);
                put32(c, TEX_VT + 0x174, fakes::FAKE + 0x10);
                fill(c, &mut r, TEX_BANK, 0x20 / 4);
                fill(c, &mut r, TEX_SRC, 0x200 / 4);
                let elems = [0u32, 1, 2, 3][(seed / 6 % 4) as usize];
                put32(c, TEX_SRC, elems);
                let name = format!("pack{}", r.next_u32() % 1000);
                crate::difftest::put_c_str(c, TEX_ID, &name);
                let id = TEX_ID as u64 | high_bits(&mut r, seed / 2);
                c.g[A0][0] = high_bits(&mut r, seed) | TEX_BANK as u64;
                c.g[A1][0] = id;
                c.g[A2][0] = high_bits(&mut r, seed / 3 + 1) | TEX_SRC as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
        );
    }

    // --- UIListBox_Render. ---------------------------------------------------------------------
    // `Font_MeasureTextW` and `UIObject_ApplyAlignment` run for real inside the old body and are
    // folded (the typed side computes both in Rust); `UIListBox_GetModeEntry` and `Font_DrawTextW`
    // are fakes compared by their arguments, the renderer's two draw slots are fake targets whose
    // `f12`/`f13` residue is normalised in the map.
    // Branches: null font and zero item count (nothing drawn); first string (flag bit 4) and the
    // selected entry; highlight (flags14 bit 5 with flag bit 5), plain colour; shadow flag bit 2
    // on and off; all 64 alignment words; outline absent (null location word, bit 26 clear) and
    // present with the text narrower (line strip) and wider (quad) than the box; whole font lane.
    const GATE_LB: u32 = BASE + 0x7010;
    const MAGIC_LB: u32 = 0x5e47_0003;
    const LB_THIS: u32 = BASE + 0x6000;
    const LB_FONT: u32 = BASE + 0x6800;
    const LB_GLYPHS: u32 = BASE + 0x6900;
    const LB_TEXTS: u32 = BASE + 0x6a00;
    const LB_RENDERER: u32 = BASE + 0x6c00;
    const LB_STATE: u32 = BASE + 0x6d00;
    const LB_ENGINE: u32 = BASE + 0x6e00;
    const LB_ESTATE: u32 = BASE + 0x6e40;
    const LB_DATA: u32 = BASE + 0x6e80;
    const LB_LOC: u32 = BASE + 0x6ec0;
    const LB_VT: u32 = BASE + 0x7100;
    const LB_FONT_LANE: u32 = BASE + 0x7020;
    const LB_STRIP: u32 = fakes::FAKE + 0x30;
    const LB_QUAD: u32 = fakes::FAKE + 0x40;

    fn lb_fake_mode_entry(c: &mut Cpu) {
        if c.bus.read32(GATE_LB) != MAGIC_LB {
            return fall_back(
                c,
                prev_cell(lb_fake_mode_entry),
                ssx3_ee::s13::f_00399920__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0039_9920, ra);
        c.g[V0][0] = c.bus.read64(LB_FONT_LANE);
    }

    fn lb_fake_draw_text(c: &mut Cpu) {
        if c.bus.read32(GATE_LB) != MAGIC_LB {
            return fall_back(
                c,
                prev_cell(lb_fake_draw_text),
                ssx3_ee::s12::f_00391e30__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0039_1e30, ra);
    }

    fn lb_fold_measure(c: &mut Cpu) {
        if c.bus.read32(GATE_LB) != MAGIC_LB {
            return fall_back(
                c,
                prev_cell(lb_fold_measure),
                ssx3_ee::s12::f_003921f0__generated,
            );
        }
        fakes::fold(c, ssx3_ee::s12::f_003921f0__generated)
    }

    fn lb_fold_align(c: &mut Cpu) {
        if c.bus.read32(GATE_LB) != MAGIC_LB {
            return fall_back(
                c,
                prev_cell(lb_fold_align),
                ssx3_ee::s13::f_0039feb8__generated,
            );
        }
        fakes::fold(c, ssx3_ee::s13::f_0039feb8__generated)
    }

    fn arm_lb() {
        use std::ptr::addr_of_mut;
        hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_00399920),
            lb_fake_mode_entry,
            prev_cell(lb_fake_mode_entry),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_00391E30),
            lb_fake_draw_text,
            prev_cell(lb_fake_draw_text),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_003921F0),
            lb_fold_measure,
            prev_cell(lb_fold_measure),
        );
        hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FEB8),
            lb_fold_align,
            prev_cell(lb_fold_align),
        );
    }

    fn lb_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == LB_STRIP || r[0] as u32 == LB_QUAD {
            let mut a = *r;
            a[5] = 0;
            a[6] = 0;
            fakes::Map::As(a)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    fn old_ui_list_box_render(c: &mut Cpu) {
        ssx3_ee::s13::f_00399f00__generated(c);
    }

    fn new_ui_list_box_render(c: &mut Cpu) {
        a_ui_list_box_render(c);
    }

    #[test]
    fn ui_list_box_render_boundary() {
        arm_lb();
        fakes::boundary_mapped(
            old_ui_list_box_render,
            new_ui_list_box_render,
            256,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC_LB as u64, 0);
                c.pc = 0x0039_9f00;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                put32(c, GATE_LB, MAGIC_LB);
                let pick = |list: &[u32], n: u32| list[n as usize % list.len()];
                // The font: six glyphs (direct 0x40..0x42, searched 0x70/0x90/0xb0).
                fill(c, &mut r, LB_FONT, 0x100 / 4);
                for i in 0..0x100u32 {
                    c.bus.write8(LB_GLYPHS + i, 0);
                }
                put32(c, LB_FONT, 6);
                put32(c, LB_FONT + 4, LB_GLYPHS);
                put32(
                    c,
                    LB_FONT + 8,
                    if seed / 3 % 2 == 0 { 0 } else { LB_GLYPHS + 60 },
                );
                put32(c, LB_FONT + 0x0c, 0x40);
                put32(c, LB_FONT + 0x10, 0x42);
                put32(c, LB_FONT + 0x14, 6 + seed / 2 % 12);
                let scales = [
                    0x3f80_0000u32,
                    0x3f00_0001,
                    0x4000_0000,
                    0x3fc0_0000,
                    0,
                    0xbf80_0000,
                ];
                put32(c, LB_FONT + 0x30, pick(&scales, seed / 5));
                put32(c, LB_FONT + 0x34, pick(&scales, seed / 7 + 1));
                for (i, code) in [0x40u16, 0x41, 0x42, 0x70, 0x90, 0xb0]
                    .into_iter()
                    .enumerate()
                {
                    let g = LB_GLYPHS + 12 * i as u32;
                    c.bus.write16(g, code);
                    c.bus.write8(g + 2, 6 + i as u8);
                    c.bus.write8(g + 3, 10 + i as u8);
                    c.bus.write8(g + 8, 5 + i as u8);
                    c.bus.write8(g + 9, (-3i8) as u8);
                    c.bus.write8(g + 10, (-5i8) as u8);
                }
                // The list box: two strings, flags, scale, position, box size.
                fill(c, &mut r, LB_THIS, 0x340 / 4);
                let chars = [0x41u16, 0x40, 0x20, 0x42, 0x70, 0x90, 0xb0, 0x80, 0xff];
                for e in 0..2u32 {
                    let at = LB_TEXTS + 0x40 * e;
                    let len = (seed / 3 + e) % 6;
                    for k in 0..len {
                        c.bus
                            .write16(at + 2 * k, chars[((seed / 3 + k * 5) % 9) as usize]);
                    }
                    c.bus.write16(at + 2 * len, 0);
                    put32(c, LB_THIS + 0x9c + 0x14 * e, at);
                }
                c.bus.write8(
                    LB_THIS + 0x318,
                    if seed % 13 == 0 {
                        0
                    } else {
                        1 + (seed % 2) as u8
                    },
                );
                c.bus.write8(LB_THIS + 0x319, (seed / 2 % 2) as u8);
                let flags74 = (r.next_u32() & !0x34)
                    | (seed / 4 % 2) << 2
                    | (seed / 8 % 2) << 4
                    | (seed / 16 % 2) << 5;
                put32(c, LB_THIS + 0x74, flags74);
                let flags14 = (r.next_u32() & !((1 << 5) | (0x3f << 13)))
                    | (seed / 32 % 2) << 5
                    | (seed.wrapping_mul(5) & 0x3f) << 13;
                put32(c, LB_THIS + 0x14, flags14);
                let modest =
                    |r: &mut Rng| (((r.next_u32() % 2048) as f32 - 1024.0) / 64.0).to_bits();
                for off in [0x50u32, 0x54, 0x44, 0x48] {
                    put32(
                        c,
                        LB_THIS + off,
                        if off < 0x58 && off >= 0x50 {
                            pick(&scales, seed / 5 + off)
                        } else {
                            modest(&mut r)
                        },
                    );
                }
                put32(c, LB_THIS + 0x4c, r.next_u32());
                put32(
                    c,
                    LB_THIS + 0x60,
                    if seed / 64 % 2 == 0 { 0.5f32 } else { 1000.0 }.to_bits(),
                );
                put32(c, LB_THIS + 0x64, modest(&mut r));
                // The owner chain to the outline location word.
                put32(c, LB_THIS + 0x5c, LB_ENGINE);
                put32(c, LB_ENGINE + 0xd0, LB_ESTATE);
                put32(c, LB_ESTATE + 0x10, LB_DATA);
                let loc_mode = seed % 3;
                put32(c, LB_DATA + 0x10, if loc_mode == 0 { 0 } else { LB_LOC });
                put32(
                    c,
                    LB_LOC,
                    if loc_mode == 2 {
                        r.next_u32() | (1 << 26)
                    } else {
                        r.next_u32() & !(1 << 26)
                    },
                );
                // The renderer: state stack top and the two draw slots.
                put32(c, GAME_GP.wrapping_sub(0x854), LB_RENDERER);
                put32(c, LB_RENDERER + 0xe84, LB_STATE);
                put32(c, LB_RENDERER + 0x10d8, LB_VT);
                put32(c, LB_STATE + 8, r.next_u32());
                let delta = [0i16, 8, -8, 0x7ff8][(seed / 9 % 4) as usize];
                c.bus.write16(LB_VT + 0x248, delta as u16);
                put32(c, LB_VT + 0x24c, LB_STRIP);
                c.bus.write16(LB_VT + 0x238, delta as u16);
                put32(c, LB_VT + 0x23c, LB_QUAD);
                let lane = if seed % 17 == 0 {
                    0
                } else {
                    high_bits(&mut r, seed + 1) | LB_FONT as u64
                };
                put64(c, LB_FONT_LANE, lane);
                c.g[A0][0] = high_bits(&mut r, seed) | LB_THIS as u64;
                c.f[12] = modest(&mut r);
                c.f[13] = modest(&mut r);
            },
            lb_map,
            &[],
        );
    }

    // --- UIIcon_SwapWords. ---------------------------------------------------------------------
    // Branches: none; distinct and aliased 4-byte pointers; arbitrary word values; high incoming
    // address halves truncated to 32 bits; v0 left untouched.
    pair_u64!(
        old_ui_icon_swap_words,
        new_ui_icon_swap_words,
        ssx3_ee::s13::f_00398a60__generated,
        a_ui_icon_swap_words
    );

    #[test]
    fn ui_icon_swap_words_boundary() {
        fakes::boundary_mapped(
            old_ui_icon_swap_words,
            new_ui_icon_swap_words,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_8a60);
                fill(c, &mut r, TEXT, 0x40 / 4);
                let a_off = seed % 5;
                let b_off = if seed % 4 == 0 {
                    a_off
                } else {
                    (a_off + 1) % 6
                };
                let a = high_bits(&mut r, seed) | (TEXT + 4 * a_off) as u64;
                let b = high_bits(&mut r, seed / 3 + 1) | (TEXT + 4 * b_off) as u64;
                c.g[A0][0] = a;
                c.g[A1][0] = b;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }
}
