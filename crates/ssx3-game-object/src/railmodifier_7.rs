//! `railmodifier_7` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-railmodifier-7`): the deferred-draw base-state builder, the VRAM heap
//! initialiser, the interrupt-counter clear, the texture-manager memory-type setter and the
//! temporary-texture mip re-arranger.
//!
//! State stays in guest RAM at the game's layout, reached through the named offsets below:
//! `DeferMan`'s state count/array and base states, the `RenderState` words at the graphics
//! manager's current-state pointer (`gp+0x2a90` -> `+0xe84`), `VramHeap`'s link array and sorted
//! list heads, the interrupt table's three counter pairs, and the texture record. Calls into
//! code that is still register-level stay `call_full` calls by address with whole 64-bit argument
//! lanes (same-unit calls included) so the call logs match the generated bodies'.
//!
//! Floats: these bodies do no floating-point arithmetic. The state copy is a 20-byte copy, read
//! completely before writing as the old `ldl`/`ldr`/`lw` sequence did.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, event
//! back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures never
//! make an event due), stale argument registers for callees that ignore them, and the scratch
//! registers left by the old bodies. The returned values carry the word the old epilogue left in
//! `v0` (`1` for `VramHeap_Init`, `0xffff_ffff` for `IntcTable_ClearSlots`, `10` for
//! `TexMan_CopyToTempTex`, and the final state count for `DeferMan_Init`); `TexMan_SetAllocFlags`
//! leaves `v0` untouched. Kernel services: none.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `DeferMan_ResetFrame(DeferMan*)` (0x362cc8).
const DEFER_MAN_RESET_FRAME: u32 = 0x0036_2cc8;
/// `VramHeap_LinkFreeBlock(VramHeap*, int)` (0x3660a8).
const VRAM_HEAP_LINK_FREE_BLOCK: u32 = 0x0036_60a8;
/// `operator new[](size, tag, flags, d)` (0x317e30).
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
/// `EA_MemCopy(dst, src, bytes)` (0x3e6574).
const EA_MEM_COPY: u32 = 0x003e_6574;
/// `TexMan_SwizzleT8(self, w, h, buf, src)` (0x390198).
const TEX_MAN_SWIZZLE_T8: u32 = 0x0039_0198;
/// `EA_MemFree(buf)` (0x317e98).
const EA_MEM_FREE: u32 = 0x0031_7e98;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `DeferMan` fields (`render.md`).
const DEFER_NUM_STATES: u32 = 0x5_1480;
const DEFER_STATES: u32 = 0x5_1484;
const DEFER_STATE_STRIDE: u32 = 0x18;
const DEFER_NUM_BASE_STATES: u32 = 0x5_7484;
const DEFER_BASE_STATES: u32 = 0x5_7488;
const RENDER_STATE_BYTES: u32 = 0x14;
const DEFAULT_RENDER_STATE: u32 = 0x0050_1420;

/// Graphics-manager singleton (`gp+0x2a90`) and its current render state (`+0xe84`).
const GP_GFX_MAN: u32 = 0x2a90;
const GFX_CUR_STATE: u32 = 0xe84;

/// `RenderState` words and the masks the base-state presets patch.
const STATE_W0: u32 = 0x00;
const STATE_W1: u32 = 0x04;
const STATE_W2: u32 = 0x08;
const W0_CLAMP_MASK: u32 = 0x30;
const W0_MATERIAL_MASK: u32 = 0x3c0;
const W1_SORT_MODE_MASK: u32 = 0x3;
const W1_BLEND2_MASK: u32 = 0x7c;
const W1_BLEND1_MASK: u32 = 0xf80;
const W1_AREF_MASK: u32 = 0x000f_f000;
const W1_ATST_MASK: u32 = 0x0030_0000;
const W1_ZTST_MASK: u32 = 0x0180_0000;
const W2_SORT_VALUE_MASK: u32 = 0x1fff_fc00;

const W0_CLAMP_3: u32 = 3 << 4;
const W0_MATERIAL_3: u32 = 3 << 6;
const BLEND2_1: u32 = 1 << 2;
const BLEND1_0X11: u32 = 0x11 << 7;
const BLEND2_5: u32 = 5 << 2;
const BLEND1_2: u32 = 2 << 7;
const BLEND1_3: u32 = 3 << 7;
const AREF_0X14: u32 = 0x14 << 12;
const AREF_0X5C: u32 = 0x5c << 12;
const ATST_3: u32 = 3 << 20;
const ZTST_1: u32 = 1 << 23;

/// `VramHeap` fields and its `0x1c`-byte link/slot layout.
const HEAP_LINKS: u32 = 0x1ff0;
const HEAP_SIZE: u32 = 0x1ff4;
const HEAP_SLOTS_A: u32 = 0x1ff8;
const HEAP_SLOTS_B: u32 = 0x21d4;
const HEAP_SLOT_COUNT: u32 = 17;
const SLOT_STRIDE: u32 = 0x1c;
const SLOT_SPREV: u32 = 0x14;
const SLOT_SNEXT: u32 = 0x18;
const LINK_STRIDE: u32 = 0x1c;
const LINK_FLAGS: u32 = 0x00;
const LINK_SIZE: u32 = 0x04;
const LINK_OWNER: u32 = 0x08;
const LINK_PREV: u32 = 0x0c;
const LINK_NEXT: u32 = 0x10;
const HEAP_ADDR_HEAD_PREV: u32 = 0x23bc;
const HEAP_ADDR_HEAD: u32 = 0x23c0;
const HEAP_ADDR_HEAD_SPREV: u32 = 0x23c4;
const HEAP_ADDR_HEAD_SNEXT: u32 = 0x23c8;
const HEAP_SPARE_HEAD_PREV: u32 = 0x23d8;
const HEAP_SPARE_HEAD: u32 = 0x23dc;
const HEAP_SPARE_HEAD_SPREV: u32 = 0x23e0;
const HEAP_SPARE_HEAD_SNEXT: u32 = 0x23e4;
const HEAP_POOL: u32 = 0x23e8;

/// Interrupt-handler table counter pairs.
const INTC_COUNTERS: u32 = 0x80;
const INTC_COUNTER_SLOTS: u32 = 3;
const INTC_COUNTER_STRIDE: u32 = 8;

/// `TexMan` and texture-record (`tTexInfo`) fields.
const TEX_MAN_MEM_TYPE: u32 = 0x1f58;
const TEX_STATE: u32 = 0x0c;
const TEX_SIZE: u32 = 0x10;
const TEX_BPP: u32 = 0x18;
const TEX_DATA: u32 = 0x1c;
const TEX_NUM_MIPS: u32 = 0x24;
const TEX_TEX0: u32 = 0x38;
const TEX_STATE_CONVERTED: u32 = 10;
/// `str_TempTex` (0x4a4060), the allocation tag passed to `operator new[]`.
const TEMP_TEX_TAG: u32 = 0x004a_4060;
const MIN_LEVEL_BYTES: u32 = 0x100;

// --- Helpers. ----------------------------------------------------------------------------------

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

/// Copy the 20-byte `RenderState` from `src` to `dst`, loading all bytes before any store as the
/// old `ldl`/`ldr`/`lw` sequence did.
fn copy_render_state(c: &mut Cpu, dst: u32, src: u32) {
    let mut bytes = [0u8; RENDER_STATE_BYTES as usize];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = c.bus.read8(src.wrapping_add(i as u32));
    }
    for (i, b) in bytes.iter().enumerate() {
        c.bus.write8(dst.wrapping_add(i as u32), *b);
    }
}

/// Patch one field of `*gfx->curState` (re-reading the current-state pointer each time, as the
/// old body does).
fn patch_state_word(c: &mut Cpu, gfx: u32, field: u32, mask: u32, value: u32) {
    let cur = rd32(c, gfx.wrapping_add(GFX_CUR_STATE));
    let at = cur.wrapping_add(field);
    let old = rd32(c, at);
    c.sw(at, ((old & !mask) | (value & mask)) as u64);
}

/// Append `*gfx->curState` to the DeferMan's state array, store the incremented count, and return
/// the saved slot's address.
fn save_base_state(c: &mut Cpu, gfx: u32, self_addr: u32) -> u32 {
    let count = rd32(c, self_addr.wrapping_add(DEFER_NUM_STATES));
    let cur = rd32(c, gfx.wrapping_add(GFX_CUR_STATE));
    let slot = self_addr
        .wrapping_add(DEFER_STATES)
        .wrapping_add(count.wrapping_mul(DEFER_STATE_STRIDE));
    c.sw(
        self_addr.wrapping_add(DEFER_NUM_STATES),
        count.wrapping_add(1) as u64,
    );
    copy_render_state(c, slot, cur);
    slot
}

// --- DeferMan_Init (0x3629b8). -----------------------------------------------------------------

/// `void DeferMan_Init(DeferMan* self)` (0x3629b8): reset the frame and base-state count, reset
/// the graphics manager's current render state from the default at `0x501420`, patch its three
/// preset variants and save each into `states[count++]`, recording the three pointers and the
/// final count as `baseStates` and `numBaseStates`. Returns the final state count left in `v0`.
pub fn defer_man_init(c: &mut Cpu, self_full: u64) -> R<u32> {
    let self_addr = self_full as u32;
    c.sw(self_addr.wrapping_add(DEFER_NUM_BASE_STATES), 0);
    call_full(c, DEFER_MAN_RESET_FRAME, [self_full, 0, 0, 0, 0, 0, 0, 0])?;

    let gp = c.g[GP][0] as u32;
    let gfx = rd32(c, gp.wrapping_add(GP_GFX_MAN));
    let cur = rd32(c, gfx.wrapping_add(GFX_CUR_STATE));
    copy_render_state(c, cur, DEFAULT_RENDER_STATE);

    patch_state_word(c, gfx, STATE_W1, W1_SORT_MODE_MASK, 0);
    patch_state_word(c, gfx, STATE_W2, W2_SORT_VALUE_MASK, 0);
    patch_state_word(c, gfx, STATE_W1, W1_ZTST_MASK, ZTST_1);
    patch_state_word(c, gfx, STATE_W1, W1_ATST_MASK, 0);
    patch_state_word(c, gfx, STATE_W1, W1_AREF_MASK, AREF_0X14);
    patch_state_word(c, gfx, STATE_W0, W0_CLAMP_MASK, W0_CLAMP_3);
    patch_state_word(c, gfx, STATE_W0, W0_MATERIAL_MASK, W0_MATERIAL_3);
    patch_state_word(c, gfx, STATE_W1, W1_BLEND2_MASK, BLEND2_1);
    patch_state_word(c, gfx, STATE_W1, W1_BLEND1_MASK, BLEND1_0X11);
    let slot0 = save_base_state(c, gfx, self_addr);
    c.sw(self_addr.wrapping_add(DEFER_BASE_STATES), slot0 as u64);

    patch_state_word(c, gfx, STATE_W1, W1_BLEND1_MASK, BLEND1_2);
    let slot1 = save_base_state(c, gfx, self_addr);
    c.sw(self_addr.wrapping_add(DEFER_BASE_STATES + 4), slot1 as u64);

    patch_state_word(c, gfx, STATE_W1, W1_BLEND2_MASK, BLEND2_5);
    patch_state_word(c, gfx, STATE_W1, W1_BLEND1_MASK, BLEND1_3);
    patch_state_word(c, gfx, STATE_W1, W1_SORT_MODE_MASK, 1);
    patch_state_word(c, gfx, STATE_W2, W2_SORT_VALUE_MASK, 0);
    patch_state_word(c, gfx, STATE_W1, W1_ZTST_MASK, ZTST_1);
    patch_state_word(c, gfx, STATE_W1, W1_ATST_MASK, ATST_3);
    patch_state_word(c, gfx, STATE_W1, W1_AREF_MASK, AREF_0X5C);
    let slot2 = save_base_state(c, gfx, self_addr);

    let final_count = rd32(c, self_addr.wrapping_add(DEFER_NUM_STATES));
    c.sw(self_addr.wrapping_add(DEFER_BASE_STATES + 8), slot2 as u64);
    c.sw(
        self_addr.wrapping_add(DEFER_NUM_BASE_STATES),
        final_count as u64,
    );
    Ok(final_count)
}

// --- VramHeap_Init (0x365e40). -----------------------------------------------------------------

/// `void VramHeap_Init(VramHeap* self, int base, int size, void* pool)` (0x365e40): block 0
/// covers `[base, base+size)`, links 1..291 form the spare-link stack, both 17-entry size-class
/// slot arrays are cleared to -1, the address list starts at block 0, then block 0 is filed by
/// `VramHeap_LinkFreeBlock(self, 0)` and the pool/spare heads are stored. Leaves `1` in `v0`.
pub fn vram_heap_init(c: &mut Cpu, self_full: u64, base: u32, size: u32, pool: u32) -> R<u32> {
    let heap = self_full as u32;
    let links = rd32(c, heap.wrapping_add(HEAP_LINKS));
    c.sw(heap.wrapping_add(HEAP_SIZE), size as u64);
    c.sw(links.wrapping_add(LINK_FLAGS), base as u64);
    c.sw(links.wrapping_add(LINK_SIZE), size as u64);
    c.sw(links.wrapping_add(LINK_PREV), u64::MAX);
    c.sw(links.wrapping_add(LINK_NEXT), u64::MAX);
    c.sw(links.wrapping_add(LINK_OWNER), u64::MAX);

    for i in 1..=290u32 {
        let node = links.wrapping_add(i.wrapping_mul(LINK_STRIDE));
        let flags = rd32(c, node.wrapping_add(LINK_FLAGS)) & !1;
        c.sw(node.wrapping_add(LINK_FLAGS), flags as u64);
        c.sw(node.wrapping_add(LINK_NEXT), (i + 1) as u64);
    }
    let last = links.wrapping_add(291u32.wrapping_mul(LINK_STRIDE));
    c.sw(last.wrapping_add(LINK_NEXT), u64::MAX);

    for i in 0..HEAP_SLOT_COUNT {
        let a = heap
            .wrapping_add(HEAP_SLOTS_A)
            .wrapping_add(i.wrapping_mul(SLOT_STRIDE));
        let b = heap
            .wrapping_add(HEAP_SLOTS_B)
            .wrapping_add(i.wrapping_mul(SLOT_STRIDE));
        c.sw(a.wrapping_add(SLOT_SNEXT), u64::MAX);
        c.sw(a.wrapping_add(SLOT_SPREV), u64::MAX);
        c.sw(b.wrapping_add(SLOT_SNEXT), u64::MAX);
        c.sw(b.wrapping_add(SLOT_SPREV), u64::MAX);
    }

    c.sw(heap.wrapping_add(HEAP_ADDR_HEAD), 0);
    c.sw(heap.wrapping_add(HEAP_ADDR_HEAD_PREV), u64::MAX);
    c.sw(heap.wrapping_add(HEAP_ADDR_HEAD_SPREV), u64::MAX);
    c.sw(heap.wrapping_add(HEAP_ADDR_HEAD_SNEXT), u64::MAX);
    call_full(
        c,
        VRAM_HEAP_LINK_FREE_BLOCK,
        [self_full, 0, 0, 0, 0, 0, 0, 0],
    )?;

    c.sw(heap.wrapping_add(HEAP_POOL), pool as u64);
    c.sw(heap.wrapping_add(HEAP_SPARE_HEAD_SNEXT), u64::MAX);
    c.sw(heap.wrapping_add(HEAP_SPARE_HEAD_PREV), u64::MAX);
    c.sw(heap.wrapping_add(HEAP_SPARE_HEAD_SPREV), u64::MAX);
    c.sw(heap.wrapping_add(HEAP_SPARE_HEAD), 1);
    Ok(1)
}

// --- IntcTable_ClearSlots (0x361f60). ----------------------------------------------------------

/// `void IntcTable_ClearSlots(tIntcHandlerTable* self)` (0x361f60): zero the three 8-byte
/// counter pairs at `+0x80..+0x98`. Leaves `-1` (the loop counter) in `v0`.
pub fn intc_table_clear_slots(c: &mut Cpu, table: u32) -> u32 {
    for i in 0..INTC_COUNTER_SLOTS {
        let slot = table
            .wrapping_add(INTC_COUNTERS)
            .wrapping_add(i.wrapping_mul(INTC_COUNTER_STRIDE));
        c.sw(slot, 0);
        c.sw(slot.wrapping_add(4), 0);
    }
    0xffff_ffff
}

// --- TexMan_SetAllocFlags (0x366fe0). ----------------------------------------------------------

/// `void TexMan_SetAllocFlags(TexMan* self, int flags)` (0x366fe0):
/// `self->memType(+0x1f58) = flags`.
pub fn tex_man_set_alloc_flags(c: &mut Cpu, texman: u32, flags: u32) {
    c.sw(texman.wrapping_add(TEX_MAN_MEM_TYPE), flags as u64);
}

// --- TexMan_CopyToTempTex (0x366e90). ----------------------------------------------------------

/// `void TexMan_CopyToTempTex(TexMan* self, tTexInfo* tex)` (0x366e90): allocate a temporary
/// buffer of `tex->size` with tag `str_TempTex` and memory type `memType ^ 0x100`, then for every
/// mip level (while `tex->numMips >= 0` and `n <= tex->numMips`, re-reading the count each round)
/// copy `w * h * bpp / 8` bytes (at least `0x100`) into the buffer and swizzle the level in place
/// through `TexMan_SwizzleT8(self, w, h, buf, src)`, halving w/h; free the buffer if non-null and
/// store state 10. Leaves `10` in `v0`.
pub fn tex_man_copy_to_temp_tex(c: &mut Cpu, self_full: u64, tex: u32) -> R<u32> {
    let self_addr = self_full as u32;
    let size = rd32(c, tex.wrapping_add(TEX_SIZE));
    let mem_type = rd32(c, self_addr.wrapping_add(TEX_MAN_MEM_TYPE)) ^ 0x100;
    let buf_full = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [sx(size), sx(TEMP_TEX_TAG), sx(mem_type), 0, 0, 0, 0, 0],
    )?;

    let tex0 = c.ld(tex.wrapping_add(TEX_TEX0));
    let tw = ((tex0 >> 26) & 0xf) as u32;
    let th = ((tex0 >> 30) & 0xf) as u32;
    let bpp = rd32(c, tex.wrapping_add(TEX_BPP)) as i32;
    let mut width = 1i32 << tw;
    let mut height = 1i32 << th;
    let mut src = rd32(c, tex.wrapping_add(TEX_DATA));
    let initial_mips = rd32(c, tex.wrapping_add(TEX_NUM_MIPS)) as i32;
    if (initial_mips as i64) >= 0 {
        let mut n: i32 = 0;
        loop {
            n = n.wrapping_add(1);
            let prod = width.wrapping_mul(height).wrapping_mul(bpp);
            let adjusted = if prod >= 0 {
                prod
            } else {
                prod.wrapping_add(7)
            };
            let shifted = adjusted >> 3;
            let bytes = if shifted > 0xff {
                shifted as u32
            } else {
                MIN_LEVEL_BYTES
            };
            let src_arg = sx(src);
            call_full(
                c,
                EA_MEM_COPY,
                [buf_full, src_arg, sx(bytes), 0, 0, 0, 0, 0],
            )?;
            let swizzle_src = src_arg;
            src = src.wrapping_add(bytes);
            call_full(
                c,
                TEX_MAN_SWIZZLE_T8,
                [
                    self_full,
                    sx(width as u32),
                    sx(height as u32),
                    buf_full,
                    swizzle_src,
                    0,
                    0,
                    0,
                ],
            )?;
            width >>= 1;
            let mips = rd32(c, tex.wrapping_add(TEX_NUM_MIPS)) as i32;
            let more = (mips as i64) >= (n as i64);
            height >>= 1;
            if !more {
                break;
            }
        }
    }

    if buf_full != 0 {
        call_full(c, EA_MEM_FREE, [buf_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    c.sw(tex.wrapping_add(TEX_STATE), TEX_STATE_CONVERTED as u64);
    Ok(TEX_STATE_CONVERTED)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_defer_man_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = defer_man_init(c, arg64(c, 0));
    done_u32(c, ra, r);
}

fn a_vram_heap_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vram_heap_init(c, arg64(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done_u32(c, ra, r);
}

fn a_intc_table_clear_slots(c: &mut Cpu) {
    let v = intc_table_clear_slots(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_tex_man_set_alloc_flags(c: &mut Cpu) {
    tex_man_set_alloc_flags(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_tex_man_copy_to_temp_tex(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = tex_man_copy_to_temp_tex(c, arg64(c, 0), arg(c, 1));
    done_u32(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0036_29b8, a_defer_man_init, "DeferMan_Init"),
    (0x0036_5e40, a_vram_heap_init, "VramHeap_Init"),
    (
        0x0036_1f60,
        a_intc_table_clear_slots,
        "IntcTable_ClearSlots",
    ),
    (
        0x0036_6fe0,
        a_tex_man_set_alloc_flags,
        "TexMan_SetAllocFlags",
    ),
    (
        0x0036_6e90,
        a_tex_man_copy_to_temp_tex,
        "TexMan_CopyToTempTex",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `railmodifier_7`).
    const GATE: u32 = DATA + 0x2d90;
    const MAGIC: u32 = 0x5e22_002a;

    // This module's fixture range: DATA + 0x42_0000 .. DATA + 0x4a_0000.
    const F: u32 = DATA + 0x42_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x40;

    // Journal areas (each: count word, then up to 8 records of 0x40 bytes).
    const J_DEFER: u32 = F + 0x100;
    const J_HEAP: u32 = F + 0x300;
    const J_ALLOC: u32 = F + 0x500;
    const J_FREE: u32 = F + 0x700;
    const J_COPY: u32 = F + 0x900;
    const J_SWIZZLE: u32 = F + 0xb00;

    // Fixture objects.
    const DEFER: u32 = F + 0x1000; // up to +0x57494
    const HEAP: u32 = F + 0x6_0000;
    const LINKS: u32 = F + 0x6_3000;
    const INTC: u32 = F + 0x6_6000;
    const TEXMAN_SELF: u32 = F + 0x6_7000;
    const TEX: u32 = F + 0x6_a000;
    const TEXDATA: u32 = F + 0x6_b000;
    const GFX: u32 = F + 0x7_0000;
    const CUR_STATE: u32 = F + 0x7_1000;

    // CFG fields.
    const CFG_BUFFER: u32 = 0x00;
    const CFG_UNWIND_ALLOC: u32 = 0x08;
    const CFG_TEX: u32 = 0x0c;
    const CFG_MUTATE_MIPS: u32 = 0x10;
    const CFG_MIP_AFTER: u32 = 0x14;
    const CFG_UNWIND_RESET: u32 = 0x18;
    const CFG_UNWIND_HEAP: u32 = 0x1c;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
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

    fn record_v0(c: &mut Cpu) {
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn journal(c: &mut Cpu, base: u32, vals: &[u64]) {
        let n = c.bus.read32(base);
        c.bus.write32(base, n.wrapping_add(1));
        let slot = base
            .wrapping_add(8)
            .wrapping_add((n & 7).wrapping_mul(0x40));
        for (i, v) in vals.iter().enumerate() {
            c.bus.write64(slot.wrapping_add(8 * i as u32), *v);
        }
    }

    // --- Gated fakes. -------------------------------------------------------------------------

    fn fake_reset_frame(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_reset_frame),
                ssx3_ee::s12::f_00362cc8__generated,
            );
        }
        let vals = [c.g[A0][0]];
        journal(c, J_DEFER, &vals);
        c.g[V0][0] = 0x1234_5678;
        c.pc = if c.bus.read32(CFG + CFG_UNWIND_RESET) != 0 {
            0xdead_0000
        } else {
            c.g[RA][0] as u32
        };
    }

    fn fake_link_free_block(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_link_free_block),
                ssx3_ee::s12::f_003660a8__generated,
            );
        }
        let vals = [c.g[A0][0]];
        journal(c, J_HEAP, &vals);
        c.g[V0][0] = 0x5555;
        c.pc = if c.bus.read32(CFG + CFG_UNWIND_HEAP) != 0 {
            0xdead_0000
        } else {
            c.g[RA][0] as u32
        };
    }

    fn fake_operator_new_named(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_operator_new_named),
                ssx3_ee::s10::f_00317e30__generated,
            );
        }
        let vals = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]];
        journal(c, J_ALLOC, &vals);
        c.g[V0][0] = c.bus.read64(CFG + CFG_BUFFER);
        c.pc = if c.bus.read32(CFG + CFG_UNWIND_ALLOC) != 0 {
            0xdead_0000
        } else {
            c.g[RA][0] as u32
        };
    }

    fn fake_ea_mem_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ea_mem_free),
                ssx3_ee::s10::f_00317e98__generated,
            );
        }
        let vals = [c.g[A0][0]];
        journal(c, J_FREE, &vals);
        c.g[V0][0] = 0x7777;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ea_mem_copy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ea_mem_copy),
                ssx3_ee::s14::f_003e6574__generated,
            );
        }
        let vals = [c.g[A0][0], c.g[A1][0], c.g[A2][0]];
        journal(c, J_COPY, &vals);
        c.g[V0][0] = 0x1234;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_tex_man_swizzle_t8(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_tex_man_swizzle_t8),
                ssx3_ee::s12::f_00390198__generated,
            );
        }
        let vals = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0]];
        journal(c, J_SWIZZLE, &vals);
        if c.bus.read32(CFG + CFG_MUTATE_MIPS) != 0 {
            let tex = c.bus.read32(CFG + CFG_TEX);
            let mip = c.bus.read32(CFG + CFG_MIP_AFTER);
            c.bus.write32(tex.wrapping_add(TEX_NUM_MIPS), mip);
        }
        c.g[V0][0] = 0x4321;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_00362CC8),
            fake_reset_frame,
            prev_cell(fake_reset_frame),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_003660A8),
            fake_link_free_block,
            prev_cell(fake_link_free_block),
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
            fake_operator_new_named,
            prev_cell(fake_operator_new_named),
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
            fake_ea_mem_free,
            prev_cell(fake_ea_mem_free),
        );
        hook(
            addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6574),
            fake_ea_mem_copy,
            prev_cell(fake_ea_mem_copy),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_00390198),
            fake_tex_man_swizzle_t8,
            prev_cell(fake_tex_man_swizzle_t8),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        for i in 0..0x40u32 / 4 {
            c.bus.write32(CFG + 4 * i, 0);
        }
        for base in [J_DEFER, J_HEAP, J_ALLOC, J_FREE, J_COPY, J_SWIZZLE] {
            c.bus.write32(base, 0);
        }
        c.bus.write64(RESULT, 0);
        arm(c);
        r
    }

    // --- DeferMan_Init. -----------------------------------------------------------------------
    // Straight-line (no data branches): one ResetFrame call with the whole noncanonical `this`
    // lane (journaled), template copy, all 17 preset patches, three saved states with count
    // starting at 0..7 or 0xffffffff (wrapping slot arithmetic), baseStates pointers and final
    // base count. Some seeds unwind at ResetFrame; no post-call writes then.

    fn old_defer_man_init(c: &mut Cpu) {
        ssx3_ee::s12::f_003629b8__generated(c);
        record_v0(c);
    }

    fn new_defer_man_init(c: &mut Cpu) {
        a_defer_man_init(c);
        record_v0(c);
    }

    #[test]
    fn defer_man_init_boundary() {
        fakes::boundary(old_defer_man_init, new_defer_man_init, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0036_29b8);
            fill(c, &mut r, DEFER.wrapping_add(0x5_1460), 0x1a0 / 4);
            fill(c, &mut r, DEFER.wrapping_add(0x5_7480), 0x20 / 4);
            let count = match seed % 10 {
                1 => 0u32,
                2 => 7,
                3 => 0xffff_ffff,
                _ => r.next_u32() % 8,
            };
            put32(c, DEFER.wrapping_add(DEFER_NUM_STATES), count);

            fill(c, &mut r, DEFAULT_RENDER_STATE, RENDER_STATE_BYTES / 4);
            fill(c, &mut r, GFX.wrapping_add(0xe80), 0x20 / 4);
            put32(c, GFX.wrapping_add(GFX_CUR_STATE), CUR_STATE);
            fill(c, &mut r, CUR_STATE, 8);
            put32(c, GAME_GP.wrapping_add(GP_GFX_MAN), GFX);
            if seed % 29 == 0 {
                put32(c, CFG + CFG_UNWIND_RESET, 1);
            }

            c.g[A0][0] = high_bits(&mut r, seed) | DEFER as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- VramHeap_Init. -----------------------------------------------------------------------
    // No branches: block-0 fields, the 290-link spare stack (flags bit 0 cleared, next = i+1),
    // link 291's next = -1, both 17-entry slot arrays cleared in both directions, address-list
    // heads, one LinkFreeBlock call with the whole noncanonical heap lane (journaled), then the
    // pool and spare heads. Some seeds unwind at LinkFreeBlock; post-call stores are skipped.

    fn old_vram_heap_init(c: &mut Cpu) {
        ssx3_ee::s12::f_00365e40__generated(c);
        record_v0(c);
    }

    fn new_vram_heap_init(c: &mut Cpu) {
        a_vram_heap_init(c);
        record_v0(c);
    }

    #[test]
    fn vram_heap_init_boundary() {
        fakes::boundary(old_vram_heap_init, new_vram_heap_init, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0036_5e40);
            fill(c, &mut r, HEAP, 0x2400 / 4);
            fill(c, &mut r, LINKS, 0x2000 / 4);
            put32(c, HEAP.wrapping_add(HEAP_LINKS), LINKS);
            if seed % 29 == 0 {
                put32(c, CFG + CFG_UNWIND_HEAP, 1);
            }

            c.g[A0][0] = high_bits(&mut r, seed) | HEAP as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- IntcTable_ClearSlots. ----------------------------------------------------------------
    // Leaf (no guest calls; boundary_mapped with the kernel map). Always executes the three
    // counter-pair writes at +0x80..+0x98; fixtures randomise the rest of the table and the
    // incoming pointer's upper bits, and compare the final `-1` in `v0`.

    fn old_intc_table_clear_slots(c: &mut Cpu) {
        ssx3_ee::s12::f_00361f60__generated(c);
        record_v0(c);
    }

    fn new_intc_table_clear_slots(c: &mut Cpu) {
        a_intc_table_clear_slots(c);
        record_v0(c);
    }

    #[test]
    fn intc_table_clear_slots_boundary() {
        fakes::boundary_mapped(
            old_intc_table_clear_slots,
            new_intc_table_clear_slots,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0036_1f60);
                fill(c, &mut r, INTC, 0x100 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | INTC as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- TexMan_SetAllocFlags. ----------------------------------------------------------------
    // Leaf (no guest calls; boundary_mapped with the kernel map). One 32-bit store of the flags
    // low word at +0x1f58; incoming v0 is preserved and compared, and the upper address/flag
    // words are randomised.

    fn old_tex_man_set_alloc_flags(c: &mut Cpu) {
        ssx3_ee::s12::f_00366fe0__generated(c);
        record_v0(c);
    }

    fn new_tex_man_set_alloc_flags(c: &mut Cpu) {
        a_tex_man_set_alloc_flags(c);
        record_v0(c);
    }

    #[test]
    fn tex_man_set_alloc_flags_boundary() {
        fakes::boundary_mapped(
            old_tex_man_set_alloc_flags,
            new_tex_man_set_alloc_flags,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0036_6fe0);
                fill(c, &mut r, TEXMAN_SELF.wrapping_add(0x1f40), 0x40 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | TEXMAN_SELF as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- TexMan_CopyToTempTex. ----------------------------------------------------------------
    // Branches: allocation unwinds (seeds % 29 == 0; no further reads/calls/state store);
    // buffer null (skip free), low32-zero/high-nonzero (free called), noncanonical/canonical
    // buffers; mipCount negative (-1, i32::MIN; skip loop), 0, 1..4 (multi-level halving, width
    // reaching 0); bytes > 0xff, <= 0xff fallback to 0x100, zero and negative bpp (signed
    // rounding path); tex0 width/height bits 0..4 with random upper words; src sign-bit and zero
    // pointers; mipCount mutated by the swizzle fake on selected seeds (reloaded each round).
    // The 60 Hz fixtures never make a loop event due.

    fn old_tex_man_copy_to_temp_tex(c: &mut Cpu) {
        ssx3_ee::s12::f_00366e90__generated(c);
        record_v0(c);
    }

    fn new_tex_man_copy_to_temp_tex(c: &mut Cpu) {
        a_tex_man_copy_to_temp_tex(c);
        record_v0(c);
    }

    #[test]
    fn tex_man_copy_to_temp_tex_boundary() {
        fakes::boundary(
            old_tex_man_copy_to_temp_tex,
            new_tex_man_copy_to_temp_tex,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0036_6e90);
                fill(c, &mut r, TEXMAN_SELF.wrapping_add(0x1f40), 0x40 / 4);
                let mem_type = match seed % 5 {
                    0 => 0x8000_0000,
                    1 => 0xffff_ffff,
                    2 => 0,
                    _ => r.next_u32(),
                };
                put32(c, TEXMAN_SELF.wrapping_add(TEX_MAN_MEM_TYPE), mem_type);

                fill(c, &mut r, TEX, 0x40 / 4);
                fill(c, &mut r, TEXDATA, 0x100 / 4);
                let size = match seed % 5 {
                    0 => 0,
                    1 => 0xffff_ffff,
                    2 => 0x8000_0000,
                    3 => 0x100,
                    _ => r.next_u32(),
                };
                put32(c, TEX.wrapping_add(TEX_SIZE), size);
                let src = match seed % 6 {
                    0 => TEXDATA,
                    1 => 0x8000_0000 | TEXDATA,
                    2 => 0xffff_ffff,
                    3 => 0,
                    4 => 0x7fff_ffff,
                    _ => r.next_u32(),
                };
                put32(c, TEX.wrapping_add(TEX_DATA), src);

                let case = seed % 12;
                let (bpp, tw, th, mips): (u32, u64, u64, i32) = match case {
                    0 => (32, 4, 4, 3),
                    1 => (1, 0, 0, 0),
                    2 => (0xffff_fff8, 1, 1, 1),
                    3 => (0x1000, 0, 0, 2),
                    4 => (32, 3, 2, 0),
                    5 => (8, 4, 2, 1),
                    6 => (0x4000, 0, 0, 0),
                    7 => (4, 2, 2, -1),
                    8 => (16, 3, 1, i32::MIN),
                    9 => (0, 2, 3, 2),
                    10 => (0xffff_ffff, 1, 0, 1),
                    _ => (
                        r.next_u32() & 0x1f,
                        (r.next_u32() % 5) as u64,
                        (r.next_u32() % 5) as u64,
                        (r.next_u32() % 4) as i32,
                    ),
                };
                put32(c, TEX.wrapping_add(TEX_BPP), bpp);
                put32(c, TEX.wrapping_add(TEX_NUM_MIPS), mips as u32);
                let raw = full64(&mut r);
                let tex0 = (raw & !((0xfu64 << 30) | (0xfu64 << 26))) | (th << 30) | (tw << 26);
                c.bus.write64(TEX.wrapping_add(TEX_TEX0), tex0);

                let buf = match seed % 8 {
                    0 => 0u64,
                    1 => 0x0000_0001_0000_0000,
                    2 => high_bits(&mut r, seed) | TEXDATA as u64,
                    3 => 0xdead_beef_0000_1000,
                    4 => 0x8000_0000_1234_0000,
                    5 => u64::MAX,
                    6 => 1,
                    _ => full64(&mut r),
                };
                c.bus.write64(CFG + CFG_BUFFER, buf);
                if seed % 29 == 0 {
                    put32(c, CFG + CFG_UNWIND_ALLOC, 1);
                }
                if seed % 23 == 0 && mips >= 1 {
                    put32(c, CFG + CFG_MUTATE_MIPS, 1);
                    put32(c, CFG + CFG_TEX, TEX);
                    put32(c, CFG + CFG_MIP_AFTER, 0);
                }

                c.g[A0][0] = high_bits(&mut r, seed) | TEXMAN_SELF as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | TEX as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }
}
