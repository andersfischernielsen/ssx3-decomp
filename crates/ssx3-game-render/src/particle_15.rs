//! `particle_15` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-particle-15`): the graphics manager's display-mode search/selection, dither
//! matrix packer, texture-table snapshot, texture lock, phase-2 callback and character-model
//! relocation, and the dynamic emitter data allocation.
//!
//! Guest objects, display-mode and texture tables, the loaded character model and the shared
//! blend history stay in guest RAM at their real layouts, reached through the named offsets below.
//! Calls into code that is still register-level stay `call_full`/`gcall` calls by address with
//! whole 64-bit argument lanes where the old bodies forward whole lanes (`Renderer_SetDisplayMode`
//! also receives its four caller stack words in a scratch frame the size of the old `0x50` frame;
//! `PS2GraphicsMan_LockTexture` forwards whole incoming `a1`..`a3`; `mEmitter_AllocData` forwards
//! its whole incoming `self` to `DynamicEmitter_AllocData` and returns the allocator's whole `v0`).
//!
//! Floats: `PS2GraphicsMan_v109`'s material alpha (`*(float*)(name+0x14) * 128.0f`, `cvt.w.s`)
//! runs on [`FpuF32`] in the old `mul.s`/`cvt.w.s` order; every other value is moved as raw bits.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the `Renderer_SetDisplayMode` stack-argument scratch frame), stale argument registers for
//! callees that ignore them, event back-edge delivery timing (native code charges no cycles, so
//! the 60 Hz boundary fixtures never make an event due), the dead `a0 = -1` / `v1 = count - 1`
//! leftovers of `mEmitter_AllocData`, and incidental `v0` leftovers of void bodies whose callers
//! ignore them (`PS2GraphicsMan_SnapshotTextureTable`, `PS2GraphicsMan_v109`,
//! `mEmitter_AllocData`'s dead branches). Kernel services: none.

use crate::abi::{arg, arg64, ret};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::emitter::{read_dyn_emitter, with_colour_emitter};
use ssx3_game_base::emitter_rings::adopt_colour_ring;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `EA_MemCopy(dst, src, n)` (0x003e6574).
const EA_MEM_COPY: u32 = 0x003e_6574;
/// `TexMan_LockTexture(texMan, a1, a2, a3)` (0x00367cd0).
const TEX_MAN_LOCK_TEXTURE: u32 = 0x0036_7cd0;
/// `Renderer_SetDisplayMode(gfx, ...)` (0x0037bd98).
const RENDERER_SET_DISPLAY_MODE: u32 = 0x0037_bd98;
/// `strncmp(a, b, n)` (0x00416b18).
const STRNCMP: u32 = 0x0041_6b18;
/// `PS2GraphicsMan_GetTextureByName(gfx, name)` (0x003696c8).
const GET_TEXTURE_BY_NAME: u32 = 0x0036_96c8;
/// `PS2GraphicsMan_AllocBlendedMatrixHistory(gfx, blend)` (0x003698e0).
const ALLOC_BLENDED_MATRIX_HISTORY: u32 = 0x0036_98e0;
/// `PS2GraphicsMan_MatchBlendedMatrix(a, b, 0, 0, 0)` (0x00369a78).
const MATCH_BLENDED_MATRIX: u32 = 0x0036_9a78;
/// `DynamicEmitter_AllocData(self)` (0x00370c60).
const DYNAMIC_EMITTER_ALLOC_DATA: u32 = 0x0037_0c60;
/// `operator new(size, tag, flags, align)` (0x00317e30).
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;

// --- Guest layouts and constants. --------------------------------------------------------------

// `cPS2GraphicsMan` fields.
const GM_TEX_MAN: u32 = 0x18f4;
const GM_TEX_USED: u32 = 0x18f8;
const GM_TEX_TABLE: u32 = 0x3838;
const TEX_TABLE_BYTES: u32 = 0x1f40;
const GM_MODE_COUNT: u32 = 0x59c4;
const GM_MODE_CURRENT: u32 = 0x59c8;
const GM_MODE_TABLE: u32 = 0x59cc;
const GM_DITHER: u32 = 0x59e0;
const GM_PHASE2_CALLBACK: u32 = 0x6d0c;
const GM_PHASE2_ARG: u32 = 0x6d10;

// Display-mode record (`0xa4` bytes) fields.
const MODE_STRIDE: u32 = 0xa4;
const MODE_A1: u32 = 0x80;
const MODE_A2: u32 = 0x84;
const MODE_WIDTH: u32 = 0x88;
const MODE_HEIGHT: u32 = 0x8c;
const MODE_PSM: u32 = 0x90;
const MODE_CLUT_PSM: u32 = 0x94;
const MODE_FMT: u32 = 0x98;
const MODE_FLAG: u32 = 0x9c;
const MODE_ID: u32 = 0xa0;

// `mEmitter` allocator tag (its sub-emitter count and data pointer are typed fields now).
#[cfg(test)]
const EMITTER_COUNT: u32 = 0x178;
const EMITTER_DATA_TAG: u32 = 0x0049_2690;

// Character-model relocation header (`sRelHdr_66F0`), record layouts and constants.
const REL_BONES_OFF: u32 = 0x18;
const REL_MATS_OFF: u32 = 0x20;
const REL_LISTS_OFF: u32 = 0x30;
const REL_BLENDS_OFF: u32 = 0x34;
const REL_PBLEND: u32 = 0x38;
const REL_PLIST: u32 = 0x3c;
const REL_F40: u32 = 0x40;
const REL_NBLEND: u32 = 0x44;
const REL_NLIST: u32 = 0x46;
const REL_NMAT: u32 = 0x48;
const REL_NBONE: u32 = 0x4a;
const REL_MAT_STRIDE: u32 = 0x14;
const REL_MAT_FLAGS: u32 = 0x00;
const REL_MAT_TEX: u32 = 0x04;
const REL_MAT_ENV: u32 = 0x08;
const REL_MAT_ALPHA: u32 = 0x0a;
const REL_MAT_COUNT: u32 = 0x0c;
const REL_MAT_SUBS: u32 = 0x10;
#[cfg(test)]
const REL_SUB_STRIDE: u32 = 0x08;
const REL_SUB_ITEMS: u32 = 0x00;
const REL_SUB_COUNT: u32 = 0x04;
#[cfg(test)]
const REL_ITEM_STRIDE: u32 = 0x08;
const REL_ITEM_A: u32 = 0x00;
const REL_ITEM_B: u32 = 0x04;
const REL_BONE_STRIDE: u32 = 0x50;
const REL_BONE_TEX: u32 = 0x10;
const REL_BONE_OFF: u32 = 0x12;
const REL_BLEND_STRIDE: u32 = 0x0c;
const REL_BLEND_COUNT: u32 = 0x00;
const REL_BLEND_W: u32 = 0x04;
const REL_BLEND_INDEX: u32 = 0x08;
#[cfg(test)]
const REL_LIST_STRIDE: u32 = 0x08;
const REL_LIST_COUNT: u32 = 0x00;
const REL_LIST_IDX: u32 = 0x04;
const REL_NAME_SHIFT: u32 = 5;
const REL_NAME_EXT: u32 = 0x10;
const REL_NAME_ALPHA: u32 = 0x14;
const REL_ALPHA_SCALE: u32 = 0x4300_0000; // 128.0f
const REL_FLAG_EA: u32 = 0x8000;
/// Shared `"ea"` comparison string `D_004A4398`.
const D_004A4398: u32 = 0x004a_4398;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; released on normal completion and
/// left lowered on unwind, like the old prologue/epilogue.
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

// --- PS2GraphicsMan_FindDisplayMode (0x003762f8). ----------------------------------------------

/// `int PS2GraphicsMan_FindDisplayMode(gfx, width, height, bpp, clutBpp, fmt, id)`
/// (0x003762f8): index of the first display mode at `gfx + 0x59cc` (`0xa4` bytes each, count at
/// `gfx + 0x59c4`) matching the full 64-bit width/height/id and the three format checks; -1
/// (`0xffff_ffff_ffff_ffff`) when none matches. The width/height/id comparisons and the switch
/// arms compare whole 64-bit arguments against the sign-extended fields.
pub fn ps2_graphics_man_find_display_mode(
    c: &mut Cpu,
    this: u32,
    width: u64,
    height: u64,
    bpp: u64,
    clut_bpp: u64,
    fmt: u64,
    id: u64,
) -> u64 {
    let count = c.lw(this.wrapping_add(GM_MODE_COUNT)) as i64;
    if count <= 0 {
        return u64::MAX;
    }
    let mut entry = c.lw(this.wrapping_add(GM_MODE_TABLE)) as u32;
    let mut index: u64 = 0;
    loop {
        if c.lw(entry.wrapping_add(MODE_WIDTH)) == width
            && c.lw(entry.wrapping_add(MODE_HEIGHT)) == height
            && c.lw(entry.wrapping_add(MODE_ID)) == id
        {
            let ok1 = if bpp == 24 {
                c.lw(entry.wrapping_add(MODE_PSM)) == 1
            } else if bpp == 16 {
                c.lw(entry.wrapping_add(MODE_PSM)) == 2
            } else if bpp == 32 {
                c.lw(entry.wrapping_add(MODE_PSM)) == 0
            } else {
                false
            };
            let ok2 = if clut_bpp == 24 {
                c.lw(entry.wrapping_add(MODE_CLUT_PSM)) == 1
            } else if clut_bpp == 16 {
                c.lw(entry.wrapping_add(MODE_CLUT_PSM)) == 2
            } else if clut_bpp == 32 {
                c.lw(entry.wrapping_add(MODE_CLUT_PSM)) == 0
            } else {
                false
            };
            let ok3 = if fmt == 24 {
                c.lw(entry.wrapping_add(MODE_FMT)) == 0x31
            } else {
                false
            };
            if ok1 && ok2 && ok3 {
                return index;
            }
        }
        index = sx((index as u32).wrapping_add(1));
        entry = entry.wrapping_add(MODE_STRIDE);
        if (index as i64) < count {
            if event_due(c) {
                deliver_event_here(c, 0x0037_6340);
            }
        } else {
            return u64::MAX;
        }
    }
}

// --- PS2GraphicsMan_SelectDisplayMode (0x003764c0). --------------------------------------------

/// `int PS2GraphicsMan_SelectDisplayMode(gfx, index)` (0x003764c0): if `index` (whole 64-bit) is
/// already `gfx->cur` return 1; otherwise load mode `index`'s fields and pass them to
/// `Renderer_SetDisplayMode(gfx, a1, a2, a3, t0, t1, t2, t3)` with its four caller stack words
/// (`0`, `flag ? 1 : 0`, `flag ? 0 : 1`, `id`), store the new current index at `gfx + 0x59c8` and
/// return 1.
pub fn ps2_graphics_man_select_display_mode(c: &mut Cpu, this_full: u64, index: u64) -> R<u64> {
    let this = this_full as u32;
    let current = c.lw(this.wrapping_add(GM_MODE_CURRENT));
    if current == index {
        return Ok(1);
    }
    with_frame(c, 0x50, |c, frame| -> R<u64> {
        let table = c.lw(this.wrapping_add(GM_MODE_TABLE)) as u32;
        let entry = table.wrapping_add((index as u32).wrapping_mul(MODE_STRIDE));
        let flag = c.lw(entry.wrapping_add(MODE_FLAG));
        c.sw(frame, 0);
        let v1 = if flag == 0 { 0u64 } else { 1u64 };
        c.sw(frame.wrapping_add(0x08), v1);
        let v2 = if flag != 0 { 0u64 } else { 1u64 };
        c.sw(frame.wrapping_add(0x10), v2);
        let id = c.lw(entry.wrapping_add(MODE_ID));
        c.sw(frame.wrapping_add(0x18), id);
        let a1 = c.lw(entry.wrapping_add(MODE_A1));
        let a2 = c.lw(entry.wrapping_add(MODE_A2));
        let a3 = c.lw(entry.wrapping_add(MODE_WIDTH));
        let t0 = c.lw(entry.wrapping_add(MODE_HEIGHT));
        let t1 = c.lw(entry.wrapping_add(MODE_PSM));
        let t2 = c.lw(entry.wrapping_add(MODE_CLUT_PSM));
        let t3 = c.lw(entry.wrapping_add(MODE_FMT));
        call_full(
            c,
            RENDERER_SET_DISPLAY_MODE,
            [this_full, a1, a2, a3, t0, t1, t2, t3],
        )?;
        c.sw(this.wrapping_add(GM_MODE_CURRENT), index);
        Ok(1)
    })
}

// --- PS2GraphicsMan_SetDitherMatrix (0x0037c198). ----------------------------------------------

/// `void PS2GraphicsMan_SetDitherMatrix(gfx, const int* m)` (0x0037c198): pack the 4x4 GS dither
/// matrix, `(m[i] & 7) << (4*i)` for i = 0..15, into the 64-bit DIMX word at `gfx + 0x59e0`,
/// clearing the high bit of every 4-bit nibble; each entry is stored as it is packed, so a
/// matrix overlapping the DIMX word sees the earlier stores. Returns the final DIMX word (the
/// old body leaves it in `v0`).
pub fn ps2_graphics_man_set_dither_matrix(c: &mut Cpu, this: u32, matrix: u32) -> u64 {
    let dest = this.wrapping_add(GM_DITHER);
    let mut word = c.ld(dest);
    for i in 0..16u32 {
        let shift = 4 * i;
        let entry = c.lw(matrix.wrapping_add(shift)) & 7;
        word = (word & !(0xfu64 << shift)) | (entry << shift);
        c.sd(dest, word);
    }
    word &= !0x8888_8888_8888_8888u64;
    c.sd(dest, word);
    word
}

// --- PS2GraphicsMan_SnapshotTextureTable (0x0037c808). -----------------------------------------

/// `void PS2GraphicsMan_SnapshotTextureTable(gfx)` (0x0037c808): copy the 0x1f40-byte texture
/// table at `gfx + 0x3838` to `gfx + 0x18f8` through `EA_MemCopy(dst, src, n)`.
pub fn ps2_graphics_man_snapshot_texture_table(c: &mut Cpu, this: u32) -> R<()> {
    let dst = this.wrapping_add(GM_TEX_USED);
    let src = this.wrapping_add(GM_TEX_TABLE);
    gcall(c, EA_MEM_COPY, [dst, src, TEX_TABLE_BYTES])?;
    Ok(())
}

// --- PS2GraphicsMan_LockTexture (0x0037d738). --------------------------------------------------

/// `void PS2GraphicsMan_LockTexture(gfx, a1, a2, a3)` (0x0037d738): load the texture manager at
/// `gfx + 0x18f4` (sign-extended) into `a0` and forward the whole incoming `a1`..`a3` to
/// `TexMan_LockTexture`.
pub fn ps2_graphics_man_lock_texture(c: &mut Cpu, this: u32, a1: u64, a2: u64, a3: u64) -> R<()> {
    let texman = c.lw(this.wrapping_add(GM_TEX_MAN));
    call_full(c, TEX_MAN_LOCK_TEXTURE, [texman, a1, a2, a3, 0, 0, 0, 0])?;
    Ok(())
}

// --- PS2GraphicsMan_SetPhase2Callback (0x003866e0). -------------------------------------------

/// `void PS2GraphicsMan_SetPhase2Callback(gfx, fn, arg)` (0x003866e0): store the phase-2
/// callback word at `gfx + 0x6d0c` and its argument at `gfx + 0x6d10` (old order: argument then
/// callback).
pub fn ps2_graphics_man_set_phase2_callback(c: &mut Cpu, this: u32, func: u64, arg: u64) {
    c.sw(this.wrapping_add(GM_PHASE2_ARG), arg);
    c.sw(this.wrapping_add(GM_PHASE2_CALLBACK), func);
}

// --- PS2GraphicsMan_v109 (0x003866f0). ---------------------------------------------------------

/// `void PS2GraphicsMan_v109(gfx, hdr, base, texmap, count, known, f40)` (0x003866f0,
/// `ResolveCharModel`): relocate a loaded character model in place. Header offsets become
/// pointers into `base`; list index pointers and material/sub/item pointers are rebased; every
/// bone with a nonnegative offset has `texmap[tex].first` added; materials resolve their name
/// through `GetTextureByName`, write alpha (from `*(float*)(name+0x14) * 128.0f` when the
/// extension is nonempty, else 0), the `"ea"`/`strncmp` flag and `env<digit>`; blends have their
/// weight table rebased and patched through `texmap`, are registered with
/// `AllocBlendedMatrixHistory` and de-duplicated against the shared `known` array with
/// `MatchBlendedMatrix` (`*count` entries); finally list indices are replaced by their blend
/// indices. No cycle charges, stack frame, or incidental `v0`.
pub fn ps2_graphics_man_v109(
    c: &mut Cpu,
    gm: u32,
    hdr: u32,
    base: u32,
    texmap: u32,
    count_ptr: u32,
    known: u32,
    f40: u32,
) -> R<()> {
    let mats = base.wrapping_add(c.lw(hdr.wrapping_add(REL_MATS_OFF)) as u32);
    let bones = base.wrapping_add(c.lw(hdr.wrapping_add(REL_BONES_OFF)) as u32);
    let blends = base.wrapping_add(c.lw(hdr.wrapping_add(REL_BLENDS_OFF)) as u32);
    let lists = base.wrapping_add(c.lw(hdr.wrapping_add(REL_LISTS_OFF)) as u32);
    c.sw(hdr.wrapping_add(REL_PBLEND), sx(blends));
    c.sw(hdr.wrapping_add(REL_PLIST), sx(lists));
    c.sw(hdr.wrapping_add(REL_F40), sx(f40));

    // Rebase the list index pointers.
    let nlist = c.lh(hdr.wrapping_add(REL_NLIST)) as i64;
    if nlist > 0 {
        let mut list = c.lw(hdr.wrapping_add(REL_PLIST)) as u32;
        let mut i: u64 = 0;
        loop {
            let entry = list.wrapping_add((i as u32).wrapping_shl(3));
            let idx = c.lw(entry.wrapping_add(REL_LIST_IDX)) as u32;
            c.sw(entry.wrapping_add(REL_LIST_IDX), sx(base.wrapping_add(idx)));
            i = sx((i as u32).wrapping_add(1));
            let now = c.lh(hdr.wrapping_add(REL_NLIST)) as i64;
            if (i as i64) < now {
                list = c.lw(hdr.wrapping_add(REL_PLIST)) as u32;
                if event_due(c) {
                    deliver_event_here(c, 0x0038_6778);
                }
            } else {
                break;
            }
        }
    }

    // Relocate materials, their sub-lists and items, and resolve each material's texture name.
    let nmat = c.lh(hdr.wrapping_add(REL_NMAT)) as i64;
    if nmat > 0 {
        let mut mat_index: u64 = 0;
        loop {
            let next_index = sx((mat_index as u32).wrapping_add(1));
            let mat_off = (mat_index as u32).wrapping_mul(REL_MAT_STRIDE);
            let mat = mats.wrapping_add(mat_off);
            let mat_count = c.lw(mat.wrapping_add(REL_MAT_COUNT)) as i64;
            let subs_off = c.lw(mat.wrapping_add(REL_MAT_SUBS)) as u32;
            c.sw(
                mat.wrapping_add(REL_MAT_SUBS),
                sx(base.wrapping_add(subs_off)),
            );
            if mat_count > 0 {
                let mut j: u64 = 0;
                let t2 = mat;
                let mut sub_cursor = c.lw(t2.wrapping_add(REL_MAT_SUBS)) as u32;
                loop {
                    let sub_off = (j as u32).wrapping_shl(3);
                    let next_j = sx((j as u32).wrapping_add(1));
                    let sub = sub_cursor.wrapping_add(sub_off);
                    let items_off = c.lw(sub.wrapping_add(REL_SUB_ITEMS)) as u32;
                    c.sw(
                        sub.wrapping_add(REL_SUB_ITEMS),
                        sx(base.wrapping_add(items_off)),
                    );
                    let subs_base = c.lw(t2.wrapping_add(REL_MAT_SUBS)) as u32;
                    let sub_entry = subs_base.wrapping_add(sub_off);
                    let icount = c.lw(sub_entry.wrapping_add(REL_SUB_COUNT)) as i64;
                    if icount > 0 {
                        let mut k: u64 = 0;
                        let mut subs_cursor = c.lw(t2.wrapping_add(REL_MAT_SUBS)) as u32;
                        loop {
                            let item_off = (k as u32).wrapping_shl(3);
                            k = sx((k as u32).wrapping_add(1));
                            let sub_entry2 = subs_cursor.wrapping_add(sub_off);
                            let items = c.lw(sub_entry2.wrapping_add(REL_SUB_ITEMS)) as u32;
                            let item = items.wrapping_add(item_off);
                            let a_val = c.lw(item.wrapping_add(REL_ITEM_A)) as u32;
                            c.sw(item.wrapping_add(REL_ITEM_A), sx(base.wrapping_add(a_val)));
                            let subs_now = c.lw(t2.wrapping_add(REL_MAT_SUBS)) as u32;
                            let sub_entry3 = subs_now.wrapping_add(sub_off);
                            let items_now = c.lw(sub_entry3.wrapping_add(REL_SUB_ITEMS)) as u32;
                            let item_now = items_now.wrapping_add(item_off);
                            let b_val = c.lw(item_now.wrapping_add(REL_ITEM_B)) as u32;
                            let a_now = c.lw(item_now.wrapping_add(REL_ITEM_A)) as u32;
                            c.sw(
                                item_now.wrapping_add(REL_ITEM_B),
                                sx(b_val.wrapping_add(a_now)),
                            );
                            let subs_for_count = c.lw(t2.wrapping_add(REL_MAT_SUBS)) as u32;
                            let count_entry = subs_for_count.wrapping_add(sub_off);
                            let kcount = c.lw(count_entry.wrapping_add(REL_SUB_COUNT)) as i64;
                            if (k as i64) < kcount {
                                subs_cursor = c.lw(t2.wrapping_add(REL_MAT_SUBS)) as u32;
                                if event_due(c) {
                                    deliver_event_here(c, 0x0038_6828);
                                }
                            } else {
                                break;
                            }
                        }
                    }
                    let count_now = c.lw(t2.wrapping_add(REL_MAT_COUNT)) as i64;
                    j = next_j;
                    if (j as i64) < count_now {
                        sub_cursor = c.lw(t2.wrapping_add(REL_MAT_SUBS)) as u32;
                        if event_due(c) {
                            deliver_event_here(c, 0x0038_67f0);
                        }
                    } else {
                        break;
                    }
                }
            }

            let tex_raw = c.lw(mat.wrapping_add(REL_MAT_TEX)) as u32;
            let name = base.wrapping_add(tex_raw.wrapping_shl(REL_NAME_SHIFT));
            let ext = name.wrapping_add(REL_NAME_EXT);
            let ext0_before = c.lb(ext);
            if ext0_before == 0 {
                c.sh(mat.wrapping_add(REL_MAT_ALPHA), 0);
            } else {
                let alpha = (FpuF32(c.lw(name.wrapping_add(REL_NAME_ALPHA)) as u32)
                    * FpuF32(REL_ALPHA_SCALE))
                .to_i32();
                c.sh(mat.wrapping_add(REL_MAT_ALPHA), (alpha as u32) as u64);
            }
            let cmp = gcall(c, STRNCMP, [name, D_004A4398, 4])?;
            let mut set_flag = cmp == 0;
            if !set_flag && c.lb(name) == 0x65 && c.lb(name.wrapping_add(1)) == 0x61 {
                set_flag = true;
            }
            if set_flag {
                let mat_now = mats.wrapping_add(mat_off);
                let flags = c.lw(mat_now.wrapping_add(REL_MAT_FLAGS)) as u32;
                c.sw(mat_now.wrapping_add(REL_MAT_FLAGS), sx(flags | REL_FLAG_EA));
            }
            let ext0 = c.lb(ext);
            let mut env: u64 = 0;
            if ext0 != 0
                && ext0 == 0x65
                && c.lb(ext.wrapping_add(1)) == 0x6e
                && c.lb(ext.wrapping_add(2)) == 0x76
            {
                let digit = c.lbu(ext.wrapping_add(3)) as u32;
                if sx(digit.wrapping_sub(0x30)) < 0xa {
                    env = sx(digit.wrapping_sub(0x30));
                }
            }
            let tex_id = gcall(c, GET_TEXTURE_BY_NAME, [gm, name])?;
            let mat_now = mats.wrapping_add(mat_off);
            c.sh(mat_now.wrapping_add(REL_MAT_ENV), env);
            c.sw(mat_now.wrapping_add(REL_MAT_TEX), tex_id as u64);
            mat_index = next_index;
            let nmat_now = c.lh(hdr.wrapping_add(REL_NMAT)) as i64;
            if (mat_index as i64) < nmat_now {
                if event_due(c) {
                    deliver_event_here(c, 0x0038_67b8);
                }
            } else {
                break;
            }
        }
    }

    // Add the texture remap's first entry to every nonnegative bone offset.
    let nbone = c.lh(hdr.wrapping_add(REL_NBONE)) as i64;
    if nbone > 0 {
        let mut bone = bones;
        let mut i: u64 = 0;
        loop {
            let off = c.lh(bone.wrapping_add(REL_BONE_OFF)) as i64;
            let off_u = c.lhu(bone.wrapping_add(REL_BONE_OFF)) as u32;
            if off >= 0 {
                let tex = c.lh(bone.wrapping_add(REL_BONE_TEX)) as u32;
                let at = texmap.wrapping_add(tex.wrapping_shl(2));
                let first = c.lhu(at) as u32;
                c.sh(
                    bone.wrapping_add(REL_BONE_OFF),
                    off_u.wrapping_add(first) as u64,
                );
            }
            let now = c.lh(hdr.wrapping_add(REL_NBONE)) as i64;
            i = sx((i as u32).wrapping_add(1));
            bone = bone.wrapping_add(REL_BONE_STRIDE);
            if (i as i64) < now {
                if event_due(c) {
                    deliver_event_here(c, 0x0038_69b8);
                }
            } else {
                break;
            }
        }
    }

    // Patch and register the blended matrices, sharing identical entries in `known`.
    let nblend = c.lh(hdr.wrapping_add(REL_NBLEND)) as i64;
    if nblend > 0 {
        let mut i: u64 = 0;
        let mut stride: u32 = REL_BLEND_STRIDE;
        loop {
            let pblend = c.lw(hdr.wrapping_add(REL_PBLEND)) as u32;
            let blend_off = (i as u32).wrapping_mul(stride);
            let next_i = sx((i as u32).wrapping_add(1));
            let blend = pblend.wrapping_add(blend_off);
            let w_off = c.lw(blend.wrapping_add(REL_BLEND_W)) as u32;
            let bcount = c.lw(blend.wrapping_add(REL_BLEND_COUNT)) as i64;
            c.sw(
                blend.wrapping_add(REL_BLEND_W),
                sx(base.wrapping_add(w_off)),
            );
            if bcount > 0 {
                let mut j: u64 = 0;
                let mut w = c.lw(blend.wrapping_add(REL_BLEND_W)) as u32;
                loop {
                    let rec = w.wrapping_add((j as u32).wrapping_shl(2));
                    j = sx((j as u32).wrapping_add(1));
                    let idx = c.lbu(rec.wrapping_add(3)) as u32;
                    let tex_at = texmap.wrapping_add(idx.wrapping_shl(2));
                    let add = c.lbu(tex_at) as u32;
                    let old = c.lbu(rec.wrapping_add(2)) as u32;
                    c.sb(rec.wrapping_add(2), old.wrapping_add(add) as u64);
                    let count_now = c.lw(blend.wrapping_add(REL_BLEND_COUNT)) as i64;
                    if (j as i64) < count_now {
                        w = c.lw(blend.wrapping_add(REL_BLEND_W)) as u32;
                        if event_due(c) {
                            deliver_event_here(c, 0x0038_6a38);
                        }
                    } else {
                        break;
                    }
                }
            }
            gcall(c, ALLOC_BLENDED_MATRIX_HISTORY, [gm, blend])?;
            let mut j2: u64 = 0;
            let mut cursor: u32 = known;
            let mut slot: u32 = known;
            loop {
                if sx(j2 as u32) != c.lw(count_ptr) {
                    let matched = call_full(
                        c,
                        MATCH_BLENDED_MATRIX,
                        [sx(blend), sx(cursor), 0, 0, 0, 0, 0, 0],
                    )?;
                    if matched != 0 {
                        c.sw(blend.wrapping_add(REL_BLEND_INDEX), sx(j2 as u32));
                        break;
                    }
                    cursor = cursor.wrapping_add(REL_BLEND_STRIDE);
                    slot = slot.wrapping_add(REL_BLEND_STRIDE);
                    j2 = sx((j2 as u32).wrapping_add(1));
                    if event_due(c) {
                        deliver_event_here(c, 0x0038_6a90);
                    }
                } else {
                    let bc = c.lw(blend.wrapping_add(REL_BLEND_COUNT)) as u32;
                    c.sw(slot, bc as u64);
                    let cnt2 = c.lw(count_ptr) as u32;
                    let bw = c.lw(blend.wrapping_add(REL_BLEND_W)) as u32;
                    let w_entry = known.wrapping_add(cnt2.wrapping_mul(REL_BLEND_STRIDE));
                    c.sw(w_entry.wrapping_add(REL_BLEND_W), bw as u64);
                    let cnt3 = c.lw(count_ptr) as u32;
                    let idx_entry = known.wrapping_add(cnt3.wrapping_mul(REL_BLEND_STRIDE));
                    c.sw(idx_entry.wrapping_add(REL_BLEND_INDEX), sx(j2 as u32));
                    let cnt4 = c.lw(count_ptr) as u32;
                    c.sw(blend.wrapping_add(REL_BLEND_INDEX), cnt4 as u64);
                    let cnt5 = c.lw(count_ptr) as u32;
                    c.sw(count_ptr, sx(cnt5.wrapping_add(1)));
                    break;
                }
            }
            let nblend_now = c.lh(hdr.wrapping_add(REL_NBLEND)) as i64;
            let more = (next_i as i64) < nblend_now;
            stride = REL_BLEND_STRIDE;
            if more {
                i = next_i;
                if event_due(c) {
                    deliver_event_here(c, 0x0038_6a08);
                }
            } else {
                break;
            }
        }
    }

    // Replace list indices by the shared blend index.
    let nlist = c.lh(hdr.wrapping_add(REL_NLIST)) as i64;
    if nlist > 0 {
        let mut list_ptr = c.lw(hdr.wrapping_add(REL_PLIST)) as u32;
        let mut i: u64 = 0;
        loop {
            let off = (i as u32).wrapping_shl(3);
            let next_i = sx((i as u32).wrapping_add(1));
            let list = list_ptr.wrapping_add(off);
            let count = c.lw(list.wrapping_add(REL_LIST_COUNT)) as i64;
            if count > 0 {
                let mut idx_ptr = c.lw(list.wrapping_add(REL_LIST_IDX)) as u32;
                let mut j: u64 = 0;
                loop {
                    let idx_off = (j as u32).wrapping_shl(2);
                    let pblend = c.lw(hdr.wrapping_add(REL_PBLEND)) as u32;
                    j = sx((j as u32).wrapping_add(1));
                    let idx_addr = idx_ptr.wrapping_add(idx_off);
                    let blend_idx = c.lw(idx_addr) as u32;
                    let blend = pblend.wrapping_add(blend_idx.wrapping_mul(REL_BLEND_STRIDE));
                    let index_val = c.lw(blend.wrapping_add(REL_BLEND_INDEX));
                    c.sw(idx_addr, index_val);
                    let count_now = c.lw(list.wrapping_add(REL_LIST_COUNT)) as i64;
                    if (j as i64) < count_now {
                        idx_ptr = c.lw(list.wrapping_add(REL_LIST_IDX)) as u32;
                        if event_due(c) {
                            deliver_event_here(c, 0x0038_6b58);
                        }
                    } else {
                        break;
                    }
                }
            }
            let now = c.lh(hdr.wrapping_add(REL_NLIST)) as i64;
            i = next_i;
            if (i as i64) < now {
                list_ptr = c.lw(hdr.wrapping_add(REL_PLIST)) as u32;
                if event_due(c) {
                    deliver_event_here(c, 0x0038_6b38);
                }
            } else {
                break;
            }
        }
    }
    Ok(())
}

// --- mEmitter_AllocData (0x00371548). ---------------------------------------------------------

/// `void* mEmitter_AllocData(mEmitter* self)` (0x00371548): call
/// `DynamicEmitter_AllocData(self)`, then allocate `4 * *(int*)(self + 0x178)` bytes with
/// `operator new(size, 0x492690, 0, 0)`, store the low word of its result at
/// `self + 0x204`, and return the allocator's whole `v0`.
pub fn m_emitter_alloc_data(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    call_full(
        c,
        DYNAMIC_EMITTER_ALLOC_DATA,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let count = read_dyn_emitter(c, this, |d| d.num_sub_emitters) as u32;
    let size = count.wrapping_shl(2);
    let ret = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [sx(size), EMITTER_DATA_TAG as u64, 0, 0, 0, 0, 0, 0],
    )?;
    adopt_colour_ring(c, ret as u32);
    with_colour_emitter(c, this, |e| e.colours = ret as u32);
    Ok(ret)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ps2_graphics_man_find_display_mode(c: &mut Cpu) {
    let v = ps2_graphics_man_find_display_mode(
        c,
        arg(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        arg64(c, 6),
    );
    c.g[V0][0] = v;
    ret(c);
}

fn a_ps2_graphics_man_select_display_mode(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_select_display_mode(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ps2_graphics_man_set_dither_matrix(c: &mut Cpu) {
    let v = ps2_graphics_man_set_dither_matrix(c, arg(c, 0), arg(c, 1));
    c.g[V0][0] = v;
    ret(c);
}

fn a_ps2_graphics_man_snapshot_texture_table(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_snapshot_texture_table(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_ps2_graphics_man_lock_texture(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_lock_texture(c, arg(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_ps2_graphics_man_set_phase2_callback(c: &mut Cpu) {
    ps2_graphics_man_set_phase2_callback(c, arg(c, 0), arg64(c, 1), arg64(c, 2));
    ret(c);
}

fn a_ps2_graphics_man_v109(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_v109(
        c,
        arg(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg(c, 4),
        arg(c, 5),
        arg(c, 6),
    );
    done_void(c, ra, r);
}

fn a_m_emitter_alloc_data(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = m_emitter_alloc_data(c, arg64(c, 0));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0037_62f8,
        a_ps2_graphics_man_find_display_mode,
        "PS2GraphicsMan_FindDisplayMode",
    ),
    (
        0x0037_64c0,
        a_ps2_graphics_man_select_display_mode,
        "PS2GraphicsMan_SelectDisplayMode",
    ),
    (
        0x0037_c198,
        a_ps2_graphics_man_set_dither_matrix,
        "PS2GraphicsMan_SetDitherMatrix",
    ),
    (
        0x0037_c808,
        a_ps2_graphics_man_snapshot_texture_table,
        "PS2GraphicsMan_SnapshotTextureTable",
    ),
    (
        0x0037_d738,
        a_ps2_graphics_man_lock_texture,
        "PS2GraphicsMan_LockTexture",
    ),
    (
        0x0038_66e0,
        a_ps2_graphics_man_set_phase2_callback,
        "PS2GraphicsMan_SetPhase2Callback",
    ),
    (0x0038_66f0, a_ps2_graphics_man_v109, "PS2GraphicsMan_v109"),
    (0x0037_1548, a_m_emitter_alloc_data, "mEmitter_AllocData"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, SP, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `particle_15`).
    const GATE: u32 = DATA + 0x3980;
    const MAGIC: u32 = 0x5e25_0029;

    // This module's private fixture range: DATA + 0x1100000 .. DATA + 0x1140000.
    const FIX: u32 = DATA + 0x110_0000;
    const RESULT: u32 = FIX;
    const JOURNAL: u32 = FIX + 0x40;
    const CFG: u32 = FIX + 0x300;
    const OBJ: u32 = FIX + 0x1000;
    const MODE_TABLE: u32 = FIX + 0x8000;
    const MATRIX: u32 = FIX + 0x8000;
    const V109_COUNT: u32 = FIX + 0x8a00;
    const V109_KNOWN: u32 = FIX + 0x8b00;
    const V109_MODEL: u32 = FIX + 0x9000;
    const V109_BASE: u32 = FIX + 0x10000;
    const V109_MATS: u32 = 0x100;
    const V109_BONES: u32 = 0x300;
    const V109_BLENDS: u32 = 0x400;
    const V109_NAMES: u32 = 0x800;
    const V109_SUBS: u32 = 0x1000;
    const V109_ITEMS: u32 = 0x1400;
    const V109_W: u32 = 0x1800;
    const V109_PLIST: u32 = 0x1c00;
    const V109_IDX: u32 = 0x1c40;
    const V109_TEXMAP: u32 = 0x2000;

    #[derive(Clone, Copy)]
    enum Out {
        V0,
        None,
    }

    fn finish(c: &mut Cpu, out: Out) {
        let v = match out {
            Out::V0 => c.g[V0][0],
            Out::None => 0,
        };
        c.bus.write64(RESULT, v);
        c.bus.write64(RESULT + 8, c.g[SP][0]);
        c.bus.write64(RESULT + 0x10, c.g[RA][0]);
        c.bus.write64(RESULT + 0x18, c.pc as u64);
    }

    fn prepare(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ salt, 0);
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);
        for i in 0..8u32 {
            c.bus.write64(RESULT + 8 * i as u32, 0);
        }
        for i in 0..0x80u32 {
            c.bus.write32(JOURNAL + 4 * i, 0);
        }
        for i in 0..0x40u32 {
            c.bus.write32(CFG + 4 * i, 0);
        }
        r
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

    fn ptr_full(r: &mut Rng, seed: u32, addr: u32) -> u64 {
        high_bits(r, seed) | addr as u64
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident, $out:expr) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                finish(c, $out);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                finish(c, $out);
            }
        };
    }

    // --- Gated fake callees. ------------------------------------------------------------------

    fn fake_mem_copy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mem_copy),
                ssx3_ee::s14::f_003e6574__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, EA_MEM_COPY, ra);
    }

    fn fake_lock_texture(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_lock_texture),
                ssx3_ee::s12::f_00367cd0__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, TEX_MAN_LOCK_TEXTURE, ra);
    }

    fn fake_renderer_set_display_mode(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_renderer_set_display_mode),
                ssx3_ee::s12::f_0037bd98__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        let sp = c.g[SP][0] as u32;
        let words = [
            c.g[T0][0],
            c.g[T1][0],
            c.g[T2][0],
            c.g[T3][0],
            c.bus.read32(sp) as u64,
            c.bus.read32(sp.wrapping_add(0x08)) as u64,
            c.bus.read32(sp.wrapping_add(0x10)) as u64,
            c.bus.read32(sp.wrapping_add(0x18)) as u64,
        ];
        for (i, w) in words.iter().enumerate() {
            c.bus.write64(JOURNAL + 8 * i as u32, *w);
        }
        fakes::fake(c, RENDERER_SET_DISPLAY_MODE, ra);
    }

    fn fake_strncmp(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_strncmp),
                ssx3_ee::s15::f_00416b18__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        let name = c.g[A0][0] as u32;
        fakes::fake(c, STRNCMP, ra);
        if c.pc == ra {
            c.g[V0][0] = if c.bus.read8(name) == b'a' { 0 } else { 1 };
        }
    }

    fn fake_get_texture_by_name(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_texture_by_name),
                ssx3_ee::s12::f_003696c8__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, GET_TEXTURE_BY_NAME, ra);
    }

    fn fake_alloc_blended(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_alloc_blended),
                ssx3_ee::s12::f_003698e0__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, ALLOC_BLENDED_MATRIX_HISTORY, ra);
    }

    fn fake_match_blended(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_match_blended),
                ssx3_ee::s12::f_00369a78__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        c.bus.write32(JOURNAL + 0x40, c.g[T0][0] as u32);
        fakes::fake(c, MATCH_BLENDED_MATRIX, ra);
        if c.pc == ra {
            let n = c.bus.read32(CFG + 4);
            c.bus.write32(CFG + 4, n.wrapping_add(1));
            let mask = c.bus.read32(CFG);
            c.g[V0][0] = ((mask >> (n & 31)) & 1) as u64;
        }
    }

    fn fake_dynamic_emitter_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_dynamic_emitter_alloc),
                ssx3_ee::s12::f_00370c60__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, DYNAMIC_EMITTER_ALLOC_DATA, ra);
    }

    fn fake_operator_new(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_operator_new),
                ssx3_ee::s10::f_00317e30__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, OPERATOR_NEW_NAMED, ra);
        if c.pc == ra {
            let v = c.bus.read64(CFG + 0x20);
            if v != 0 {
                c.g[V0][0] = v;
            }
        }
    }

    fn install_fakes() {
        hook(
            addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6574),
            fake_mem_copy,
            prev_cell(fake_mem_copy),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_00367CD0),
            fake_lock_texture,
            prev_cell(fake_lock_texture),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_0037BD98),
            fake_renderer_set_display_mode,
            prev_cell(fake_renderer_set_display_mode),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416B18),
            fake_strncmp,
            prev_cell(fake_strncmp),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_003696C8),
            fake_get_texture_by_name,
            prev_cell(fake_get_texture_by_name),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_003698E0),
            fake_alloc_blended,
            prev_cell(fake_alloc_blended),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_00369A78),
            fake_match_blended,
            prev_cell(fake_match_blended),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_00370C60),
            fake_dynamic_emitter_alloc,
            prev_cell(fake_dynamic_emitter_alloc),
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
            fake_operator_new,
            prev_cell(fake_operator_new),
        );
    }

    // --- PS2GraphicsMan_FindDisplayMode. ------------------------------------------------------
    // Branches: count <= 0 (zero and negative) and positive; width, height and id mismatches;
    // every bpp arm (16/24/32 matching and nonmatching psm, and unsupported depths plus high-bit
    // depths), every clutBpp arm, fmt != 24 and fmt == 24 with fmt 0x31 matching/mismatching;
    // found on the first matching mode (index 3), found later (index 4), and exhausted scanning
    // to -1; noncanonical width/height/id high halves and sign-extended negative-layout fields.
    // No guest calls; the loop back-edge event check is not due in the 60 Hz fixture.

    pair!(
        old_find_display_mode,
        new_find_display_mode,
        ssx3_ee::s12::f_003762f8__generated,
        a_ps2_graphics_man_find_display_mode,
        Out::V0
    );

    #[test]
    fn ps2_graphics_man_find_display_mode_boundary() {
        fakes::boundary_mapped(
            old_find_display_mode,
            new_find_display_mode,
            64,
            &|c, seed| {
                c.pc = 0x0037_62f8;
                let mut r = prepare(c, seed, 0x0037_62f8);
                let count: i32 = match seed % 16 {
                    0 => 0,
                    1 => -1,
                    _ => 5,
                };
                c.bus.write32(OBJ + GM_MODE_COUNT, count as u32);
                c.bus.write32(OBJ + GM_MODE_TABLE, MODE_TABLE);
                let q_width_base: u32 = if seed % 13 == 0 {
                    0x8000_0100
                } else {
                    0x100 + (seed % 3) * 4
                };
                let mut q_width: u64 = if seed % 13 == 0 {
                    sx(q_width_base)
                } else {
                    q_width_base as u64
                };
                if seed % 11 == 0 {
                    q_width |= 1u64 << 32;
                }
                let mut q_height: u64 = 0x200 + (seed % 4) as u64;
                if seed % 17 == 0 {
                    q_height |= 1u64 << 32;
                }
                let mut q_id: u64 = 0x10 + (seed % 3) as u64;
                if seed % 19 == 0 {
                    q_id |= 1u64 << 32;
                }
                let bpp = [24u64, 16, 32, 8, 26][(seed / 2 % 5) as usize]
                    | if seed % 23 == 0 { 1u64 << 32 } else { 0 };
                let clut = [24u64, 16, 32, 8, 26][(seed / 3 % 5) as usize]
                    | if seed % 29 == 0 { 1u64 << 32 } else { 0 };
                let fmt = [24u64, 0][(seed / 4 % 2) as usize];
                let expected_psm = match bpp & 0xffff_ffff {
                    16 => 2u32,
                    24 => 1,
                    32 => 0,
                    _ => 0xff,
                };
                let expected_cpsm = match clut & 0xffff_ffff {
                    16 => 2u32,
                    24 => 1,
                    32 => 0,
                    _ => 0xff,
                };
                for i in 0..5u32 {
                    let e = MODE_TABLE + i * MODE_STRIDE;
                    let w = if i == 0 {
                        q_width_base.wrapping_add(1)
                    } else {
                        q_width_base
                    };
                    let h = if i == 1 {
                        (q_height as u32).wrapping_add(1)
                    } else {
                        q_height as u32
                    };
                    let idv = if i == 2 {
                        (q_id as u32).wrapping_add(1)
                    } else {
                        q_id as u32
                    };
                    c.bus.write32(e + MODE_WIDTH, w);
                    c.bus.write32(e + MODE_HEIGHT, h);
                    c.bus.write32(e + MODE_ID, idv);
                    let psm = match i {
                        3 => {
                            if (seed / 5) % 2 == 0 {
                                expected_psm
                            } else {
                                expected_psm.wrapping_add(1)
                            }
                        }
                        4 => {
                            if (seed / 7) % 2 == 0 {
                                expected_psm
                            } else {
                                expected_psm.wrapping_add(2)
                            }
                        }
                        _ => 0,
                    };
                    let cpsm = match i {
                        3 => {
                            if (seed / 6) % 2 == 0 {
                                expected_cpsm
                            } else {
                                expected_cpsm.wrapping_add(1)
                            }
                        }
                        4 => {
                            if (seed / 8) % 2 == 0 {
                                expected_cpsm
                            } else {
                                expected_cpsm.wrapping_add(2)
                            }
                        }
                        _ => 0,
                    };
                    let fmtv = match i {
                        3 => {
                            if fmt == 24 && (seed / 9) % 2 == 0 {
                                0x31
                            } else {
                                0x30
                            }
                        }
                        4 => {
                            if fmt == 24 && (seed / 7) % 2 == 0 {
                                0x31
                            } else {
                                0x30
                            }
                        }
                        _ => 0,
                    };
                    c.bus.write32(e + MODE_PSM, psm);
                    c.bus.write32(e + MODE_CLUT_PSM, cpsm);
                    c.bus.write32(e + MODE_FMT, fmtv);
                }
                c.g[A0][0] = ptr_full(&mut r, seed, OBJ);
                c.g[A1][0] = q_width;
                c.g[A2][0] = q_height;
                c.g[A3][0] = bpp;
                c.g[T0][0] = clut;
                c.g[T1][0] = fmt;
                c.g[T2][0] = q_id;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_SelectDisplayMode. ----------------------------------------------------
    // Branches: current == index (early return 1, including a sign-extended 0x80000000 current
    // matching a noncanonical index), current != index with the interlace flag clear and set,
    // several mode indices and high-bit indices whose low word addresses the record; the call's
    // whole `a0`..`t3` and four stack words are journalled by the fake; unwind not exercised.

    pair!(
        old_select_display_mode,
        new_select_display_mode,
        ssx3_ee::s12::f_003764c0__generated,
        a_ps2_graphics_man_select_display_mode,
        Out::V0
    );

    #[test]
    fn ps2_graphics_man_select_display_mode_boundary() {
        install_fakes();
        fakes::boundary(
            old_select_display_mode,
            new_select_display_mode,
            24,
            &|c, seed| {
                c.pc = 0x0037_64c0;
                let mut r = prepare(c, seed, 0x0037_64c0);
                fill(c, &mut r, OBJ, 0x7000 / 4);
                fill(c, &mut r, MODE_TABLE, (6 * MODE_STRIDE) / 4 + 4);
                for i in 0..5u32 {
                    let e = MODE_TABLE + i * MODE_STRIDE;
                    for off in [
                        MODE_A1,
                        MODE_A2,
                        MODE_WIDTH,
                        MODE_HEIGHT,
                        MODE_PSM,
                        MODE_CLUT_PSM,
                        MODE_FMT,
                        MODE_FLAG,
                        MODE_ID,
                    ] {
                        let v = r.next_u32();
                        let w = if off == MODE_FLAG {
                            if (seed + i) % 2 == 0 { 0 } else { v | 1 }
                        } else {
                            v
                        };
                        c.bus.write32(e + off, w);
                    }
                }
                let index_low = (seed / 4 % 5) as u32;
                let (index, current) = if seed == 5 {
                    (sx(0x8000_0000), 0x8000_0000u32)
                } else if seed == 13 {
                    ((1u64 << 32) | index_low as u64, index_low.wrapping_add(1))
                } else if seed % 4 == 0 {
                    (index_low as u64, index_low)
                } else {
                    (index_low as u64, index_low.wrapping_add(1))
                };
                c.bus.write32(OBJ + GM_MODE_CURRENT, current);
                c.bus.write32(OBJ + GM_MODE_TABLE, MODE_TABLE);
                c.g[A0][0] = ptr_full(&mut r, seed, OBJ);
                c.g[A1][0] = index;
            },
        );
    }

    // --- PS2GraphicsMan_SetDitherMatrix. ------------------------------------------------------
    // Branches: straight-line 16-entry pack and final bit-3 clear; matrix words with wide bits
    // and 3-bit values; previous DIMX random; matrix aliases the DIMX word (same, -4, +4 bytes)
    // and separate memory. No guest calls.

    pair!(
        old_set_dither_matrix,
        new_set_dither_matrix,
        ssx3_ee::s12::f_0037c198__generated,
        a_ps2_graphics_man_set_dither_matrix,
        Out::V0
    );

    #[test]
    fn ps2_graphics_man_set_dither_matrix_boundary() {
        fakes::boundary_mapped(
            old_set_dither_matrix,
            new_set_dither_matrix,
            32,
            &|c, seed| {
                c.pc = 0x0037_c198;
                let mut r = prepare(c, seed, 0x0037_c198);
                fill(c, &mut r, OBJ, 0x7000 / 4);
                let dest = OBJ + GM_DITHER;
                let matrix = match seed % 8 {
                    0 => dest,
                    1 => dest.wrapping_sub(4),
                    2 => dest.wrapping_add(4),
                    _ => MATRIX,
                };
                for i in 0..16u32 {
                    let v = r.next_u32();
                    c.bus.write32(
                        matrix.wrapping_add(4 * i),
                        if seed % 3 == 0 { v & 7 } else { v },
                    );
                }
                if seed % 8 > 2 {
                    c.bus
                        .write64(dest, (r.next_u32() as u64) | ((r.next_u32() as u64) << 32));
                }
                c.g[A0][0] = ptr_full(&mut r, seed, OBJ);
                c.g[A1][0] = ptr_full(&mut r, seed, matrix);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_SnapshotTextureTable. -------------------------------------------------
    // Branches: straight-line single EA_MemCopy call with `self+0x18f8`, `self+0x3838`, 0x1f40;
    // table region prefilled random; noncanonical self high bits ignored; fake callee unwinds
    // not exercised at 60 Hz.

    pair!(
        old_snapshot_texture_table,
        new_snapshot_texture_table,
        ssx3_ee::s12::f_0037c808__generated,
        a_ps2_graphics_man_snapshot_texture_table,
        Out::V0
    );

    #[test]
    fn ps2_graphics_man_snapshot_texture_table_boundary() {
        install_fakes();
        fakes::boundary(
            old_snapshot_texture_table,
            new_snapshot_texture_table,
            16,
            &|c, seed| {
                c.pc = 0x0037_c808;
                let mut r = prepare(c, seed, 0x0037_c808);
                fill(c, &mut r, OBJ, 0x7000 / 4);
                c.g[A0][0] = ptr_full(&mut r, seed, OBJ);
            },
        );
    }

    // --- PS2GraphicsMan_LockTexture. ----------------------------------------------------------
    // Branches: straight-line single TexMan_LockTexture call; texture-manager word negative and
    // positive (sign-extended), whole noncanonical `a1`..`a3` forwarded unchanged.

    pair!(
        old_lock_texture,
        new_lock_texture,
        ssx3_ee::s12::f_0037d738__generated,
        a_ps2_graphics_man_lock_texture,
        Out::V0
    );

    #[test]
    fn ps2_graphics_man_lock_texture_boundary() {
        install_fakes();
        fakes::boundary(old_lock_texture, new_lock_texture, 16, &|c, seed| {
            c.pc = 0x0037_d738;
            let mut r = prepare(c, seed, 0x0037_d738);
            fill(c, &mut r, OBJ + 0x18e0, 0x40 / 4);
            c.bus.write32(OBJ + GM_TEX_MAN, r.next_u32());
            c.g[A0][0] = ptr_full(&mut r, seed, OBJ);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- PS2GraphicsMan_SetPhase2Callback. ----------------------------------------------------
    // Branches: two word stores (argument at +0x6d10 then callback at +0x6d0c), both over random
    // words; noncanonical high halves of `self`/`fn`/`arg`; live `v0` untouched.

    pair!(
        old_set_phase2_callback,
        new_set_phase2_callback,
        ssx3_ee::s12::f_003866e0__generated,
        a_ps2_graphics_man_set_phase2_callback,
        Out::V0
    );

    #[test]
    fn ps2_graphics_man_set_phase2_callback_boundary() {
        fakes::boundary_mapped(
            old_set_phase2_callback,
            new_set_phase2_callback,
            16,
            &|c, seed| {
                c.pc = 0x0038_66e0;
                let mut r = prepare(c, seed, 0x0038_66e0);
                fill(c, &mut r, OBJ + 0x6cf0, 0x40 / 4);
                c.g[A0][0] = ptr_full(&mut r, seed, OBJ);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_v109. -----------------------------------------------------------------
    // Branches: nlist <= 0 (zero/negative) and > 0 with two list entries; list count <= 0 and > 0
    // (one and two index entries); nmat <= 0 and > 0 with material count <= 0, 1, 2; sub count
    // <= 0, 1, 2 (item loop two iterations and skip); alpha extension empty / nonempty (positive,
    // fractional, negative, pi-bit patterns); strncmp == 0, != 0 with name "ea" and other names;
    // env extension empty, non-'e', "e" not "n", "en" not "v", "env" without digit, "env7" digit;
    // flags already set and unchanged; GetTextureByName, AllocBlendedMatrixHistory and
    // MatchBlendedMatrix (append at j==count, match first/second, mismatch loop) calls; nbone
    // <= 0 and > 0 with negative and nonnegative offsets; nblend <= 0 and > 0 with blend count
    // <= 0, 1, 2 (weight table wrapping byte add); high-bit input halves truncated like the old
    // stack spills. Boundary fixtures are 60 Hz, so loop back-edge events are not due.

    pair!(
        old_v109,
        new_v109,
        ssx3_ee::s12::f_003866f0__generated,
        a_ps2_graphics_man_v109,
        Out::None
    );

    fn put_name(c: &mut Cpu, at: u32, first: &[u8], ext: &[u8], alpha: u32) {
        for i in 0..0x20u32 {
            c.bus.write8(at + i, 0);
        }
        for (i, &b) in first.iter().enumerate().take(16) {
            c.bus.write8(at + i as u32, b);
        }
        for (i, &b) in ext.iter().enumerate().take(4) {
            c.bus.write8(at + 0x10 + i as u32, b);
        }
        c.bus.write32(at + 0x14, alpha);
    }

    fn v109_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0038_66f0);
        fill(c, &mut r, V109_MODEL, 0x60 / 4);
        fill(c, &mut r, V109_BASE, 0x2100 / 4);
        fill(c, &mut r, V109_KNOWN, 0x40 / 4);
        let mask = match seed % 4 {
            0 => 0u32,
            1 => 1,
            2 => 0b10,
            _ => 0b101,
        };
        c.bus.write32(CFG, mask);
        let initial_count = (seed / 4) % 4;
        c.bus.write32(V109_COUNT, initial_count);

        let names: [(&[u8], &[u8], u32); 7] = [
            (&b"alph"[..], &b""[..], 0x3fc0_0000),
            (&b"ea12"[..], &b""[..], 0xc000_0000),
            (&b"tex1"[..], &b"env7"[..], 0x3fff_0000),
            (&b"body"[..], &b"xyz"[..], 0x3f80_0000),
            (&b"rock"[..], &b"env"[..], 0xc020_0000),
            (&b"tree"[..], &b"enx1"[..], 0x4049_0fdb),
            (&b"mist"[..], &b"eax1"[..], 0xbfc0_0000),
        ];
        for (i, (first, ext, alpha)) in names.into_iter().enumerate() {
            put_name(
                c,
                V109_BASE + V109_NAMES + 0x20 * i as u32,
                first,
                ext,
                alpha,
            );
        }
        for idx in 0..5u32 {
            c.bus.write16(
                V109_BASE + V109_TEXMAP + 4 * idx,
                0x0103u16.wrapping_add((idx as u16).wrapping_mul(0x13)),
            );
        }

        let nbone: i32 = match seed % 6 {
            0 => 0,
            1 => -1,
            _ => 2,
        };
        for i in 0..2u32 {
            let bone = V109_BASE + V109_BONES + i * REL_BONE_STRIDE;
            let (tex, off): (i16, i16) = if i == 0 {
                if (seed / 2) % 2 == 0 {
                    ((seed % 4) as i16, -3)
                } else {
                    ((seed % 4) as i16, (1 + seed % 3) as i16)
                }
            } else if (seed / 2) % 2 == 0 {
                ((1 + seed % 3) as i16, (2 + seed % 4) as i16)
            } else {
                ((1 + seed % 3) as i16, -7)
            };
            c.bus.write16(bone + REL_BONE_TEX, tex as u16);
            c.bus.write16(bone + REL_BONE_OFF, off as u16);
        }

        let nblend: i32 = match seed % 7 {
            0 => 0,
            1 => -1,
            _ => 2,
        };
        for k in 0..4u32 {
            let bl = V109_BASE + V109_BLENDS + k * REL_BLEND_STRIDE;
            c.bus.write32(bl + REL_BLEND_COUNT, 0);
            c.bus.write32(bl + REL_BLEND_W, 0);
            c.bus.write32(bl + REL_BLEND_INDEX, 0x50 + k);
        }
        for i in 0..2u32 {
            let bl = V109_BASE + V109_BLENDS + i * REL_BLEND_STRIDE;
            let bcount = if (seed + i) % 3 == 0 {
                0u32
            } else {
                1 + ((seed / 5 + i) % 2)
            };
            c.bus.write32(bl + REL_BLEND_COUNT, bcount);
            let w_off = V109_W + i * 0x10;
            c.bus.write32(bl + REL_BLEND_W, w_off);
            c.bus.write32(bl + REL_BLEND_INDEX, 0x70 + i);
            for j in 0..2u32 {
                let rec = V109_BASE + w_off + j * 4;
                c.bus.write8(rec, (seed as u8).wrapping_add(j as u8));
                c.bus.write8(rec + 1, 0x33);
                c.bus.write8(
                    rec + 2,
                    0xf8u8.wrapping_add((seed as u8).wrapping_add(j as u8)),
                );
                c.bus.write8(rec + 3, ((seed + i + j) % 4) as u8);
            }
        }

        let nmat: i32 = match seed % 8 {
            0 => 0,
            1 => -1,
            _ => 2,
        };
        for i in 0..2u32 {
            let mt = V109_BASE + V109_MATS + i * REL_MAT_STRIDE;
            let mcount = if (seed + i) % 4 == 0 {
                0u32
            } else {
                1 + ((seed / 2 + i) % 2)
            };
            c.bus.write32(mt + REL_MAT_FLAGS, 0x1234 + i * 0x111 + seed);
            let name_idx = (seed + i * 2) % 7;
            c.bus.write32(mt + REL_MAT_TEX, 0x40 + name_idx);
            c.bus.write32(mt + REL_MAT_ENV, 0);
            c.bus.write32(mt + REL_MAT_COUNT, mcount);
            let subs_off = V109_SUBS + i * 0x40;
            c.bus.write32(mt + REL_MAT_SUBS, subs_off);
            for j in 0..2u32 {
                let sub = V109_BASE + subs_off + j * REL_SUB_STRIDE;
                let items_off = V109_ITEMS + ((i * 2 + j) % 4) * 0x20;
                let sub_count = if (seed + i * 2 + j) % 3 == 0 {
                    0u32
                } else {
                    1 + ((seed / 3 + i + j) % 2)
                };
                c.bus.write32(sub + REL_SUB_ITEMS, items_off);
                c.bus.write32(sub + REL_SUB_COUNT, sub_count);
                for k in 0..2u32 {
                    let item = V109_BASE + items_off + k * REL_ITEM_STRIDE;
                    let a = 0x0000_0100u32
                        .wrapping_add((seed.wrapping_mul(0x101)) ^ (i * 17 + j * 31 + k * 7));
                    let b =
                        0x8000_0000u32 ^ seed.wrapping_mul(0x9e37).wrapping_add(i * 13 + j * 5 + k);
                    c.bus.write32(item + REL_ITEM_A, a);
                    c.bus.write32(item + REL_ITEM_B, b);
                }
            }
        }

        let nlist: i32 = match seed % 8 {
            0 => 0,
            1 => -1,
            _ => 2,
        };
        for i in 0..2u32 {
            let list = V109_BASE + V109_PLIST + i * REL_LIST_STRIDE;
            let lcount = match i {
                0 => {
                    if (seed / 2) % 2 == 0 {
                        0u32
                    } else {
                        2
                    }
                }
                _ => {
                    if (seed / 3) % 2 == 0 {
                        1
                    } else {
                        0
                    }
                }
            };
            c.bus.write32(list + REL_LIST_COUNT, lcount);
            let idx_off = V109_IDX + i * 0x20;
            c.bus.write32(list + REL_LIST_IDX, idx_off);
            for j in 0..2u32 {
                let bidx = (seed + i * 2 + j) % 4;
                c.bus.write32(V109_BASE + idx_off + j * 4, bidx);
            }
        }

        c.bus.write32(V109_MODEL + REL_BONES_OFF, V109_BONES);
        c.bus.write32(V109_MODEL + REL_MATS_OFF, V109_MATS);
        c.bus.write32(V109_MODEL + REL_LISTS_OFF, V109_PLIST);
        c.bus.write32(V109_MODEL + REL_BLENDS_OFF, V109_BLENDS);
        c.bus.write32(V109_MODEL + REL_PBLEND, 0xdead_0001);
        c.bus.write32(V109_MODEL + REL_PLIST, 0xdead_0002);
        c.bus.write32(V109_MODEL + REL_F40, 0xdead_0003);
        c.bus.write16(V109_MODEL + REL_NBLEND, nblend as u16);
        c.bus.write16(V109_MODEL + REL_NLIST, nlist as u16);
        c.bus.write16(V109_MODEL + REL_NMAT, nmat as u16);
        c.bus.write16(V109_MODEL + REL_NBONE, nbone as u16);

        let texmap = V109_BASE + V109_TEXMAP;
        c.g[A0][0] = ptr_full(&mut r, seed, OBJ);
        c.g[A1][0] = ptr_full(&mut r, seed, V109_MODEL);
        c.g[A2][0] = ptr_full(&mut r, seed, V109_BASE);
        c.g[A3][0] = ptr_full(&mut r, seed, texmap);
        c.g[T0][0] = ptr_full(&mut r, seed, V109_COUNT);
        c.g[T1][0] = ptr_full(&mut r, seed, V109_KNOWN);
        c.g[T2][0] = full64(&mut r);
    }

    #[test]
    fn ps2_graphics_man_v109_boundary() {
        install_fakes();
        fakes::boundary(old_v109, new_v109, 64, &|c, seed| {
            c.pc = 0x0038_66f0;
            v109_setup(c, seed);
        });
    }

    // --- mEmitter_AllocData. ------------------------------------------------------------------
    // Branches: count zero and nonzero (size 0 and 4*count), both calls (`DynamicEmitter_AllocData`
    // with whole noncanonical self, `operator new` with size, 0x492690, 0, 0); fake allocator
    // answers a noncanonical 64-bit pointer, whose low word is stored at self+0x204 and whose
    // whole value is returned through RESULT. The dead `a0 = -1`/`v1 = count - 1` registers are
    // not reproduced.

    pair!(
        old_alloc_data,
        new_alloc_data,
        ssx3_ee::s12::f_00371548__generated,
        a_m_emitter_alloc_data,
        Out::V0
    );

    #[test]
    fn m_emitter_alloc_data_boundary() {
        install_fakes();
        fakes::boundary(old_alloc_data, new_alloc_data, 16, &|c, seed| {
            c.pc = 0x0037_1548;
            let mut r = prepare(c, seed, 0x0037_1548);
            fill(c, &mut r, OBJ + 0x160, 0x100 / 4);
            let count = if seed % 4 == 0 {
                0u32
            } else {
                (seed % 9) as u32
            };
            c.bus.write32(OBJ + EMITTER_COUNT, count);
            c.bus.write64(
                CFG + 0x20,
                0xdead_beef_1234_5678u64 ^ (seed as u64).wrapping_mul(0x0101_0101_0101_0101),
            );
            c.g[A0][0] = ptr_full(&mut r, seed, OBJ);
        });
    }
}
