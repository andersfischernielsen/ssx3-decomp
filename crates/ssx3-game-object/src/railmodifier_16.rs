//! `railmodifier_16` (object system), native (`docs/plans/single-loop.md`, cluster n47): the
//! deferred frame draw-packet builder.
//!
//! `PS2GraphicsMan_RenderFrame` (0x00363490, really `cPS2DeferManager_buildDmaChains`) is typed.
//! The outgoing DMA-chain cursor `pkt` is a Rust `u32` for the whole body. The register-level
//! callees that take it as their `ulong** pp` (`DeferMan_EmitDefaultState`/`EmitStateChange`,
//! `TexMan_BindTextures`, `PS2GraphicsMan_RenderDepthFog`/`RenderBloom`/`RenderColorFilter`) get
//! it through [`lend_cursor`]: a cell in the frame buffer (`with_frame(0x110)`, the cell at
//! `frame+0x20` like the old `sp+0x20`) is filled with the cursor, lent to the call and read back.
//! That is the accepted bridge; all those callees are called by address, so the call log matches
//! the old body's.
//!
//! The binary search bounds, the texture-use counters and the per-pass cursors are Rust values;
//! the deferred bucket table (`self + 0x67ca4` count, `+0x67cac` items), the texture-use table
//! (`0x53ab80`) and the emit state (`self + 0x69ca8`) stay in guest RAM at their layouts, since
//! register-level code (`DeferMan_BuildBuckets`, `SortBuckets`, `TexMan_BindTextures`, the
//! post passes) still reads and writes them.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, event
//! back-edge delivery timing, stale argument lanes for callees that ignore them, the old frame's
//! stack scratch (`sp+0x24` tex key, `sp+0x60` saved `t2`), and the read of `split.v[2]` (the
//! pass-3 switch reads the uninitialised stack word at `sp+8`: the 8-byte pass table only has two
//! entries, the typed body takes no switch for pass 3). Kernel services: none.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::railmodifier_3::{lend_cursor, with_frame};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BUILD_BUCKETS: u32 = 0x0036_2de8;
const SORT_BUCKETS: u32 = 0x0036_4050;
const RESET_USAGE_TABLE: u32 = 0x0036_66f8;
const SPR_STREAM_SET_MODE: u32 = 0x0038_f300;
const INVALIDATE_BOUND: u32 = 0x0039_6128;
const VRAM_NODES_TO_SPR: u32 = 0x0036_5f68;
const VRAM_NODES_FROM_SPR: u32 = 0x0036_5fa8;
const EMIT_DEFAULT_STATE: u32 = 0x0036_4360;
const EMIT_STATE_CHANGE: u32 = 0x0036_3c20;
const BIND_TEXTURES: u32 = 0x0036_8660;
const RENDER_DEPTH_FOG: u32 = 0x0036_ac00;
const RENDER_BLOOM: u32 = 0x0036_c790;
const RENDER_COLOR_FILTER: u32 = 0x0039_04a0;

// --- Guest data and offsets. -------------------------------------------------------------------

/// The old frame size, and the cursor cell's offset in it.
const FRAME: u32 = 0x110;
const CURSOR_CELL: u32 = 0x20;

/// `DeferMan` fields: bucket count, the item table (8 bytes per item, the bucket chain head at
/// `+0`), the emit state block and the last scissor index.
const DM_ITEM_COUNT: u32 = 0x6_7ca4;
const DM_ITEMS: u32 = 0x6_7cac;
const DM_LAST_STATE: u32 = 0x6_9ca8;
const DM_LAST_SCISSOR: u32 = 0x6_9cc4;

/// `tDeferBucket` fields.
const NODE_STATE: u32 = 0x00;
const NODE_TEX_KEY: u32 = 0x04;
const NODE_LAYER: u32 = 0x08;
const NODE_PACKET: u32 = 0x0c;
const NODE_TAIL: u32 = 0x10;
const NODE_LINK: u32 = 0x18;
/// The state word holding the draw layer (bits 5..9).
const STATE_LAYER_WORD: u32 = 0x08;

/// The per-texture use table (`first`, `count` pairs), the pass split table `{6, 9}` and the
/// default GS state record (five words).
const TEX_USE_TABLE: u32 = 0x0053_ab80;
const PASS_SPLIT_TYPES: u32 = 0x004a_4058;
const GS_STATE_DEFAULT: u32 = 0x0050_1420;

/// `gp` slots: the scratchpad stream ring and the graphics manager.
const GP_SPR_RING: u32 = 0x1384;
const GP_GRAPHICS_MAN: u32 = 0x2a90;
/// Graphics manager fields: the texture manager and the view count.
const GFX_TEX_MAN: u32 = 0x18f4;
const GFX_VIEW_COUNT: u32 = 0x59c0;
/// Texture manager fields: the two bound textures (`+0x1f4c`, `+0x1f50`), the CLUT texture and the
/// main VRAM heap.
const TEX_BOUND_0: u32 = 0x1f4c;
const TEX_BOUND_1: u32 = 0x1f50;
const TEX_CLUT: u32 = 0x1f54;
const TEX_HEAP: u32 = 0x1f60;

/// The scratchpad stream mode the frame builds in.
const SPR_MODE_FRAME: u64 = 5;

/// Chain tags.
const TAG_END: u64 = 0x7000_0000;
const TAG_CALL_PACKET: u64 = 0x5000_0000;
const TAG_RET: u64 = 0x6000_0000;
const UNCACHED_VIF: u32 = 0x3000_0000;
const UNCACHED_GIF: u32 = 0x2000_0000;
const ADDR_MASK: u32 = 0x0fff_ffff;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`).
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// `resetState`: the emit state block becomes the default GS state record.
fn reset_emit_state(c: &mut Cpu, this: u32) {
    let at = this.wrapping_add(DM_LAST_STATE);
    let words = [
        c.lw(GS_STATE_DEFAULT),
        c.lw(GS_STATE_DEFAULT.wrapping_add(4)),
        c.lw(GS_STATE_DEFAULT.wrapping_add(8)),
        c.lw(GS_STATE_DEFAULT.wrapping_add(0xc)),
        c.lw(GS_STATE_DEFAULT.wrapping_add(0x10)),
    ];
    for (i, w) in words.into_iter().enumerate() {
        c.sw(at.wrapping_add(4 * i as u32), w);
    }
}

/// The pass-local callee context: `self`, the lent cursor cell, the path pointer lane.
struct Frame {
    self_full: u64,
    this: u32,
    cell: u32,
    cell_full: u64,
    path_full: u64,
    gs_lane: u64,
    gs: u32,
    tex_lane: u64,
    tex: u32,
}

impl Frame {
    fn view_count(&self, c: &mut Cpu) -> i32 {
        c.lw(self.gs.wrapping_add(GFX_VIEW_COUNT)) as u32 as i32
    }

    /// `target(gs, view, &pkt, path)` for every view (the count is re-read each round).
    fn for_each_view(&self, c: &mut Cpu, pkt: &mut u32, target: u32) -> R<()> {
        if self.view_count(c) <= 0 {
            return Ok(());
        }
        let mut view: i32 = 0;
        loop {
            *pkt = lend_cursor(c, self.cell, *pkt, |c| {
                call_full(
                    c,
                    target,
                    [
                        self.gs_lane,
                        sx(view as u32),
                        self.cell_full,
                        self.path_full,
                        0,
                        0,
                        0,
                        0,
                    ],
                )
            })?;
            view += 1;
            if view >= self.view_count(c) {
                return Ok(());
            }
        }
    }

    fn emit_default_state(&self, c: &mut Cpu, pkt: &mut u32) -> R<()> {
        *pkt = lend_cursor(c, self.cell, *pkt, |c| {
            call_full(
                c,
                EMIT_DEFAULT_STATE,
                [self.self_full, self.cell_full, 0, 0, 0, 0, 0, 0],
            )
        })?;
        Ok(())
    }

    /// After a post pass: the emit state and the texture manager's bound textures go back to the
    /// defaults, and the default state is written.
    fn reset_after_post_pass(&self, c: &mut Cpu, pkt: &mut u32, prev: &mut u64) -> R<()> {
        c.sw(self.this.wrapping_add(DM_LAST_SCISSOR), u64::MAX);
        *prev = 0;
        reset_emit_state(c, self.this);
        self.emit_default_state(c, pkt)?;
        c.sw(self.tex.wrapping_add(TEX_BOUND_1), u64::MAX);
        c.sw(self.tex.wrapping_add(TEX_BOUND_0), u64::MAX);
        c.sw(self.tex.wrapping_add(TEX_CLUT), u64::MAX);
        Ok(())
    }
}

/// Count each bucket's textures: for every node in item order, the use table gets the node index
/// as `first` and a bumped `count` for its primary and secondary texture (negative: none).
fn count_texture_uses(c: &mut Cpu, this: u32, count: i32) {
    let items = this.wrapping_add(DM_ITEMS);
    let mut index: u32 = 0;
    for i in 0..count {
        let mut node = c.lw(items.wrapping_add((i as u32) << 3)) as u32;
        if node == 0 {
            continue;
        }
        loop {
            for off in [4u32, 6] {
                let tex = c.lh(node.wrapping_add(off));
                if (tex as i64) >= 0 {
                    let entry = TEX_USE_TABLE.wrapping_add((tex as u32) << 3);
                    c.sw(entry, sx(index));
                    let uses = c.lw(entry.wrapping_add(4)) as u32;
                    c.sw(entry.wrapping_add(4), sx(uses.wrapping_add(1)));
                }
            }
            let next = c.lw(node.wrapping_add(NODE_LINK)) as u32;
            index = index.wrapping_add(1);
            if next == 0 {
                break;
            }
            node = next;
        }
    }
}

/// The item index ending each pass: a binary search over the draw layer for each split value
/// (`bounds[j]` = first item whose layer is `>= split[j]`), the last pass ends at the count.
fn pass_bounds(c: &mut Cpu, this: u32, count: i32, split: [i32; 2]) -> [i32; 3] {
    let items = this.wrapping_add(DM_ITEMS);
    let mut bounds = [0i32; 3];
    for j in 0..2 {
        let mut lo = if j == 0 { 0 } else { bounds[j - 1] };
        let mut hi = count;
        while hi.wrapping_sub(lo) >= 2 {
            let mid = lo.wrapping_add(hi) >> 1;
            let node = c.lw(items.wrapping_add((mid as u32) << 3)) as u32;
            let state = c.lw(node.wrapping_add(NODE_STATE)) as u32;
            let layer = ((c.lw(state.wrapping_add(STATE_LAYER_WORD)) as u32 & 0x3e0) >> 5) as i32;
            if layer < split[j] {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        bounds[j] = hi;
    }
    bounds[2] = count;
    bounds
}

/// `PS2GraphicsMan_RenderFrame(DeferMan* self, u32* pktAddr, int* out1, int* path, int* out2)`
/// (0x363490): build the frame's DMA chains from the sorted deferred buckets and the post passes.
/// `pktAddr` holds the VIF chain cursor (in and out, as a masked physical address), `path` the
/// GIF chain cursor, `out1`/`out2` receive the two phase-2 chain heads.
pub fn ps2_graphics_man_render_frame(
    c: &mut Cpu,
    self_full: u64,
    pkt_addr_full: u64,
    out1_full: u64,
    path_full: u64,
    out2_full: u64,
) -> R<()> {
    with_frame(c, FRAME, |c, frame| {
        let this = self_full as u32;
        let pkt_addr = pkt_addr_full as u32;
        let out1 = out1_full as u32;
        let out2 = out2_full as u32;
        let path = path_full as u32;
        let cell = frame.wrapping_add(CURSOR_CELL);

        call_full(c, BUILD_BUCKETS, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(out1, 0);
        c.sw(out2, 0);
        let mut pkt = (c.lw(pkt_addr) as u32) | UNCACHED_VIF;
        c.sw(cell, sx(pkt));
        reset_emit_state(c, this);
        let gp = c.g[GP][0] as u32;
        let mut f = Frame {
            self_full,
            this,
            cell,
            cell_full: sx(cell),
            path_full,
            gs_lane: 0,
            gs: 0,
            tex_lane: 0,
            tex: 0,
        };
        f.emit_default_state(c, &mut pkt)?;
        call_full(c, SORT_BUCKETS, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
        call_full(c, RESET_USAGE_TABLE, [0; 8])?;

        let ring = c.lw(gp.wrapping_add(GP_SPR_RING));
        let saved_mode = c.lw(ring as u32);
        call_full(
            c,
            SPR_STREAM_SET_MODE,
            [ring, SPR_MODE_FRAME, 0, 0, 0, 0, 0, 0],
        )?;
        f.gs_lane = c.lw(gp.wrapping_add(GP_GRAPHICS_MAN));
        f.gs = f.gs_lane as u32;
        f.tex_lane = c.lw(f.gs.wrapping_add(GFX_TEX_MAN));
        f.tex = f.tex_lane as u32;
        call_full(c, INVALIDATE_BOUND, [f.tex_lane, 0, 0, 0, 0, 0, 0, 0])?;
        call_full(
            c,
            VRAM_NODES_TO_SPR,
            [sx(f.tex.wrapping_add(TEX_HEAP)), 0, 0, 0, 0, 0, 0, 0],
        )?;

        let count = c.lw(this.wrapping_add(DM_ITEM_COUNT)) as u32 as i32;
        if count != 0 {
            if count > 0 {
                count_texture_uses(c, this, count);
            }
            let split = [
                c.lw(PASS_SPLIT_TYPES) as u32 as i32,
                c.lw(PASS_SPLIT_TYPES.wrapping_add(4)) as u32 as i32,
            ];
            let bounds = pass_bounds(c, this, count, split);
            draw_passes(c, &f, &mut pkt, bounds, split, out1, out2)?;
        }

        // The tails: open phase-2 chain heads get an END, then both chains and the cursor end.
        if c.lw(out1) == 0 {
            c.sd(pkt, TAG_END);
            c.sd(pkt.wrapping_add(8), 0);
            pkt = pkt.wrapping_add(0x10);
            c.sw(out1, (pkt & ADDR_MASK) as u64);
        }
        if c.lw(out2) == 0 {
            let at = (c.lw(path) as u32) | UNCACHED_GIF;
            c.sd(at, TAG_END);
            c.sd(at.wrapping_add(8), 0);
            let moved = (c.lw(path) as u32).wrapping_add(0x10);
            c.sw(path, sx(moved));
            c.sw(out2, sx(moved));
        }
        let at = (c.lw(path) as u32) | UNCACHED_GIF;
        c.sd(at.wrapping_add(8), 0);
        c.sd(at, TAG_END);
        let moved = (c.lw(path) as u32).wrapping_add(0x10);
        c.sw(path, sx(moved));
        c.sd(pkt, TAG_END);
        c.sd(pkt.wrapping_add(8), 0);
        pkt = pkt.wrapping_add(0x10);
        c.sw(pkt_addr, (pkt & ADDR_MASK) as u64);

        call_full(
            c,
            VRAM_NODES_FROM_SPR,
            [sx(f.tex.wrapping_add(TEX_HEAP)), 0, 0, 0, 0, 0, 0, 0],
        )?;
        call_full(c, SPR_STREAM_SET_MODE, [ring, saved_mode, 0, 0, 0, 0, 0, 0])?;
        Ok(())
    })
}

/// The three passes over the sorted items: per bucket the state change (when the state pointer
/// changed), the texture binds, and the packet CALL with its RET tail; after pass 0 and 1 the
/// post passes selected by the split table (`6`: depth fog, `9`: the phase split, light glow and
/// screen tint).
fn draw_passes(
    c: &mut Cpu,
    f: &Frame,
    pkt: &mut u32,
    bounds: [i32; 3],
    split: [i32; 2],
    out1: u32,
    out2: u32,
) -> R<()> {
    let this = f.this;
    let items = this.wrapping_add(DM_ITEMS);
    let path = f.path_full as u32;
    c.sw(this.wrapping_add(DM_LAST_SCISSOR), u64::MAX);
    let mut prev: u64 = 0;
    let mut index: u32 = 0;
    for pass in 0..3usize {
        let start = if pass == 0 { 0 } else { bounds[pass - 1] };
        let end = bounds[pass];
        let mut i = start;
        while i < end {
            let mut node = c.lw(items.wrapping_add((i as u32) << 3)) as u32;
            while node != 0 {
                let state = c.lw(node.wrapping_add(NODE_STATE));
                if state != prev {
                    let layer = c.lw(node.wrapping_add(NODE_LAYER));
                    *pkt = lend_cursor(c, f.cell, *pkt, |c| {
                        call_full(
                            c,
                            EMIT_STATE_CHANGE,
                            [f.self_full, state, layer, f.cell_full, 0, 0, 0, 0],
                        )
                    })?;
                    prev = state;
                }
                let key = c.lw(node.wrapping_add(NODE_TEX_KEY)) as u32;
                let primary = key as u16 as i16 as i64 as u64;
                let secondary = (key >> 16) as u16 as i16 as i64 as u64;
                let this_index = index;
                index = index.wrapping_add(1);
                *pkt = lend_cursor(c, f.cell, *pkt, |c| {
                    call_full(
                        c,
                        BIND_TEXTURES,
                        [
                            f.tex_lane,
                            primary,
                            secondary,
                            sx(this_index),
                            f.cell_full,
                            f.path_full,
                            0,
                            0,
                        ],
                    )
                })?;
                let packet = c.lw(node.wrapping_add(NODE_PACKET));
                if packet != 0 {
                    c.sd(*pkt, (packet << 32) | TAG_CALL_PACKET);
                    c.sd((*pkt).wrapping_add(8), 0);
                    *pkt = (*pkt).wrapping_add(0x10);
                    let tail = (c.lw(node.wrapping_add(NODE_TAIL)) as u32) | UNCACHED_VIF;
                    c.sd(tail.wrapping_add(8), 0);
                    c.sd(tail, TAG_RET);
                }
                node = c.lw(node.wrapping_add(NODE_LINK)) as u32;
            }
            i += 1;
        }
        // The post pass after this pass (only the two split values; there is no third).
        if pass == 2 {
            break;
        }
        match split[pass] {
            6 => {
                f.for_each_view(c, pkt, RENDER_DEPTH_FOG)?;
                f.reset_after_post_pass(c, pkt, &mut prev)?;
            }
            9 => {
                c.sd(*pkt, TAG_END);
                c.sd((*pkt).wrapping_add(8), 0);
                *pkt = (*pkt).wrapping_add(0x10);
                let at = (c.lw(path) as u32) | UNCACHED_GIF;
                c.sd(at.wrapping_add(8), 0);
                c.sd(at, TAG_END);
                let moved = (c.lw(path) as u32).wrapping_add(0x10);
                c.sw(path, sx(moved));
                c.sw(out1, (*pkt & ADDR_MASK) as u64);
                let head = c.lw(path);
                c.sw(out2, head);
                f.for_each_view(c, pkt, RENDER_BLOOM)?;
                f.for_each_view(c, pkt, RENDER_COLOR_FILTER)?;
                f.reset_after_post_pass(c, pkt, &mut prev)?;
            }
            _ => {}
        }
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_ps2_graphics_man_render_frame(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_render_frame(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0036_3490,
    a_ps2_graphics_man_render_frame,
    "PS2GraphicsMan_RenderFrame",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, put_words};
    use crate::ssx3_ee;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `railmodifier_16`).
    const GATE: u32 = DATA + 0x2e20;
    const MAGIC: u32 = 0x5e22_0033;

    // This module's fixture range: DATA + 0x2f_0000 .. DATA + 0x30_0000.
    const BASE: u32 = DATA + 0x2f_0000;
    const THIS: u32 = BASE + 0x1_0000; // DeferMan (fields up to +0x6aff0: ends before STATES)
    const STATES: u32 = BASE + 0x8_0000;
    const NODES: u32 = BASE + 0x8_1000;
    const GS: u32 = BASE + 0x8_2000; // graphics manager (view count at +0x59c0)
    const TEX: u32 = BASE + 0x8_9000; // texture manager (fields up to +0x1f60)
    const RING: u32 = BASE + 0x8_b000;
    const PKT_ADDR: u32 = BASE + 0x8_c000;
    const OUT1: u32 = BASE + 0x8_c010;
    const OUT2: u32 = BASE + 0x8_c020;
    const PATH: u32 = BASE + 0x8_c030;
    const VIF_BUF: u32 = BASE + 0x9_0000;
    const GIF_BUF: u32 = BASE + 0x9_8000;
    const TAILS: u32 = BASE + 0xa_0000;

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    macro_rules! gated_fake {
        ($name:ident, $shard:ident, $generated:ident, $target:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::$shard::$generated);
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $target, ra);
            }
        };
    }

    gated_fake!(
        fake_build_buckets,
        s12,
        f_00362de8__generated,
        BUILD_BUCKETS
    );
    gated_fake!(fake_sort_buckets, s12, f_00364050__generated, SORT_BUCKETS);
    gated_fake!(
        fake_reset_usage,
        s12,
        f_003666f8__generated,
        RESET_USAGE_TABLE
    );
    gated_fake!(
        fake_set_mode,
        s12,
        f_0038f300__generated,
        SPR_STREAM_SET_MODE
    );
    gated_fake!(
        fake_invalidate,
        s13,
        f_00396128__generated,
        INVALIDATE_BOUND
    );
    gated_fake!(fake_nodes_to, s12, f_00365f68__generated, VRAM_NODES_TO_SPR);
    gated_fake!(
        fake_nodes_from,
        s12,
        f_00365fa8__generated,
        VRAM_NODES_FROM_SPR
    );
    gated_fake!(
        fake_default_state,
        s12,
        f_00364360__generated,
        EMIT_DEFAULT_STATE
    );
    gated_fake!(
        fake_state_change,
        s12,
        f_00363c20__generated,
        EMIT_STATE_CHANGE
    );
    gated_fake!(fake_bind, s12, f_00368660__generated, BIND_TEXTURES);
    gated_fake!(fake_depth_fog, s12, f_0036ac00__generated, RENDER_DEPTH_FOG);
    gated_fake!(fake_bloom, s12, f_0036c790__generated, RENDER_BLOOM);
    gated_fake!(
        fake_color_filter,
        s12,
        f_003904a0__generated,
        RENDER_COLOR_FILTER
    );

    fn arm(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
        macro_rules! install {
            ($shard:ident, $slot:ident, $fake:ident) => {
                hook(
                    addr_of_mut!(ssx3_ee::$shard::$slot),
                    $fake,
                    prev_cell($fake),
                );
            };
        }
        install!(s12, OVERRIDE_00362DE8, fake_build_buckets);
        install!(s12, OVERRIDE_00364050, fake_sort_buckets);
        install!(s12, OVERRIDE_003666F8, fake_reset_usage);
        install!(s12, OVERRIDE_0038F300, fake_set_mode);
        install!(s13, OVERRIDE_00396128, fake_invalidate);
        install!(s12, OVERRIDE_00365F68, fake_nodes_to);
        install!(s12, OVERRIDE_00365FA8, fake_nodes_from);
        install!(s12, OVERRIDE_00364360, fake_default_state);
        install!(s12, OVERRIDE_00363C20, fake_state_change);
        install!(s12, OVERRIDE_00368660, fake_bind);
        install!(s12, OVERRIDE_0036AC00, fake_depth_fog);
        install!(s12, OVERRIDE_0036C790, fake_bloom);
        install!(s12, OVERRIDE_003904A0, fake_color_filter);
        c.bus.write32(GATE, MAGIC);
    }

    fn old_render_frame(c: &mut Cpu) {
        ssx3_ee::s12::f_00363490__generated(c);
    }
    fn new_render_frame(c: &mut Cpu) {
        a_ps2_graphics_man_render_frame(c);
    }

    /// Branches: item counts 0 (early tail), 1..6, chains of 0..3 nodes (null item heads
    /// included), states shared between neighbours (no state change) and distinct, texture keys
    /// with negative and non-negative halves on both sides, nodes with and without packets,
    /// split tables whose passes pick `6` (depth fog), `9` (light glow, tint, phase split) and
    /// neither, view counts 0..3, binary-search bounds over mixed layers, `out1`/`out2` set by the
    /// `9` pass or left for the tail, and high-word patterns on the argument lanes. The cursor
    /// words are checked through the packets written and `pktAddr`/`path`/`out*` in RAM; the
    /// register-level callees are fakes, so the cursor each one gets lent is the logged `a2/t0`.
    #[test]
    fn ps2_graphics_man_render_frame_boundary() {
        fakes::boundary_mapped(
            old_render_frame,
            new_render_frame,
            240,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0036_3490, 0);
                c.pc = 0x0036_3490;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                arm(c);

                // The state records: layer in bits 5..9 of word 2, a spread of layers.
                for k in 0..4u32 {
                    let layer = [2u32, 5, 7, 11][k as usize];
                    let w2 = (r.next_u32() & !0x3e0) | (layer << 5);
                    put_words(
                        c,
                        STATES + 0x20 * k,
                        &[r.next_u32(), r.next_u32(), w2, r.next_u32()],
                    );
                }
                let count = if seed % 7 == 0 { 0 } else { 1 + (seed / 7) % 6 };
                c.bus.write32(THIS + DM_ITEM_COUNT, count);
                let mut node_at = NODES;
                for i in 0..count {
                    // Items in layer order (the search assumes sorted), chains of 0..3 nodes.
                    let chain = if (seed + i) % 5 == 0 {
                        0
                    } else {
                        1 + (seed + 3 * i) % 3
                    };
                    let mut head = 0u32;
                    for n in (0..chain).rev() {
                        let node = node_at;
                        node_at += 0x20;
                        let state_ix = ((i * 4 / count.max(1)) + (n & 1) * (seed % 2)).min(3);
                        let half = |r: &mut Rng, neg: bool| -> u32 {
                            if neg {
                                0x8000 | (r.next_u32() & 0x7fff)
                            } else {
                                r.next_u32() % 8
                            }
                        };
                        let key = half(&mut r, (seed + n) % 3 == 0)
                            | (half(&mut r, (seed / 3 + i) % 4 == 0) << 16);
                        c.bus.write32(node + NODE_STATE, STATES + 0x20 * state_ix);
                        c.bus.write32(node + NODE_TEX_KEY, key);
                        c.bus.write32(node + NODE_LAYER, r.next_u32() % 3);
                        c.bus.write32(
                            node + NODE_PACKET,
                            if (seed + n + i) % 3 == 0 {
                                0
                            } else {
                                0x0010_0000 + r.next_u32() % 0x1000 * 0x10
                            },
                        );
                        c.bus
                            .write32(node + NODE_TAIL, TAILS + 0x20 * ((i * 4 + n) % 16));
                        c.bus.write32(node + NODE_LINK, head);
                        head = node;
                    }
                    c.bus.write32(THIS + DM_ITEMS + 8 * i, head);
                }
                let split = match seed % 4 {
                    0 => [6u32, 9],
                    1 => [9, 6],
                    2 => [6, 6],
                    _ => [3, 99],
                };
                put_words(c, PASS_SPLIT_TYPES, &split);
                put_words(
                    c,
                    GS_STATE_DEFAULT,
                    &[
                        r.next_u32(),
                        r.next_u32(),
                        r.next_u32(),
                        r.next_u32(),
                        r.next_u32(),
                    ],
                );

                c.bus.write32(GAME_GP + GP_GRAPHICS_MAN, GS);
                c.bus.write32(GAME_GP + GP_SPR_RING, RING);
                c.bus.write32(RING, r.next_u32());
                c.bus.write32(GS + GFX_TEX_MAN, TEX);
                c.bus.write32(GS + GFX_VIEW_COUNT, (seed / 4) % 4);
                for off in [TEX_BOUND_0, TEX_BOUND_1, TEX_CLUT] {
                    c.bus.write32(TEX + off, r.next_u32());
                }
                fill(c, &mut r, VIF_BUF, 0x200 / 4);
                fill(c, &mut r, GIF_BUF, 0x200 / 4);
                fill(c, &mut r, TAILS, 0x200 / 4);
                // `*pktAddr` carries high bits the `| 0x30000000` keeps; `path` is a plain cursor.
                c.bus
                    .write32(PKT_ADDR, (VIF_BUF & ADDR_MASK) + 0x10 * (seed % 3));
                c.bus.write32(PATH, GIF_BUF + 0x10 * (seed % 4));
                c.bus.write32(OUT1, r.next_u32());
                c.bus.write32(OUT2, r.next_u32());

                c.g[A0][0] = if seed % 3 == 0 {
                    0xdead_beef_0000_0000 | THIS as u64
                } else {
                    THIS as u64
                };
                c.g[A1][0] = PKT_ADDR as u64;
                c.g[A2][0] = OUT1 as u64;
                c.g[A3][0] = if seed % 5 == 0 {
                    full64(&mut r) & 0xffff_ffff_0000_0000 | PATH as u64
                } else {
                    PATH as u64
                };
                c.g[T0][0] = OUT2 as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }
}
