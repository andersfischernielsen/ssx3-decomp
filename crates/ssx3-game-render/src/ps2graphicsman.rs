//! `ps2graphicsman` (renderer), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-ps2graphicsman-1`): the texture-manager slot allocators/freers, shutdown,
//! frame-buffer allocation, VRAM lock helpers, packed packet emitters, filter/function setters,
//! the base `GraphicsMan` destructor/colour-mask/name-cache/shape-bank helpers and texture free.
//!
//! `TexMan`, `PS2GraphicsMan`, their `TexInfo` records, VRAM heap block tables and GIF/DMA
//! cursors stay in guest RAM at their original layouts, reached through the named offsets below.
//! Calls into code that is still register-level (same-unit calls included) stay `gcall`/
//! `call_full` calls by address with whole 64-bit argument lanes, so the call logs match the
//! generated twins' calls through the shard wrappers.
//!
//! `TexMan_BindTextures` (0x00368660): the uploads are decided in Rust (the two texture slots,
//! their format-dependent heap, address and clut allocations); the upload cursor and the GIF
//! block handle are two guest words lent (`scratch::lend`) to the three packet emitters
//! (`TexMan_EmitImageUpload`, `TexMan_EmitClutUpload`, `TexMan_EmitTex0`) that take them by
//! pointer. Accepted bridge: filled by typed code before each call and read back right after; the
//! emitters have no cursor-value cores yet.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the lent outgoing stack arguments and cursor cells), `mult` LO/HI leftovers are kept where the
//! old body computes with `mult`, stale argument registers for callees that ignore them, and event
//! back-edge delivery timing in loops (native code charges no cycles, so the 60 Hz boundary
//! fixtures never make an event due). Kernel services: none.

use crate::abi::{mult, set_ret};
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const OPERATOR_DELETE: u32 = 0x0031_7e50;
const VRAM_HEAP_FREE_BLOCK: u32 = 0x0036_63d8;
const VRAM_HEAP_FREE_UNLOCKED: u32 = 0x0036_6548;
const VRAM_HEAP_ALLOC: u32 = 0x0036_6ce0;
const TEX_MAN_FREE_NB_TEX_INFO: u32 = 0x0036_71c8;
const TEX_MAN_DESTROY_NB_TEX_INFO_ARRAY: u32 = 0x0036_7230;
const TEX_MAN_FREE_B_TEX_INFO: u32 = 0x0036_72c0;
const TEX_MAN_DESTROY_B_TEX_INFO_ARRAY: u32 = 0x0036_7310;
const TEX_MAN_LOAD_TEXTURE: u32 = 0x0036_7440;
const TEX_MAN_EMIT_IMAGE_UPLOAD: u32 = 0x0036_8170;
const TEX_MAN_EMIT_CLUT_UPLOAD: u32 = 0x0036_84f0;
const TEX_MAN_EMIT_TEX0: u32 = 0x0036_8970;
const SPR_STREAM_BEGIN_BLOCK: u32 = 0x0038_f460;
const SPR_STREAM_END_BLOCK_ALIGNED: u32 = 0x0038_f668;
const EA_MEM_COPY: u32 = 0x003e_6574;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// `D_004A4068`: the name used for locked frame textures.
const TEX_LOCK_DEFAULT_NAME: u32 = 0x004a_4068;
/// `gp + 0x2a90`: the `GraphicsMan` singleton pointer.
const GP_GRAPHICS_MAN: u32 = 0x2a90;

/// `TexMan` fields.
const TM_NUM_BTEX: u32 = 0x00;
const TM_NUM_NBTEX: u32 = 0x04;
const TM_TEX_SLOTS: u32 = 0x08;
const TM_NB_FREE_HEAD: u32 = 0x1f48;
const TM_BOUND_TEX: u32 = 0x1f4c;
const TM_BOUND_TEX1: u32 = 0x1f50;
const TM_BOUND_CLUT: u32 = 0x1f54;
const TM_VRAM_HEAP: u32 = 0x1f60;
const TM_VRAM_BLOCKS_PTR: u32 = 0x3f50;
const TM_TEMP_VRAM_HEAP: u32 = 0x4350;
const TM_TEMP_VRAM_BLOCKS_PTR: u32 = 0x6340;
const TM_TEXTURE_NAME_ARRAY: u32 = 0x280;
const TM_TEXTURE_NAME_COUNT: u32 = 0xe80;

/// `TexInfo` fields.
const TEX_OWNED: u32 = 0x00;
const TEX_FORMAT: u32 = 0x0c;
const TEX_BUF_A: u32 = 0x1c;
const TEX_BUF_B: u32 = 0x20;
const TEX_SLOT_A: u32 = 0x28;
const TEX_SLOT_B: u32 = 0x2c;
const TEX_VRAM_BLOCK_A: u32 = 0x30;
const TEX_VRAM_BLOCK_B: u32 = 0x34;
const TEX_TEX0: u32 = 0x38;
const TEX_TEX1: u32 = 0x40;

/// VramHeap block layout.
const VRAM_BLOCK_STRIDE: u32 = 0x1c;
const VRAM_BLOCK_FLAGS: u32 = 0x00;
const VRAM_BLOCK_OWNER: u32 = 0x08;
const VRAM_BLOCK_FRAME_BUFFER_OWNER: u32 = 0x7fff_ffff;
const VRAM_BLOCK_IN_USE: u32 = 0x20;
const VRAM_BLOCK_RESIDENT: u32 = 0x02;

/// `TexInfo` fields as viewed by the CLUT-upload packet emitter (generated offsets).
const UP_TEX_PSM: u32 = 0x0c;
const UP_TEX_ADDR: u32 = 0x20;
const UP_TEX_DBP: u32 = 0x2c;

/// `GraphicsMan` / `PS2GraphicsMan` fields.
const GM_SHAPE_BANK_A: u32 = 0x278;
const GM_SHAPE_BANK_B: u32 = 0x27c;
const GM_SHAPE_BANK_COUNT: u32 = 0xe80;
const GM_COLOR_MASK: u32 = 0xed8;
const GM_COLOR_MASK_HALF: u32 = 0xee8;
const GM_BLENDED_HISTORY_PTR: u32 = 0xf48;
const GM_BLENDED_HISTORY_COUNT: u32 = 0xf4c;
const GM_VTABLE: u32 = 0x10d8;
const GM_VTABLE_0: u32 = 0x0049_3950;
const GM_COLOR_MASK_VSLOT: u32 = 62 * 8;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.bus.write32(a, v);
}

#[inline]
fn wr16(c: &mut Cpu, a: u32, v: u16) {
    c.bus.write16(a, v);
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

// --- TexMan_AllocNBTexInfo (0x367150). ---------------------------------------------------------

/// `int TexMan_AllocNBTexInfo(TexMan* this)` (0x367150): pop the free texture slot at `+0x1f48`,
/// bump the live NB count, allocate a fresh `0x58`-byte `TexInfo` and store it in the slot.
/// Returns the slot id sign-extended.
pub fn tex_man_alloc_nb_tex_info(c: &mut Cpu, this: u32) -> R<u64> {
    const TEX_INFO_SIZE: u32 = 0x58;
    const TEX_INFO_TAG: u32 = 0x0049_2068;
    const TEX_INFO_FLAGS: u32 = 0x2100_0000;
    let free_head = rd32(c, this.wrapping_add(TM_NB_FREE_HEAD));
    let next = rd32(c, free_head);
    let count = rd32(c, this.wrapping_add(TM_NUM_NBTEX)).wrapping_add(1);
    let diff = free_head.wrapping_sub(8).wrapping_sub(this);
    let id = ((diff as i32) >> 2) as u32;
    let slot = this
        .wrapping_add(TM_TEX_SLOTS)
        .wrapping_add(id.wrapping_mul(4));
    wr32(c, this.wrapping_add(TM_NB_FREE_HEAD), next);
    wr32(c, this.wrapping_add(TM_NUM_NBTEX), count);
    let ptr = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
        c,
        TEX_INFO_SIZE,
        TEX_INFO_TAG,
        TEX_INFO_FLAGS,
        0,
    )?;
    wr32(c, slot, ptr);
    Ok(sx(id))
}

// --- TexMan_FreeNBTexInfo (0x3671c8). ----------------------------------------------------------

/// `void TexMan_FreeNBTexInfo(TexMan* this, int id)` (0x3671c8): delete the slot's `TexInfo`, push
/// the slot onto the `+0x1f48` free list and decrement the live NB count. Returns the new count
/// sign-extended (the old body's live `v0`).
pub fn tex_man_free_nb_tex_info(c: &mut Cpu, this: u32, id: u32) -> R<u64> {
    let off = id.wrapping_shl(2);
    let slot = this.wrapping_add(8).wrapping_add(off);
    let ptr = rd32(c, slot);
    ssx3_game_mem::delete::call_builtin_delete_a(c, ptr)?;
    let free_head = rd32(c, this.wrapping_add(TM_NB_FREE_HEAD));
    let new_head = this.wrapping_add(8).wrapping_add(off);
    wr32(c, slot, free_head);
    wr32(c, this.wrapping_add(TM_NB_FREE_HEAD), new_head);
    let count = rd32(c, this.wrapping_add(TM_NUM_NBTEX)).wrapping_sub(1);
    wr32(c, this.wrapping_add(TM_NUM_NBTEX), count);
    Ok(sx(count))
}

// --- TexMan_AllocBTexInfo (0x367260). ----------------------------------------------------------

/// `void TexMan_AllocBTexInfo(TexMan* this, int id)` (0x367260): allocate a fresh `0x58`-byte
/// `TexInfo` for bank slot `id` and bump the BTex count. Returns the new count sign-extended.
pub fn tex_man_alloc_btex_info(c: &mut Cpu, this: u32, id: u32) -> R<u64> {
    const TEX_INFO_SIZE: u32 = 0x58;
    const TEX_INFO_TAG: u32 = 0x0049_2078;
    const TEX_INFO_FLAGS: u32 = 0x2100_0000;
    let slot = this.wrapping_add(8).wrapping_add(id.wrapping_shl(2));
    let ptr = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
        c,
        TEX_INFO_SIZE,
        TEX_INFO_TAG,
        TEX_INFO_FLAGS,
        0,
    )?;
    wr32(c, slot, ptr);
    let count = rd32(c, this.wrapping_add(TM_NUM_BTEX)).wrapping_add(1);
    wr32(c, this.wrapping_add(TM_NUM_BTEX), count);
    Ok(sx(count))
}

// --- TexMan_FreeBTexInfo (0x3672c0). -----------------------------------------------------------

/// `void TexMan_FreeBTexInfo(TexMan* this, int id)` (0x3672c0): delete bank-slot record `id`,
/// clear the slot and decrement the BTex count. Returns the new count sign-extended.
pub fn tex_man_free_btex_info(c: &mut Cpu, this: u32, id: u32) -> R<u64> {
    let slot = this.wrapping_add(8).wrapping_add(id.wrapping_shl(2));
    let ptr = rd32(c, slot);
    ssx3_game_mem::delete::call_builtin_delete_a(c, ptr)?;
    wr32(c, slot, 0);
    let count = rd32(c, this.wrapping_add(TM_NUM_BTEX)).wrapping_sub(1);
    wr32(c, this.wrapping_add(TM_NUM_BTEX), count);
    Ok(sx(count))
}

// --- TexMan_Shutdown (0x367360). ---------------------------------------------------------------

/// `void TexMan_Shutdown(TexMan* this)` (0x367360): destroy both texture-info arrays, free the two
/// VRAM heaps and reset the cached lookup words to `-1`. Returns `u64::MAX` (the old live `v0`).
pub fn tex_man_shutdown(c: &mut Cpu, this: u64) -> R<u64> {
    let low = this as u32;
    let _ = call_full(
        c,
        TEX_MAN_DESTROY_NB_TEX_INFO_ARRAY,
        [this, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let _ = call_full(
        c,
        TEX_MAN_DESTROY_B_TEX_INFO_ARRAY,
        [this, 0, 0, 0, 0, 0, 0, 0],
    )?;
    gcall(c, VRAM_HEAP_FREE_UNLOCKED, [low.wrapping_add(TM_VRAM_HEAP)])?;
    gcall(
        c,
        VRAM_HEAP_FREE_UNLOCKED,
        [low.wrapping_add(TM_TEMP_VRAM_HEAP)],
    )?;
    wr32(c, low.wrapping_add(TM_BOUND_TEX1), 0xffff_ffff);
    wr32(c, low.wrapping_add(TM_BOUND_TEX), 0xffff_ffff);
    wr32(c, low.wrapping_add(TM_BOUND_CLUT), 0xffff_ffff);
    Ok(u64::MAX)
}

// --- TexMan_EndFrameStub (0x3673d0). -----------------------------------------------------------

/// `void TexMan_EndFrameStub(void)` (0x3673d0): empty end-of-frame hook; leaves `v0` untouched.
pub fn tex_man_end_frame_stub(_c: &mut Cpu) {}

// --- TexMan_AllocFrameBuffer (0x3673d8). -------------------------------------------------------

/// `int TexMan_AllocFrameBuffer(TexMan* this, int size)` (0x3673d8): allocate a block from the
/// main VRAM heap, mark it in-use/resident, tag its owner as the frame buffer and return the
/// sign-extended `flags >> 13`.
pub fn tex_man_alloc_frame_buffer(c: &mut Cpu, this: u32, size: u64) -> R<u64> {
    let heap = this.wrapping_add(TM_VRAM_HEAP);
    let index = call_full(
        c,
        VRAM_HEAP_ALLOC,
        [sx(heap), size, u64::MAX, u64::MAX, u64::MAX, 1, 0, 0],
    )?;
    let idx = index as u32;
    let offset = mult(c, idx, VRAM_BLOCK_STRIDE);
    let nodes = rd32(c, this.wrapping_add(TM_VRAM_BLOCKS_PTR));
    let block = nodes.wrapping_add(offset);
    let flags = rd32(c, block);
    wr32(
        c,
        block.wrapping_add(VRAM_BLOCK_OWNER),
        VRAM_BLOCK_FRAME_BUFFER_OWNER,
    );
    let new_flags = flags | VRAM_BLOCK_IN_USE | VRAM_BLOCK_RESIDENT;
    let ret = sx(((new_flags as i32) >> 13) as u32);
    wr32(c, block.wrapping_add(VRAM_BLOCK_FLAGS), new_flags);
    Ok(ret)
}

// --- TexMan_UnlockVram (0x367b60). -------------------------------------------------------------

/// `void TexMan_UnlockVram(TexMan* man, int index)` (0x367b60): clear the resident flag in the
/// VRAM block of texture `index` (kind-9 textures live in the temp heap). Returns the block's
/// whole 64-bit masked flags (or `u64::MAX` when the texture has no image block).
pub fn tex_man_unlock_vram(c: &mut Cpu, this: u32, index: u32) -> u64 {
    let slot = this
        .wrapping_add(TM_TEX_SLOTS)
        .wrapping_add(index.wrapping_shl(2));
    let tex = rd32(c, slot);
    let slot_a = rd32(c, tex.wrapping_add(TEX_SLOT_A));
    if slot_a == 0xffff_ffff {
        return u64::MAX;
    }
    let id_a = rd32(c, tex.wrapping_add(TEX_VRAM_BLOCK_A));
    let format = rd32(c, tex.wrapping_add(TEX_FORMAT));
    let offset = mult(c, id_a, VRAM_BLOCK_STRIDE);
    let blocks_field = if format == 9 {
        this.wrapping_add(TM_TEMP_VRAM_BLOCKS_PTR)
    } else {
        this.wrapping_add(TM_VRAM_BLOCKS_PTR)
    };
    let blocks = rd32(c, blocks_field);
    let block = blocks.wrapping_add(offset);
    let old_flags = c.lw(block);
    let new_flags = old_flags & !(VRAM_BLOCK_RESIDENT as u64);
    c.sw(block, new_flags);
    new_flags
}

// --- TexMan_LockTexture (0x367cd0). ------------------------------------------------------------

/// `void TexMan_LockTexture(int a0, int a1, int a2, int a3)` (0x367cd0): load a texture with
/// fixed lock parameters (`pixels=0`, name `D_004A4068`, residency 3, owned 0, id -1), the four
/// outgoing stack words in lent guest memory. Returns the callee's whole 64-bit `v0`.
pub fn tex_man_lock_texture(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    // The callee reads its four stack arguments at `sp + 0x00..0x18`.
    lend(c, 0x20, |c, args| {
        wr32(c, args.wrapping_add(8), 3);
        wr32(c, args.wrapping_add(0x18), 0xffff_ffff);
        wr32(c, args, 0);
        wr32(c, args.wrapping_add(0x10), 0);
        call_full(
            c,
            TEX_MAN_LOAD_TEXTURE,
            [this, 0, TEX_LOCK_DEFAULT_NAME as u64, a1, a2, 0, a3, 0],
        )
    })
}

// --- TexMan_EmitPath3Window (0x368138). --------------------------------------------------------

/// `void TexMan_EmitPath3Window(TexMan* man, void** cursor)` (0x368138): append the 16-byte PATH3
/// tag packet at `*cursor` and advance `*cursor` by `0x10`, reloading the cursor before each
/// store. Returns the sign-extended new cursor.
pub fn tex_man_emit_path3_window(c: &mut Cpu, cursor: u32) -> u32 {
    let p0 = rd32(c, cursor);
    c.bus.write64(p0, 0x0044_b200_3000_0022);
    let p1 = rd32(c, cursor);
    c.bus.write64(p1.wrapping_add(8), 0);
    let p2 = rd32(c, cursor);
    let next = p2.wrapping_add(0x10);
    wr32(c, cursor, next);
    next
}

// --- TexMan_EmitClutUpload (0x3684f0). ---------------------------------------------------------

/// `void TexMan_EmitClutUpload(Ps2UpMgr* this, int idx, ulong** dma, ulong** gif)` (0x3684f0):
/// build the `0xB0`-byte CLUT-upload GIF packet for `this->texs[idx]` at `*gif`, append a PATH3
/// tag at `*dma` through `TexMan_EmitPath3Window`, advance both cursors. The path3 cursor cell is
/// one lent guest word for that call; the returned `v0` is the sign-extended new
/// `*dma` cursor.
pub fn tex_man_emit_clut_upload(
    c: &mut Cpu,
    this: u32,
    idx: u32,
    dma: u32,
    gif_cell: u32,
) -> R<u32> {
    let slot = this
        .wrapping_add(TM_TEX_SLOTS)
        .wrapping_add(idx.wrapping_shl(2));
    let tex = rd32(c, slot);
    let saved_d = rd32(c, dma);
    let psm = rd32(c, tex.wrapping_add(UP_TEX_PSM));
    let small = psm.wrapping_sub(0xb) < 2;
    let (w, h, qwc): (u64, u64, u64) = if small {
        (8, 2, 0x10)
    } else {
        (0x10, 0x10, 0x40)
    };
    let p = rd32(c, gif_cell);
    c.bus.write64(p.wrapping_add(0x18), 0xe);
    c.bus
        .write64(p.wrapping_add(0x10), (0x1000_0000u64 << 32) | 4);
    c.bus.write64(p, 0x1000_0006);
    c.bus.write64(p.wrapping_add(8), 0);
    let dbp = rd32(c, tex.wrapping_add(UP_TEX_DBP));
    c.bus.write64(p.wrapping_add(0x28), 0x50);
    c.bus.write64(p.wrapping_add(0x38), 0x51);
    c.bus.write64(p.wrapping_add(0x40), (h << 32) | w);
    c.bus.write64(p.wrapping_add(0x48), 0x52);
    c.bus.write64(p.wrapping_add(0x58), 0x53);
    c.bus.write64(p.wrapping_add(0x60), qwc | (0x8000u64 << 44));
    c.bus.write64(
        p.wrapping_add(0x20),
        ((dbp as u64) << 32) | (0x8000u64 << 33),
    );
    c.bus.write64(p.wrapping_add(0x30), 0);
    c.bus.write64(p.wrapping_add(0x50), 0);
    c.bus.write64(p.wrapping_add(0x68), 0);
    let addr = rd32(c, tex.wrapping_add(UP_TEX_ADDR));
    c.bus.write64(p.wrapping_add(0x78), 0);
    c.bus.write64(p.wrapping_add(0x88), 0);
    c.bus.write64(p.wrapping_add(0xa0), 0);
    c.bus.write64(
        p.wrapping_add(0x70),
        0x3000_0000u64 | qwc | ((addr as u64) << 32),
    );
    c.bus.write64(p.wrapping_add(0x80), 0x1000_0002);
    c.bus
        .write64(p.wrapping_add(0x90), (0x1000_0000u64 << 32) | 0x8001);
    c.bus.write64(p.wrapping_add(0x98), 0xe);
    c.bus.write64(p.wrapping_add(0xa8), 0x3f);
    // The path3 cursor cell, lent to `TexMan_EmitPath3Window`, which advances it.
    let new_d = lend(c, 0x10, |c, cell| {
        wr32(c, cell, saved_d);
        call_tex_man_emit_path3_window(c, cell)
    })?;
    wr32(c, dma, new_d);
    wr32(c, gif_cell, p.wrapping_add(0xb0));
    Ok(new_d)
}

// --- TexMan_BindTextures (0x368660). ------------------------------------------------------------

/// The `TexInfo` fields `TexMan_BindTextures` reads and writes.
const BT_TEX_PSM: u32 = 0x0c;
const BT_TEX_SIZE: u32 = 0x14;
const BT_TEX_CLUT: u32 = 0x20;
const BT_TEX_ADDR: u32 = 0x28;
const BT_TEX_NODE: u32 = 0x30;
const BT_TEX_CADDR: u32 = 0x2c;
const BT_TEX_CNODE: u32 = 0x34;
const BT_HEAP_NODES: u32 = 0x1ff0;
const BT_NODE_SIZE: u32 = 0x1c;
const BT_BOUND_STATE: u32 = 0x1f4c;
const BT_GP_STREAM: u32 = 0x1384;

/// `int TexMan_BindTextures(TexMan* self, int a, int b, int a3, u32* pp, u32* gifOut)`
/// (0x368660): make textures `a` and `b` resident (image upload and clut upload where their
/// address / clut address is still unset), end the GIF block, add the empty-packet filler when
/// nothing was sent, bind `TEX0` for each and store the advanced upload cursor at `*pp`. Nothing
/// is done when both indices are negative.
pub fn tex_man_bind_textures(
    c: &mut Cpu,
    this_full: u64,
    a: u64,
    b: u64,
    a3: u32,
    pp: u32,
    gif_out: u32,
) -> R<()> {
    let this = this_full as u32;
    if (a as i64) < 0 && (b as i64) < 0 {
        return Ok(());
    }
    // The upload cursor and the GIF block cells, lent to the packet emitters that advance them.
    lend(c, 0x10, |c, cells| -> R<()> {
        let (cur_cell, gif_cell) = (cells, cells.wrapping_add(4));
        let gp = c.g[GP][0] as u32;
        let cur0 = rd32(c, pp);
        wr32(c, cur_cell, cur0);
        wr32(c, gif_cell, 0);
        let a3_lane = sx(a3);
        let mut sent = false;
        for k in 0..2u32 {
            let (idx, other) = if k != 0 { (b, a) } else { (a, b) };
            if (idx as i64) < 0 {
                continue;
            }
            let tex = rd32(c, this.wrapping_add((idx as u32) << 2).wrapping_add(8));
            let psm = rd32(c, tex.wrapping_add(BT_TEX_PSM));
            let (heap, shift) = if psm == 9 {
                (this.wrapping_add(TM_TEMP_VRAM_HEAP), 2u32)
            } else {
                (this.wrapping_add(TM_VRAM_HEAP), 0)
            };
            // Begin the GIF block once (the first upload of the call).
            let begin = |c: &mut Cpu| -> R<()> {
                if rd32(c, gif_cell) == 0 {
                    let stream = c.lw(gp.wrapping_add(BT_GP_STREAM));
                    let at = c.lw(gif_out);
                    let blk = call_full(
                        c,
                        SPR_STREAM_BEGIN_BLOCK,
                        [stream, at, u64::MAX, 0, 0, 0, 0, 0],
                    )?;
                    wr32(c, gif_cell, blk as u32);
                }
                Ok(())
            };
            if (rd32(c, tex.wrapping_add(BT_TEX_ADDR)) as i32) < 0 {
                wr32(
                    c,
                    this.wrapping_add(BT_BOUND_STATE).wrapping_add(k << 2),
                    u32::MAX,
                );
                let size = c.lw(tex.wrapping_add(BT_TEX_SIZE));
                let n = call_full(
                    c,
                    VRAM_HEAP_ALLOC,
                    [sx(heap), size, idx, other, a3_lane, 1, 0, 0],
                )? as u32;
                let nodes = rd32(c, heap.wrapping_add(BT_HEAP_NODES));
                let flags = rd32(c, nodes.wrapping_add(n.wrapping_mul(BT_NODE_SIZE)));
                wr32(c, tex.wrapping_add(BT_TEX_NODE), n);
                wr32(
                    c,
                    tex.wrapping_add(BT_TEX_ADDR),
                    (((flags as i32) >> 8) as u32) << shift,
                );
                begin(c)?;
                call_full(
                    c,
                    TEX_MAN_EMIT_IMAGE_UPLOAD,
                    [this_full, idx, sx(cur_cell), sx(gif_cell), 0, 0, 0, 0],
                )?;
                sent = true;
            }
            if rd32(c, tex.wrapping_add(BT_TEX_CLUT)) == 0
                || (rd32(c, tex.wrapping_add(BT_TEX_CADDR)) as i32) >= 0
            {
                continue;
            }
            wr32(c, this.wrapping_add(TM_BOUND_CLUT), u32::MAX);
            let psm = rd32(c, tex.wrapping_add(BT_TEX_PSM));
            let size: u64 = if 1u64 < sx(psm.wrapping_sub(0xb)) {
                0x400
            } else {
                0x100
            };
            let n = call_full(
                c,
                VRAM_HEAP_ALLOC,
                [
                    sx(this.wrapping_add(TM_VRAM_HEAP)),
                    size,
                    idx,
                    other,
                    a3_lane,
                    0,
                    0,
                    0,
                ],
            )? as u32;
            let nodes = rd32(c, this.wrapping_add(TM_VRAM_BLOCKS_PTR));
            let node = nodes.wrapping_add(n.wrapping_mul(BT_NODE_SIZE));
            let flags = rd32(c, node) | 4;
            wr32(c, node, flags);
            wr32(c, tex.wrapping_add(BT_TEX_CNODE), n);
            wr32(
                c,
                tex.wrapping_add(BT_TEX_CADDR),
                ((flags as i32) >> 8) as u32,
            );
            begin(c)?;
            call_full(
                c,
                TEX_MAN_EMIT_CLUT_UPLOAD,
                [this_full, idx, sx(cur_cell), sx(gif_cell), 0, 0, 0, 0],
            )?;
            sent = true;
        }
        let gif = rd32(c, gif_cell);
        if gif != 0 {
            let stream = c.lw(gp.wrapping_add(BT_GP_STREAM));
            let end = call_full(
                c,
                SPR_STREAM_END_BLOCK_ALIGNED,
                [stream, sx(gif), 4, 0, 0, 0, 0, 0],
            )?;
            wr32(c, gif_out, end as u32);
        }
        if !sent {
            let cur = rd32(c, cur_cell);
            c.bus.write64(cur, 0x1000_0001);
            c.bus.write64(cur.wrapping_add(8), 0);
            c.bus.write64(cur.wrapping_add(0x10), 0);
            c.bus.write64(cur.wrapping_add(0x18), 0x8800u64 << 45);
            wr32(c, cur_cell, cur.wrapping_add(0x20));
        }
        if (a as i64) >= 0 {
            call_full(
                c,
                TEX_MAN_EMIT_TEX0,
                [this_full, a, 0, sx(cur_cell), 0, 0, 0, 0],
            )?;
        }
        if (b as i64) >= 0 {
            call_full(
                c,
                TEX_MAN_EMIT_TEX0,
                [this_full, b, 1, sx(cur_cell), 0, 0, 0, 0],
            )?;
        }
        let cur = rd32(c, cur_cell);
        wr32(c, pp, cur);
        Ok(())
    })
}

// --- TexMan_SetTex1Filter (0x369130). ----------------------------------------------------------

/// `void TexMan_SetTex1Filter(TexMan* man, int index, uint a2, uint a3, uint t0, uint t1)`
/// (0x369130): rewrite the TEX1 word at `tex+0x40` with `(t0&3)<<19`, `(t1&0xfff)<<32`,
/// `(a2&7)<<6` and `(a3&1)<<5` in the old mask order, returning the new whole 64-bit word.
pub fn tex_man_set_tex1_filter(
    c: &mut Cpu,
    this: u32,
    index: u32,
    a2: u32,
    a3: u32,
    t0: u32,
    t1: u32,
) -> u64 {
    let slot = this
        .wrapping_add(TM_TEX_SLOTS)
        .wrapping_add(index.wrapping_shl(2));
    let tex = rd32(c, slot);
    let mut v = c.ld(tex.wrapping_add(TEX_TEX1));
    let t0_bits = ((t0 & 3) as u64) << 19;
    let t1_bits = ((t1 & 0xfff) as u64) << 32;
    let a2_bits = ((a2 & 7) as u64) << 6;
    let a3_bits = ((a3 & 1) as u64) << 5;
    v &= 0xffff_ffff_ffe7_ffff;
    v |= t0_bits;
    v &= 0xffff_f000_ffff_ffff;
    v |= t1_bits;
    v &= 0xffff_ffff_ffff_fe3f;
    v |= a2_bits;
    v &= 0xffff_ffff_ffff_ffdf;
    v |= a3_bits;
    c.sd(tex.wrapping_add(TEX_TEX1), v);
    v
}

// --- TexMan_SetTexFunction (0x3691b0). ---------------------------------------------------------

/// `void TexMan_SetTexFunction(TexMan* man, int index, uint mode)` (0x3691b0): when the whole
/// 64-bit `index` is not `-1`, replace bits 32..34 of the TEX0 word at `tex+0x38` with `mode&3`.
/// Returns the new whole 64-bit TEX0 word, or `0xffff_ffff_ffff_fffc` for the `-1` skip path.
pub fn tex_man_set_tex_function(c: &mut Cpu, this: u32, index: u64, mode: u32) -> u64 {
    if index == u64::MAX {
        return 0xffff_ffff_ffff_fffc;
    }
    let slot = this
        .wrapping_add(TM_TEX_SLOTS)
        .wrapping_add((index as u32).wrapping_shl(2));
    let tex = rd32(c, slot);
    let tex0 = c.ld(tex.wrapping_add(TEX_TEX0));
    let word = (tex0 & 0xffff_ffe7_ffff_ffff) | (((mode & 3) as u64) << 35);
    c.sd(tex.wrapping_add(TEX_TEX0), word);
    word
}

// --- GraphicsMan_dtor (0x3695d8). --------------------------------------------------------------

/// `GraphicsMan::~GraphicsMan()` (0x3695d8): store the base vtable at `+0x10d8`, clear the
/// singleton pointer `gp+0x2a90`, and when the low delete flag is set call `operator delete`.
/// Returns `0x0049_3950` on the no-delete path or the callee's whole `v0`.
pub fn graphics_man_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<u64> {
    let low = this as u32;
    c.sw(low.wrapping_add(GM_VTABLE), GM_VTABLE_0 as u64);
    let gp = c.g[GP][0] as u32;
    c.sw(gp.wrapping_add(GP_GRAPHICS_MAN), 0);
    if flags & 1 == 0 {
        return Ok(GM_VTABLE_0 as u64);
    }
    call_full(c, OPERATOR_DELETE, [this, 0, 0, 0, 0, 0, 0, 0])
}

// --- GraphicsMan_SetColorMask (0x369610). ------------------------------------------------------

/// `void GraphicsMan_SetColorMask(GraphicsMan* man, uint* mask)` (0x369610): store four inverted
/// words at `+0xed8`, two `0x7fff` halfwords at `+0xee8`, then dispatch vtable slot 62 with
/// `(this+delta, mask)`. Returns the slot's whole 64-bit `v0`.
pub fn graphics_man_set_color_mask(c: &mut Cpu, this: u32, mask: u64) -> R<u64> {
    let mask_at = mask as u32;
    let dst = this.wrapping_add(GM_COLOR_MASK);
    for i in 0..4u32 {
        let w = rd32(c, mask_at.wrapping_add(i.wrapping_mul(4)));
        wr32(c, dst.wrapping_add(i.wrapping_mul(4)), !w);
    }
    let half = this.wrapping_add(GM_COLOR_MASK_HALF);
    wr16(c, half, 0x7fff);
    wr16(c, half.wrapping_add(2), 0x7fff);
    let vt = rd32(c, this.wrapping_add(GM_VTABLE));
    let delta = c.lh(vt.wrapping_add(GM_COLOR_MASK_VSLOT)) as u32;
    let target = rd32(c, vt.wrapping_add(GM_COLOR_MASK_VSLOT).wrapping_add(4));
    let adjusted = sx(this.wrapping_add(delta));
    call_full(c, target, [adjusted, mask, 0, 0, 0, 0, 0, 0])
}

// --- PS2GraphicsMan_SetTextureNameCache (0x369690). --------------------------------------------

/// `void PS2GraphicsMan_SetTextureNameCache(this, count, const void* src)` (0x369690): store
/// `count` at `+0xe80` and copy `count*12` bytes from `src` to `+0x280` through `EA_MemCopy`.
/// Returns the incoming whole 64-bit `this` (the old body's live `v0`).
pub fn ps2_graphics_man_set_texture_name_cache(
    c: &mut Cpu,
    this: u64,
    count: u32,
    src: u64,
) -> R<u64> {
    let low = this as u32;
    let length = mult(c, count, 12);
    let dst = low.wrapping_add(TM_TEXTURE_NAME_ARRAY);
    wr32(c, low.wrapping_add(TM_TEXTURE_NAME_COUNT), count);
    call_full(c, EA_MEM_COPY, [sx(dst), src, sx(length), 0, 0, 0, 0, 0])?;
    Ok(this)
}

// --- PS2GraphicsMan_SetShapeBanks (0x369890). --------------------------------------------------

/// `void PS2GraphicsMan_SetShapeBanks(PS2GraphicsMan* man, uint a, uint b)` (0x369890): store the
/// two shape banks and clear the bank count; leaves `v0` untouched.
pub fn ps2_graphics_man_set_shape_banks(c: &mut Cpu, this: u32, a: u32, b: u32) {
    wr32(c, this.wrapping_add(GM_SHAPE_BANK_B), b);
    wr32(c, this.wrapping_add(GM_SHAPE_BANK_A), a);
    wr32(c, this.wrapping_add(GM_SHAPE_BANK_COUNT), 0);
}

// --- PS2GraphicsMan_FreeBlendedMatrixHistory (0x3698a0). ---------------------------------------

/// `void PS2GraphicsMan_FreeBlendedMatrixHistory(PS2GraphicsMan* self)` (0x3698a0): free the
/// blended-matrix history buffer at `+0xf48` when non-null, clear `+0xf4c` and `+0xf48`.
pub fn ps2_graphics_man_free_blended_matrix_history(c: &mut Cpu, this: u32) -> R<()> {
    let buffer = rd32(c, this.wrapping_add(GM_BLENDED_HISTORY_PTR));
    if buffer == 0 {
        wr32(c, this.wrapping_add(GM_BLENDED_HISTORY_COUNT), 0);
    } else {
        ssx3_game_mem::delete::call_ea_mem_free_a(c, buffer)?;
        wr32(c, this.wrapping_add(GM_BLENDED_HISTORY_COUNT), 0);
    }
    wr32(c, this.wrapping_add(GM_BLENDED_HISTORY_PTR), 0);
    Ok(())
}

// --- TexMan_FreeTexture (0x367bc0). ------------------------------------------------------------

/// `void TexMan_FreeTexture(TexMan* self, long id)` (0x367bc0): free the texture's VRAM blocks
/// (image in the kind-9 temp heap for format 9), its owned CPU buffers, its info record (B for
/// whole-64 `id < 1500`, else NB), and reset the cached lookup words to `-1`. Returns `u64::MAX`.
pub fn tex_man_free_texture(c: &mut Cpu, this: u64, id: u64) -> R<u64> {
    let low = this as u32;
    let id_low = id as u32;
    let slot = low
        .wrapping_add(TM_TEX_SLOTS)
        .wrapping_add(id_low.wrapping_shl(2));
    let tex = rd32(c, slot);
    let slot_a = rd32(c, tex.wrapping_add(TEX_SLOT_A));
    if slot_a != 0xffff_ffff {
        let format = rd32(c, tex.wrapping_add(TEX_FORMAT));
        let heap = if format == 9 {
            low.wrapping_add(TM_TEMP_VRAM_HEAP)
        } else {
            low.wrapping_add(TM_VRAM_HEAP)
        };
        let id_a = rd32(c, tex.wrapping_add(TEX_VRAM_BLOCK_A));
        gcall(c, VRAM_HEAP_FREE_BLOCK, [heap, id_a])?;
    }
    let slot_b = rd32(c, tex.wrapping_add(TEX_SLOT_B));
    if slot_b != 0xffff_ffff {
        let id_b = rd32(c, tex.wrapping_add(TEX_VRAM_BLOCK_B));
        gcall(
            c,
            VRAM_HEAP_FREE_BLOCK,
            [low.wrapping_add(TM_VRAM_HEAP), id_b],
        )?;
    }
    let owned = rd32(c, tex.wrapping_add(TEX_OWNED));
    if owned != 0 {
        let buf_a = rd32(c, tex.wrapping_add(TEX_BUF_A));
        if buf_a != 0 {
            ssx3_game_mem::delete::call_ea_mem_free_a(c, buf_a)?;
        }
        let buf_b = rd32(c, tex.wrapping_add(TEX_BUF_B));
        if buf_b != 0 {
            ssx3_game_mem::delete::call_ea_mem_free_a(c, buf_b)?;
        }
    }
    if (id as i64) < 1500 {
        call_full(c, TEX_MAN_FREE_B_TEX_INFO, [this, id, 0, 0, 0, 0, 0, 0])?;
    } else {
        call_full(c, TEX_MAN_FREE_NB_TEX_INFO, [this, id, 0, 0, 0, 0, 0, 0])?;
    }
    wr32(c, low.wrapping_add(TM_BOUND_TEX1), 0xffff_ffff);
    wr32(c, low.wrapping_add(TM_BOUND_TEX), 0xffff_ffff);
    wr32(c, low.wrapping_add(TM_BOUND_CLUT), 0xffff_ffff);
    Ok(u64::MAX)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn ret_u64(c: &mut Cpu, v: u64) {
    c.g[V0][0] = v;
    c.pc = c.g[RA][0] as u32;
}

fn ret_whole32(c: &mut Cpu, v: u32) {
    set_ret(c, v);
    c.pc = c.g[RA][0] as u32;
}

fn a_tex_man_alloc_nb_tex_info(c: &mut Cpu) {
    adapt(c, e_tex_man_alloc_nb_tex_info)
}

fn e_tex_man_alloc_nb_tex_info(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(tex_man_alloc_nb_tex_info(c, a.w(0))?))
}

fn a_tex_man_free_nb_tex_info(c: &mut Cpu) {
    adapt(c, e_tex_man_free_nb_tex_info)
}

fn e_tex_man_free_nb_tex_info(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(tex_man_free_nb_tex_info(c, a.w(0), a.w(1))?))
}

fn a_tex_man_alloc_btex_info(c: &mut Cpu) {
    adapt(c, e_tex_man_alloc_btex_info)
}

fn e_tex_man_alloc_btex_info(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(tex_man_alloc_btex_info(c, a.w(0), a.w(1))?))
}

fn a_tex_man_free_btex_info(c: &mut Cpu) {
    adapt(c, e_tex_man_free_btex_info)
}

fn e_tex_man_free_btex_info(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(tex_man_free_btex_info(c, a.w(0), a.w(1))?))
}

fn a_tex_man_shutdown(c: &mut Cpu) {
    adapt(c, e_tex_man_shutdown)
}

fn e_tex_man_shutdown(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(tex_man_shutdown(c, a.d(0))?))
}

fn a_tex_man_end_frame_stub(c: &mut Cpu) {
    adapt(c, e_tex_man_end_frame_stub)
}

fn e_tex_man_end_frame_stub(c: &mut Cpu, _: &Args) -> Done {
    tex_man_end_frame_stub(c);
    Ok(Out::VOID)
}

fn a_tex_man_alloc_frame_buffer(c: &mut Cpu) {
    adapt(c, e_tex_man_alloc_frame_buffer)
}

fn e_tex_man_alloc_frame_buffer(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(tex_man_alloc_frame_buffer(c, a.w(0), a.d(1))?))
}

fn a_tex_man_unlock_vram(c: &mut Cpu) {
    adapt(c, e_tex_man_unlock_vram)
}

fn e_tex_man_unlock_vram(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(tex_man_unlock_vram(c, a.w(0), a.w(1))))
}

fn a_tex_man_lock_texture(c: &mut Cpu) {
    adapt(c, e_tex_man_lock_texture)
}

fn e_tex_man_lock_texture(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(tex_man_lock_texture(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
        a.d(3),
    )?))
}

fn a_tex_man_emit_path3_window(c: &mut Cpu) {
    adapt(c, e_tex_man_emit_path3_window)
}

fn e_tex_man_emit_path3_window(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(tex_man_emit_path3_window(c, a.w(1))))
}

fn a_tex_man_emit_clut_upload(c: &mut Cpu) {
    adapt(c, e_tex_man_emit_clut_upload)
}

fn e_tex_man_emit_clut_upload(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(tex_man_emit_clut_upload(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_tex_man_bind_textures(c: &mut Cpu) {
    adapt(c, e_tex_man_bind_textures)
}

fn e_tex_man_bind_textures(c: &mut Cpu, a: &Args) -> Done {
    tex_man_bind_textures(c, a.d(0), a.d(1), a.d(2), a.w(3), a.w(4), a.w(5))?;
    Ok(Out::VOID)
}

fn a_tex_man_set_tex1_filter(c: &mut Cpu) {
    adapt(c, e_tex_man_set_tex1_filter)
}

fn e_tex_man_set_tex1_filter(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(tex_man_set_tex1_filter(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
        a.w(5),
    )))
}

fn a_tex_man_set_tex_function(c: &mut Cpu) {
    adapt(c, e_tex_man_set_tex_function)
}

fn e_tex_man_set_tex_function(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(tex_man_set_tex_function(
        c,
        a.w(0),
        a.d(1),
        a.w(2),
    )))
}

fn a_graphics_man_dtor(c: &mut Cpu) {
    adapt(c, e_graphics_man_dtor)
}

fn e_graphics_man_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(graphics_man_dtor(c, a.d(0), a.d(1))?))
}

fn a_graphics_man_set_color_mask(c: &mut Cpu) {
    adapt(c, e_graphics_man_set_color_mask)
}

fn e_graphics_man_set_color_mask(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(graphics_man_set_color_mask(c, a.w(0), a.d(1))?))
}

fn a_ps2_graphics_man_set_texture_name_cache(c: &mut Cpu) {
    adapt(c, e_ps2_graphics_man_set_texture_name_cache)
}

fn e_ps2_graphics_man_set_texture_name_cache(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(ps2_graphics_man_set_texture_name_cache(
        c,
        a.d(0),
        a.w(1),
        a.d(2),
    )?))
}

fn a_ps2_graphics_man_set_shape_banks(c: &mut Cpu) {
    adapt(c, e_ps2_graphics_man_set_shape_banks)
}

fn e_ps2_graphics_man_set_shape_banks(c: &mut Cpu, a: &Args) -> Done {
    ps2_graphics_man_set_shape_banks(c, a.w(0), a.w(1), a.w(2));
    Ok(Out::VOID)
}

fn a_ps2_graphics_man_free_blended_matrix_history(c: &mut Cpu) {
    adapt(c, e_ps2_graphics_man_free_blended_matrix_history)
}

fn e_ps2_graphics_man_free_blended_matrix_history(c: &mut Cpu, a: &Args) -> Done {
    ps2_graphics_man_free_blended_matrix_history(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_tex_man_free_texture(c: &mut Cpu) {
    adapt(c, e_tex_man_free_texture)
}

fn e_tex_man_free_texture(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(tex_man_free_texture(c, a.d(0), a.d(1))?))
}

/// The replacements of this unit: (address, adapter, name).
/// TexMan_UnlockVram called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_tex_man_unlock_vram(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00367b60;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_tex_man_unlock_vram)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = tex_man_unlock_vram(c, x0, x1);
        ret_u64(c, v);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PS2GraphicsMan_SetShapeBanks called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ps2_graphics_man_set_shape_banks(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00369890;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ps2_graphics_man_set_shape_banks)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        ps2_graphics_man_set_shape_banks(c, x0, x1, x2);
        c.pc = c.g[RA][0] as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// PS2GraphicsMan_FreeBlendedMatrixHistory called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ps2_graphics_man_free_blended_matrix_history(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003698a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ps2_graphics_man_free_blended_matrix_history)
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
        let ra = c.g[RA][0];
        let r = ps2_graphics_man_free_blended_matrix_history(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// TexMan_EmitPath3Window called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_tex_man_emit_path3_window(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00368138;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_tex_man_emit_path3_window)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = tex_man_emit_path3_window(c, x1);
        ret_whole32(c, v);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0036_8660, a_tex_man_bind_textures, "TexMan_BindTextures"),
    (
        0x0036_7150,
        a_tex_man_alloc_nb_tex_info,
        "TexMan_AllocNBTexInfo",
    ),
    (
        0x0036_71c8,
        a_tex_man_free_nb_tex_info,
        "TexMan_FreeNBTexInfo",
    ),
    (
        0x0036_7260,
        a_tex_man_alloc_btex_info,
        "TexMan_AllocBTexInfo",
    ),
    (0x0036_72c0, a_tex_man_free_btex_info, "TexMan_FreeBTexInfo"),
    (0x0036_7360, a_tex_man_shutdown, "TexMan_Shutdown"),
    (0x0036_73d0, a_tex_man_end_frame_stub, "TexMan_EndFrameStub"),
    (
        0x0036_73d8,
        a_tex_man_alloc_frame_buffer,
        "TexMan_AllocFrameBuffer",
    ),
    (0x0036_7b60, a_tex_man_unlock_vram, "TexMan_UnlockVram"),
    (0x0036_7cd0, a_tex_man_lock_texture, "TexMan_LockTexture"),
    (
        0x0036_8138,
        a_tex_man_emit_path3_window,
        "TexMan_EmitPath3Window",
    ),
    (
        0x0036_84f0,
        a_tex_man_emit_clut_upload,
        "TexMan_EmitClutUpload",
    ),
    (
        0x0036_9130,
        a_tex_man_set_tex1_filter,
        "TexMan_SetTex1Filter",
    ),
    (
        0x0036_91b0,
        a_tex_man_set_tex_function,
        "TexMan_SetTexFunction",
    ),
    (0x0036_95d8, a_graphics_man_dtor, "GraphicsMan_dtor"),
    (
        0x0036_9610,
        a_graphics_man_set_color_mask,
        "GraphicsMan_SetColorMask",
    ),
    (
        0x0036_9690,
        a_ps2_graphics_man_set_texture_name_cache,
        "PS2GraphicsMan_SetTextureNameCache",
    ),
    (
        0x0036_9890,
        a_ps2_graphics_man_set_shape_banks,
        "PS2GraphicsMan_SetShapeBanks",
    ),
    (
        0x0036_98a0,
        a_ps2_graphics_man_free_blended_matrix_history,
        "PS2GraphicsMan_FreeBlendedMatrixHistory",
    ),
    (0x0036_7bc0, a_tex_man_free_texture, "TexMan_FreeTexture"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row
    /// `ps2graphicsman`).
    const GATE: u32 = DATA + 0x3ad0;
    const MAGIC: u32 = 0x5e25_003e;

    /// Private fixture block: `DATA + 0x164_0000 .. DATA + 0x168_0000`.
    const FIX: u32 = DATA + 0x164_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;
    const CFG_RET: u32 = CFG;
    const CFG_UNWIND: u32 = CFG + 8;
    const CFG_UNWIND_AT: u32 = CFG + 0xc;
    const CFG_CALL_COUNT: u32 = CFG + 0x10;
    const JOURNAL: u32 = FIX + 0x200;

    // Fixture objects.
    const MAN: u32 = FIX + 0x1000;
    const TEXA: u32 = FIX + 0x8000;
    const BLOCKS: u32 = FIX + 0x9000;
    const GM: u32 = FIX + 0x10000;
    const PACKET: u32 = FIX + 0x20000;
    const DMA_DST: u32 = FIX + 0x21000;
    const COPY_DST: u32 = FIX + 0x22000;
    const COPY_SRC: u32 = FIX + 0x23000;
    const EXTRA: u32 = FIX + 0x24000;

    const ENTRY_ALLOC_NB: u32 = 0x0036_7150;
    const ENTRY_FREE_NB: u32 = 0x0036_71c8;
    const ENTRY_ALLOC_B: u32 = 0x0036_7260;
    const ENTRY_FREE_B: u32 = 0x0036_72c0;
    const ENTRY_SHUTDOWN: u32 = 0x0036_7360;
    const ENTRY_END_FRAME: u32 = 0x0036_73d0;
    const ENTRY_ALLOC_FB: u32 = 0x0036_73d8;
    const ENTRY_UNLOCK: u32 = 0x0036_7b60;
    const ENTRY_LOCK: u32 = 0x0036_7cd0;
    const ENTRY_PATH3: u32 = 0x0036_8138;
    const ENTRY_CLUT: u32 = 0x0036_84f0;
    const ENTRY_TEX1: u32 = 0x0036_9130;
    const ENTRY_TEXFN: u32 = 0x0036_91b0;
    const ENTRY_DTOR: u32 = 0x0036_95d8;
    const ENTRY_COLORMASK: u32 = 0x0036_9610;
    const ENTRY_NAMECACHE: u32 = 0x0036_9690;
    const ENTRY_BANKS: u32 = 0x0036_9890;
    const ENTRY_BLENDED: u32 = 0x0036_98a0;
    const ENTRY_FREE_TEX: u32 = 0x0036_7bc0;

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
            _ => (r.next_u32() as u64) << 32,
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write32(GATE, 0);
        for off in (0..0x100u32).step_by(4) {
            c.bus.write32(CFG + off, 0);
        }
        let sp = c.g[SP][0] as u32;
        for off in (0..0x1000u32).step_by(4) {
            c.bus.write32(sp.wrapping_sub(0x1000) + off, 0);
        }
        r
    }

    fn zero(c: &mut Cpu, addr: u32, words: u32) {
        for i in 0..words {
            c.bus.write32(addr + 4 * i, 0);
        }
    }

    // --- Gated fakes. --------------------------------------------------------------------------

    const V0_CONST_FREE: u64 = 0x2468_ace0_1357_9bdf;
    const V0_CONST_DELETE: u64 = 0x1357_9bdf_2468_ace0;

    fn fake_mem_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = c.bus.read64(CFG_RET);
        if c.bus.read32(CFG_UNWIND) != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_operator_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = V0_CONST_DELETE;
        if c.bus.read32(CFG_UNWIND) != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn bump_and_maybe_unwind(c: &mut Cpu) {
        let count = c.bus.read32(CFG_CALL_COUNT).wrapping_add(1);
        c.bus.write32(CFG_CALL_COUNT, count);
        if c.bus.read32(CFG_UNWIND) != 0 || c.bus.read32(CFG_UNWIND_AT) == count {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_mem_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = V0_CONST_FREE;
        bump_and_maybe_unwind(c);
    }

    fn fake_destroy_nb(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = V0_CONST_DELETE;
        bump_and_maybe_unwind(c);
    }

    fn fake_destroy_b(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = V0_CONST_DELETE;
        bump_and_maybe_unwind(c);
    }

    fn fake_vram_free_unlocked(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = V0_CONST_DELETE;
        bump_and_maybe_unwind(c);
    }

    fn fake_vram_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        for (i, r) in [A0, A1, A2, A3, T0, T1].into_iter().enumerate() {
            c.bus.write64(JOURNAL + 8 * i as u32, c.g[r][0]);
        }
        c.g[V0][0] = c.bus.read64(CFG_RET);
        if c.bus.read32(CFG_UNWIND) != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_vram_free_block(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = V0_CONST_FREE;
        bump_and_maybe_unwind(c);
    }

    fn fake_free_btex(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = V0_CONST_FREE;
        bump_and_maybe_unwind(c);
    }

    fn fake_free_nbtex(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = V0_CONST_FREE;
        bump_and_maybe_unwind(c);
    }

    fn fake_load_texture(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let regs = [A0, A1, A2, A3, T0, T1, T2, T3];
        for (i, r) in regs.into_iter().enumerate() {
            c.bus.write64(JOURNAL + 8 * i as u32, c.g[r][0]);
        }
        let sp = c.g[SP][0] as u32;
        for i in 0..4u32 {
            let v = c.bus.read32(sp + 8 * i);
            c.bus.write32(JOURNAL + 0x40 + 4 * i, v);
        }
        c.g[V0][0] = c.bus.read64(CFG_RET);
        if c.bus.read32(CFG_UNWIND) != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0031_7d70, fake_mem_alloc);
            hook(0x0031_7e50, fake_operator_delete);
            hook(0x0031_7e98, fake_mem_free);
            hook(0x0036_7230, fake_destroy_nb);
            hook(0x0036_7310, fake_destroy_b);
            hook(0x0036_6548, fake_vram_free_unlocked);
            hook(0x0036_6ce0, fake_vram_alloc);
            hook(0x0036_63d8, fake_vram_free_block);
            hook(0x0036_72c0, fake_free_btex);
            hook(0x0036_71c8, fake_free_nbtex);
            hook(0x0036_7440, fake_load_texture);
        });
    }

    macro_rules! pair {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    // --- TexMan_AllocNBTexInfo. ----------------------------------------------------------------
    // Branches: free-list slot ids 0, 2, 3 and the `-1` alias whose slot is the count word
    // (`this+4`); free-head count/update order; allocator unwind (returns the callee's whole v0);
    // high garbage in this/a1 and high halves of the allocator result.

    pair!(new_alloc_nb, a_tex_man_alloc_nb_tex_info);

    #[test]
    fn tex_man_alloc_nb_tex_info_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            new_alloc_nb,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_ALLOC_NB);
                c.bus.write32(GATE, MAGIC);
                fill(c, &mut r, MAN, 0x2000 / 4);
                let (free_head, next) = match seed % 4 {
                    0 => {
                        let fh = MAN + 8;
                        put32(c, fh, r.next_u32());
                        (fh, 0)
                    }
                    1 => {
                        let fh = MAN + 16;
                        put32(c, fh, r.next_u32());
                        (fh, 0)
                    }
                    2 => {
                        let fh = MAN + 4;
                        let n = r.next_u32();
                        put32(c, fh, n);
                        (fh, n)
                    }
                    _ => {
                        let fh = MAN + 20;
                        put32(c, fh, r.next_u32());
                        (fh, 0)
                    }
                };
                put32(c, MAN + TM_NB_FREE_HEAD, free_head);
                let _ = next;
                put64(c, CFG_RET, full64(&mut r));
                put32(c, CFG_UNWIND, (seed % 11 == 0) as u32);
                c.g[A0][0] = high_bits(&mut r, seed) | MAN as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- TexMan_FreeNBTexInfo. -----------------------------------------------------------------
    // Branches: ids 0, 1, 2 and the `-1` alias slot=this+4 (free list becomes count) and `-2`
    // alias slot=this; delete unwind (no list/count writes); free-head and count write order.

    pair!(new_free_nb, a_tex_man_free_nb_tex_info);

    #[test]
    fn tex_man_free_nb_tex_info_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            new_free_nb,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_FREE_NB);
                c.bus.write32(GATE, MAGIC);
                fill(c, &mut r, MAN, 0x2000 / 4);
                let id = match seed % 5 {
                    0 => 0u32,
                    1 => 1,
                    2 => 2,
                    3 => 0xffff_ffff,
                    _ => 0xffff_fffe,
                };
                let slot = MAN.wrapping_add(8).wrapping_add(id.wrapping_shl(2));
                put32(c, slot, r.next_u32());
                put32(c, MAN + TM_NB_FREE_HEAD, r.next_u32());
                put32(c, CFG_UNWIND, (seed % 9 == 8) as u32);
                c.g[A0][0] = high_bits(&mut r, seed) | MAN as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- TexMan_AllocBTexInfo. -----------------------------------------------------------------
    // Branches: slot ids 0, 1, 3 and the `-2` alias slot=this (call result overwrites the BTex
    // count before it is read); allocator unwind; high halves of allocator result and args.

    pair!(new_alloc_b, a_tex_man_alloc_btex_info);

    #[test]
    fn tex_man_alloc_btex_info_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            new_alloc_b,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_ALLOC_B);
                c.bus.write32(GATE, MAGIC);
                fill(c, &mut r, MAN, 0x200 / 4);
                put64(c, CFG_RET, full64(&mut r));
                put32(c, CFG_UNWIND, (seed % 10 == 0) as u32);
                c.g[A0][0] = high_bits(&mut r, seed) | MAN as u64;
                let id = match seed % 4 {
                    0 => 0u32,
                    1 => 1,
                    2 => 3,
                    _ => 0xffff_fffe,
                };
                c.g[A1][0] = high_bits(&mut r, seed / 2) | id as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- TexMan_FreeBTexInfo. ------------------------------------------------------------------
    // Branches: ids 0, 2 and `-2` alias slot=this (clears count before reading it); delete
    // unwind; high garbage in this/id.

    pair!(new_free_b, a_tex_man_free_btex_info);

    #[test]
    fn tex_man_free_btex_info_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            new_free_b,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_FREE_B);
                c.bus.write32(GATE, MAGIC);
                fill(c, &mut r, MAN, 0x200 / 4);
                let id = match seed % 4 {
                    0 => 0u32,
                    1 => 1,
                    2 => 2,
                    _ => 0xffff_fffe,
                };
                let slot = MAN.wrapping_add(8).wrapping_add(id.wrapping_shl(2));
                put32(c, slot, r.next_u32());
                put32(c, CFG_UNWIND, (seed % 9 == 8) as u32);
                c.g[A0][0] = high_bits(&mut r, seed) | MAN as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | id as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- TexMan_Shutdown. ----------------------------------------------------------------------
    // Branches: all four callees and unwind at each call index 1..4; whole incoming `this` on the
    // first two calls and sign-extended `this+offset` on the two heap calls; three reset words.

    pair!(new_shutdown, a_tex_man_shutdown);

    #[test]
    fn tex_man_shutdown_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            new_shutdown,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_SHUTDOWN);
                c.bus.write32(GATE, MAGIC);
                fill(c, &mut r, MAN, 0x2000 / 4);
                put32(c, CFG_UNWIND_AT, (seed % 6) as u32);
                c.g[A0][0] = high_bits(&mut r, seed) | MAN as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- TexMan_EndFrameStub. ------------------------------------------------------------------
    // Leaf: returns with `v0` untouched (the old body's live `v0` is the incoming register).

    pair!(new_end_frame, a_tex_man_end_frame_stub);

    #[test]
    fn tex_man_end_frame_stub_boundary() {
        fakes::boundary_mapped(
            new_end_frame,
            8,
            &|c, seed| {
                let _ = prepare(c, seed, ENTRY_END_FRAME);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- TexMan_AllocFrameBuffer. --------------------------------------------------------------
    // Branches: indices 0..3, -1 and -2 (negative block offsets wrap within the seeded block
    // table); all six allocator arguments journaled; allocator unwind returns the whole v0;
    // high garbage in size and this.

    pair!(new_alloc_fb, a_tex_man_alloc_frame_buffer);

    #[test]
    fn tex_man_alloc_frame_buffer_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            new_alloc_fb,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_ALLOC_FB);
                c.bus.write32(GATE, MAGIC);
                fill(c, &mut r, MAN, 0x100 / 4);
                put32(c, MAN + TM_VRAM_BLOCKS_PTR, BLOCKS + 0x100);
                fill(c, &mut r, BLOCKS, 0x200 / 4);
                let idx = match seed % 6 {
                    0 => 0u32,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 0xffff_ffff,
                    _ => 0xffff_fffe,
                };
                put64(c, CFG_RET, sx(idx) | high_bits(&mut r, seed));
                put32(c, CFG_UNWIND, (seed % 10 == 0) as u32);
                c.g[A0][0] = high_bits(&mut r, seed) | MAN as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- TexMan_UnlockVram. --------------------------------------------------------------------
    // Branches: image slot `-1` (returns u64::MAX) vs present; kind 9 (temp heap blocks table)
    // vs other (main heap); block flags with and without the high sign bit (whole-64 mask).
    // Indices 0..3 and seed block ids 0..3 cover aligned records.

    pair!(new_unlock, a_tex_man_unlock_vram);

    #[test]
    fn tex_man_unlock_vram_boundary() {
        fakes::boundary_mapped(
            new_unlock,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_UNLOCK);
                let idx = (seed % 4) as u32;
                zero(c, MAN + 8, 8);
                put32(c, MAN + 8 + 4 * idx, TEXA);
                put32(c, MAN + TM_VRAM_BLOCKS_PTR, BLOCKS);
                put32(c, MAN + TM_TEMP_VRAM_BLOCKS_PTR, BLOCKS + 0x100);
                fill(c, &mut r, BLOCKS, 0x200 / 4);
                fill(c, &mut r, TEXA, 0x100 / 4);
                let has_slot = seed % 3 != 0;
                put32(
                    c,
                    TEXA + TEX_SLOT_A,
                    if has_slot { r.next_u32() } else { 0xffff_ffff },
                );
                let format = if seed % 2 == 0 {
                    9
                } else {
                    1 + (seed % 12) as u32
                };
                put32(c, TEXA + TEX_FORMAT, format);
                let id = (seed / 2) as u32 % 4;
                put32(c, TEXA + TEX_VRAM_BLOCK_A, id);
                c.g[A0][0] = high_bits(&mut r, seed) | MAN as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | idx as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- TexMan_LockTexture. -------------------------------------------------------------------
    // Branches: straight-line; all eight register lanes (a0 whole, a1=0, a2=name, a3=a1,
    // t0=a2, t1=0, t2=a3, t3=0) and all four outgoing stack words journaled; whole 64-bit
    // return; fake unwind at the call.

    pair!(new_lock, a_tex_man_lock_texture);

    #[test]
    fn tex_man_lock_texture_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            new_lock,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_LOCK);
                c.bus.write32(GATE, MAGIC);
                put64(c, CFG_RET, full64(&mut r));
                put32(c, CFG_UNWIND, (seed % 11 == 0) as u32);
                c.g[A0][0] = high_bits(&mut r, seed) | MAN as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.g[T0][0] = full64(&mut r);
                c.g[T1][0] = full64(&mut r);
                c.g[T2][0] = full64(&mut r);
                c.g[T3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- TexMan_EmitPath3Window. ---------------------------------------------------------------
    // Branches: straight-line packet writes; normal cursor cell and alias cursor cells at
    // `DST+8` (the zero store overwrites the cell, so the cursor reload reads 0); high garbage in
    // unused `man`; sign-extended new cursor return.

    pair!(new_path3, a_tex_man_emit_path3_window);

    #[test]
    fn tex_man_emit_path3_window_boundary() {
        fakes::boundary_mapped(
            new_path3,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_PATH3);
                fill(c, &mut r, PACKET, 0x100 / 4);
                let cursor = if seed % 3 == 0 { PACKET + 8 } else { EXTRA };
                if seed % 3 == 0 {
                    put32(c, PACKET + 8, PACKET);
                } else {
                    put32(c, EXTRA, PACKET);
                }
                put32(c, cursor, PACKET);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = high_bits(&mut r, seed) | cursor as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- TexMan_EmitClutUpload. -----------------------------------------------------------------
    // Branches: PSM 0xB/0xC (8x2, qwc 0x10) vs other (16x16, qwc 0x40); normal dma/gif cells;
    // dma and gif on the same cell; gif cell inside the packet; dma cell inside the packet; packet
    // overlapping the TexInfo (dbp read before the +0x20 store, addr read after the +0x68 store).
    // The real EmitPath3Window writes the path3 tag at *dma and advances the stack cell.

    pair!(new_clut, a_tex_man_emit_clut_upload);

    #[test]
    fn tex_man_emit_clut_upload_boundary() {
        fakes::boundary_mapped(
            new_clut,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_CLUT);
                zero(c, MAN, 0x20 / 4);
                fill(c, &mut r, TEXA, 0x200 / 4);
                fill(c, &mut r, PACKET, 0x200 / 4);
                fill(c, &mut r, DMA_DST, 0x40 / 4);
                let idx = (seed % 4) as u32;
                put32(c, MAN + 8 + 4 * idx, TEXA);
                let psm = match seed % 4 {
                    0 => 0xbu32,
                    1 => 0xcu32,
                    _ => r.next_u32(),
                };
                put32(c, TEXA + UP_TEX_PSM, psm);
                let dma_cell = if seed % 5 == 1 { PACKET + 8 } else { EXTRA };
                let gif_cell = if seed % 5 == 2 {
                    PACKET + 8
                } else if seed % 5 == 3 {
                    EXTRA
                } else {
                    EXTRA + 4
                };
                let p = if seed % 5 == 4 { TEXA } else { PACKET };
                put32(c, dma_cell, DMA_DST);
                put32(c, gif_cell, p);
                c.g[A0][0] = high_bits(&mut r, seed) | MAN as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | idx as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | dma_cell as u64;
                c.g[A3][0] = high_bits(&mut r, seed / 4) | gif_cell as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- TexMan_SetTex1Filter. -----------------------------------------------------------------
    // Branches: none; index 0..3, all mask fields with high bits ignored, TEX1 word with every
    // mask field set, high garbage in this/a2/a3/t0/t1; returns the new whole TEX1 word.

    pair!(new_tex1, a_tex_man_set_tex1_filter);

    #[test]
    fn tex_man_set_tex1_filter_boundary() {
        fakes::boundary_mapped(
            new_tex1,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_TEX1);
                zero(c, MAN + 8, 8);
                fill(c, &mut r, TEXA, 0x100 / 4);
                let idx = (seed % 4) as u32;
                put32(c, MAN + 8 + 4 * idx, TEXA);
                c.g[A0][0] = high_bits(&mut r, seed) | MAN as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | idx as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.g[T0][0] = full64(&mut r);
                c.g[T1][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- TexMan_SetTexFunction. -----------------------------------------------------------------
    // Branches: whole-64 index exactly -1 (early return 0xffff_ffff_ffff_fffc); index with low
    // word -1 but noncanonical high half (normal path reads slot at this+4); ordinary ids 0..3;
    // mode 0..3 with high bits; full 64-bit TEX0 return.

    pair!(new_texfn, a_tex_man_set_tex_function);

    #[test]
    fn tex_man_set_tex_function_boundary() {
        fakes::boundary_mapped(
            new_texfn,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_TEXFN);
                zero(c, MAN - 0x10, 0x40 / 4);
                fill(c, &mut r, TEXA, 0x100 / 4);
                let idx_low = (seed % 4) as u32;
                let index = match seed % 5 {
                    0 => u64::MAX,
                    1 => 0x0000_0001_ffff_ffffu64,
                    2 => 0xdead_beef_0000_0000u64 | idx_low as u64,
                    3 => 0xffff_ffff_0000_0000u64 | idx_low as u64,
                    _ => idx_low as u64,
                };
                let slot = MAN
                    .wrapping_add(8)
                    .wrapping_add((index as u32).wrapping_shl(2));
                put32(c, slot, TEXA);
                let mode = ((seed / 3) as u32) | ((seed % 2) as u32);
                c.g[A0][0] = high_bits(&mut r, seed) | MAN as u64;
                c.g[A1][0] = index;
                c.g[A2][0] = mode as u64 | high_bits(&mut r, seed / 2);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GraphicsMan_dtor. ----------------------------------------------------------------------
    // Branches: low delete-flag bit clear (returns 0x0049_3950) and set (operator delete with the
    // whole incoming this, returning its whole v0, including unwind); vtable store then singleton
    // clear order.

    pair!(new_dtor, a_graphics_man_dtor);

    #[test]
    fn graphics_man_dtor_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            new_dtor,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_DTOR);
                c.bus.write32(GATE, MAGIC);
                fill(c, &mut r, GM, 0x1200 / 4);
                put32(c, GAME_GP + GP_GRAPHICS_MAN, r.next_u32());
                put32(c, CFG_UNWIND, (seed % 11 == 0) as u32);
                c.g[GP][0] = GAME_GP as u64;
                c.g[A0][0] = high_bits(&mut r, seed) | GM as u64;
                let flags = match seed % 4 {
                    0 => 0u64,
                    1 => 1u64,
                    2 => 2u64,
                    _ => full64(&mut r),
                };
                c.g[A1][0] = flags;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GraphicsMan_SetColorMask. --------------------------------------------------------------
    // Branches: vtable slot delta 0, positive and negative (sign-extended into `this+delta`);
    // mask source separate, aliased to the colorMask destination and aliased to the halfword
    // destination; mask pointer whole 64-bit lane forwarded to the virtual target; call unwind
    // not reachable with the miss fake (no unwind in deterministic mode).

    pair!(new_colormask, a_graphics_man_set_color_mask);

    #[test]
    fn graphics_man_set_color_mask_boundary() {
        fakes::boundary_mapped(
            new_colormask,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_COLORMASK);
                fill(c, &mut r, GM, 0x1200 / 4);
                fill(c, &mut r, EXTRA, 0x40 / 4);
                let vt = EXTRA + 0x20;
                fill(c, &mut r, vt, 0x200 / 4);
                let delta: i16 = match seed % 4 {
                    0 => 0,
                    1 => -8,
                    2 => 8,
                    _ => -0x40,
                };
                c.bus.write16(vt + GM_COLOR_MASK_VSLOT, delta as u16);
                put32(c, vt + GM_COLOR_MASK_VSLOT + 4, fakes::FAKE);
                put32(c, GM + GM_VTABLE, vt);
                let mask = match seed % 3 {
                    0 => GM + GM_COLOR_MASK,
                    1 => GM + GM_COLOR_MASK_HALF,
                    _ => EXTRA,
                };
                c.g[A0][0] = high_bits(&mut r, seed) | GM as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | mask as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_SetTextureNameCache. ---------------------------------------------------
    // Branches: count 0, 1..4 (real EA_MemCopy copy), negative (no copy) and 0x40000000
    // (count*12 wraps to 0); source separate and equal to the destination; high whole `this`
    // returned in v0.

    pair!(new_namecache, a_ps2_graphics_man_set_texture_name_cache);

    #[test]
    fn ps2_graphics_man_set_texture_name_cache_boundary() {
        fakes::boundary_mapped(
            new_namecache,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_NAMECACHE);
                fill(c, &mut r, GM, 0x1200 / 4);
                fill(c, &mut r, COPY_DST + 0x200, 0x100 / 4);
                fill(c, &mut r, COPY_SRC, 0x100 / 4);
                let count = match seed % 6 {
                    0 => 0u32,
                    1 => 1,
                    2 => 2,
                    3 => 4,
                    4 => 0xffff_ffff,
                    _ => 0x4000_0000,
                };
                let src = if seed % 5 == 0 {
                    GM + TM_TEXTURE_NAME_ARRAY
                } else {
                    COPY_SRC
                };
                c.g[A0][0] = high_bits(&mut r, seed) | GM as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | count as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | src as u64;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_SetShapeBanks. ----------------------------------------------------------
    // Branches: none; stores b at +0x27c, a at +0x278 and 0 at +0xe80; `v0` untouched.

    pair!(new_banks, a_ps2_graphics_man_set_shape_banks);

    #[test]
    fn ps2_graphics_man_set_shape_banks_boundary() {
        fakes::boundary_mapped(
            new_banks,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_BANKS);
                fill(c, &mut r, GM, 0x1000 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | GM as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_FreeBlendedMatrixHistory. -----------------------------------------------
    // Branches: buffer null (no call) vs non-null (cMemMan_free with the sign-extended pointer);
    // callee unwind (no clears after the call); callee whole v0 on the call path vs incoming v0
    // on the null path; writes +0xf4c then +0xf48.

    pair!(new_blended, a_ps2_graphics_man_free_blended_matrix_history);

    #[test]
    fn ps2_graphics_man_free_blended_matrix_history_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            new_blended,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_BLENDED);
                c.bus.write32(GATE, MAGIC);
                fill(c, &mut r, GM, 0x1000 / 4);
                let buffer = if seed % 3 == 0 {
                    0u32
                } else {
                    r.next_u32() | 0x8000_0000
                };
                put32(c, GM + GM_BLENDED_HISTORY_PTR, buffer);
                put32(c, CFG_UNWIND, (seed % 7 == 0) as u32);
                c.g[A0][0] = high_bits(&mut r, seed) | GM as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- TexMan_FreeTexture. -------------------------------------------------------------------
    // Branches: image slot present/absent; format 9 (temp heap) vs other (main heap); CLUT slot
    // present/absent; owned with each bufA/bufB zero/nonzero combination; whole-64 id < 1500 (B)
    // vs >= 1500 and negative (NB/B boundaries 1499/1500, high-half ids, `-1` alias slot=this+4);
    // unwind at each of the first calls via the shared call counter; cached lookup reset words.

    pair!(new_free_tex, a_tex_man_free_texture);

    #[test]
    fn tex_man_free_texture_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            new_free_tex,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_FREE_TEX);
                c.bus.write32(GATE, MAGIC);
                fill(c, &mut r, MAN, 0x4000 / 4);
                fill(c, &mut r, TEXA, 0x100 / 4);
                let low_choice = (seed % 4) as u32;
                let (id_low, id_whole) = match seed % 9 {
                    0 => (low_choice, low_choice as u64),
                    1 => (low_choice, 0x0000_0001_0000_0000u64 | low_choice as u64),
                    2 => (0xffff_ffff, u64::MAX),
                    3 => (low_choice, 0xffff_ffff_0000_0000u64 | low_choice as u64),
                    4 => (1499, 1499u64),
                    5 => (1500, 1500u64),
                    6 => (low_choice, 0x7fff_ffff_0000_0000u64 | low_choice as u64),
                    7 => (low_choice, 0xdead_beef_0000_0000u64 | low_choice as u64),
                    _ => (low_choice, 0x0000_0000_0000_0000u64 | low_choice as u64),
                };
                let slot = MAN.wrapping_add(8).wrapping_add(id_low.wrapping_shl(2));
                put32(c, slot, TEXA);
                let has_a = seed % 3 != 0;
                put32(
                    c,
                    TEXA + TEX_SLOT_A,
                    if has_a { r.next_u32() } else { 0xffff_ffff },
                );
                let kind_class = (seed / 3) % 3;
                let format = match kind_class {
                    0 => 9u32,
                    1 => 0xbu32,
                    _ => r.next_u32(),
                };
                put32(c, TEXA + TEX_FORMAT, format);
                put32(c, TEXA + TEX_VRAM_BLOCK_A, (seed % 7) as u32);
                let has_b = seed % 4 != 0;
                put32(
                    c,
                    TEXA + TEX_SLOT_B,
                    if has_b { r.next_u32() } else { 0xffff_ffff },
                );
                put32(c, TEXA + TEX_VRAM_BLOCK_B, (seed % 5) as u32);
                let owned = (seed % 2) as u32;
                put32(c, TEXA + TEX_OWNED, owned);
                put32(
                    c,
                    TEXA + TEX_BUF_A,
                    if (seed / 2) % 2 == 0 { 0 } else { r.next_u32() },
                );
                put32(
                    c,
                    TEXA + TEX_BUF_B,
                    if (seed / 4) % 2 == 0 { 0 } else { r.next_u32() },
                );
                put32(
                    c,
                    CFG_UNWIND_AT,
                    if seed % 8 == 7 {
                        1 + (seed % 7) as u32
                    } else {
                        0
                    },
                );
                c.g[A0][0] = high_bits(&mut r, seed) | MAN as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | id_whole;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- TexMan_BindTextures. -----------------------------------------------------------------
    // The allocation, stream-block and upload callees are gated fakes that log their arguments;
    // the three packet emitters journal the cursor and GIF cells they are lent and write hashed
    // values back, so the cell pointers and contents are compared. Branches: both indices
    // negative (nothing); one negative (either side); both set; the texture format 9 (temp heap,
    // shift 2) or not; address unset/set; clut absent/present with the clut address unset/set; the
    // clut size by format (below, at and above 0xb..0xc); the GIF block begun once and reused; the
    // end-of-block store; the empty-packet filler when nothing was sent; both TEX0 binds.

    /// Its own gate word value: the bind fakes share their override slots (`VRAM_HEAP_ALLOC`)
    /// with the other fakes of this module, which a test running at the same time arms with
    /// `MAGIC`; each fake answers only its own test and falls back to the previous one otherwise.
    const BT_MAGIC: u32 = MAGIC ^ 0x00b7_0001;

    const BT_THIS: u32 = FIX + 0x2_8000;
    const BT_TEX: u32 = FIX + 0x2_f000;
    const BT_NODES: u32 = FIX + 0x2_f400;
    const BT_NODES2: u32 = FIX + 0x2_f800;
    const BT_PP: u32 = FIX + 0x2_f900;
    const BT_GIF_OUT: u32 = FIX + 0x2_f910;
    const BT_PKT: u32 = FIX + 0x2_fa00;
    const BT_SLOT_N: u32 = FIX + 0x2_f920;
    const BT_JOURNAL_N: u32 = FIX + 0x2_f930;
    const BT_JOURNAL: u32 = FIX + 0x2_f940;

    fn bt_fake(c: &mut Cpu, target: u32, cells: Option<(usize, Option<usize>)>) {
        let ra = c.g[RA][0] as u32;
        let seen = cells.map(|(cur, gif)| {
            let cur_p = c.g[cur][0] as u32;
            let gif_p = gif.map(|g| c.g[g][0] as u32);
            let cur_v = c.bus.read32(cur_p);
            let gif_v = gif_p.map(|p| c.bus.read32(p)).unwrap_or(0);
            (cur_p, gif_p, cur_v, gif_v)
        });
        fakes::fake(c, target, ra);
        match target {
            0x0036_6ce0 => c.g[V0][0] = c.bus.read32(BT_SLOT_N) as u64,
            0x0038_f460 => c.g[V0][0] = (BT_PKT + 0x40) as u64,
            0x0038_f668 => c.g[V0][0] = 0x1234_5678,
            _ => {}
        }
        if let Some((cur_p, gif_p, cur_v, gif_v)) = seen {
            let n = c.bus.read32(BT_JOURNAL_N);
            c.bus.write32(BT_JOURNAL + 8 * n, cur_v);
            c.bus.write32(BT_JOURNAL + 8 * n + 4, gif_v);
            c.bus.write32(BT_JOURNAL_N, n + 1);
            c.bus.write32(cur_p, BT_PKT + 0x100 + 0x10 * (n % 7));
            if let Some(p) = gif_p {
                c.bus.write32(p, (BT_PKT + 0x80) | (n << 4) | 1);
            }
        }
    }

    macro_rules! bt_fakes {
        ($($name:ident $slot:ident $gen:ident $target:expr, $cells:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != BT_MAGIC {
                        return fall_back(c);
                    }
                    bt_fake(c, $target, $cells);
                }
            )*
            fn install_bt_fakes() {
                $(
                    hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::s12::$slot)), $name);
                )*
            }
        };
    }

    bt_fakes! {
        bt_alloc OVERRIDE_00366CE0 f_00366ce0__generated 0x0036_6ce0, None;
        bt_begin OVERRIDE_0038F460 f_0038f460__generated 0x0038_f460, None;
        bt_end OVERRIDE_0038F668 f_0038f668__generated 0x0038_f668, None;
        bt_image OVERRIDE_00368170 f_00368170__generated 0x0036_8170, Some((A2, Some(A3)));
        bt_clut OVERRIDE_003684F0 f_003684f0__generated 0x0036_84f0, Some((A2, Some(A3)));
        bt_tex0 OVERRIDE_00368970 f_00368970__generated 0x0036_8970, Some((A3, None));
    }

    fn new_bind_textures(c: &mut Cpu) {
        a_tex_man_bind_textures(c);
    }

    #[test]
    fn tex_man_bind_textures_boundary() {
        install_bt_fakes();
        fakes::boundary(new_bind_textures, 256, &|c, seed| {
            let mut r = prepare(c, seed, 0x0036_8660);
            c.bus.write32(GATE, BT_MAGIC);
            fill(c, &mut r, BT_THIS, 0x6400 / 4);
            fill(c, &mut r, BT_NODES, 0x100 / 4);
            fill(c, &mut r, BT_NODES2, 0x100 / 4);
            fill(c, &mut r, BT_PKT, 0x400 / 4);
            put32(c, BT_THIS + 0x3f50, BT_NODES);
            put32(c, BT_THIS + 0x6340, BT_NODES2);
            put32(c, GAME_GP + 0x1384, r.next_u32());
            put32(c, BT_PP, BT_PKT);
            put32(c, BT_GIF_OUT, r.next_u32());
            put32(c, BT_SLOT_N, seed % 4);
            put32(c, BT_JOURNAL_N, 0);
            for i in 0..3u32 {
                let t = BT_TEX + 0x80 * i;
                fill(c, &mut r, t, 0x40 / 4);
                put32(c, BT_THIS + 8 + 4 * i, t);
                let psm = [9u32, 0, 0xb, 0xc, 0xd, 0x13][((seed / (3 + i)) % 6) as usize];
                put32(c, t + 0x0c, psm);
                let mut neg = |bit: u32| {
                    if (seed >> (i + bit)) & 1 == 0 {
                        0x8000_0000 | r.next_u32()
                    } else {
                        r.next_u32() & 0x7fff_ffff
                    }
                };
                put32(c, t + 0x28, neg(0));
                put32(
                    c,
                    t + 0x20,
                    if (seed >> (i + 3)) & 1 == 0 {
                        0
                    } else {
                        0x1000 + i
                    },
                );
                put32(c, t + 0x2c, neg(5));
            }
            let idx = |sel: u32, r: &mut Rng| -> u64 {
                match sel % 5 {
                    0 => u64::MAX,
                    1 => 0xffff_ffff_0000_0000 | 0xffff_fffe,
                    2 => 0,
                    3 => 1,
                    _ => 2 | (r.next_u32() as u64 & 0x1) << 40,
                }
            };
            c.g[A0][0] = high_bits(&mut r, seed) | BT_THIS as u64;
            c.g[A1][0] = idx(seed / 7, &mut r);
            c.g[A2][0] = idx(seed / 11, &mut r);
            c.g[A3][0] = full64(&mut r);
            c.g[T0][0] = high_bits(&mut r, seed / 2) | BT_PP as u64;
            c.g[T1][0] = high_bits(&mut r, seed / 3) | BT_GIF_OUT as u64;
        });
    }
}
