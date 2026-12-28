//! `particle_28` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-particle-28`): the particle emitter draw pair
//! (`PS2GraphicsMan_DrawEmitter`, `PS2GraphicsMan_DrawDynamicEmitter`).
//!
//! The graphics manager, its draw-state stack, packet cursor, sprite stream and deferred draw
//! ring, and the particle position/velocity rings stay in guest RAM at their
//! original layouts, reached through the named offsets below. Calls into code that is still
//! register-level (`PS2GraphicsMan_UpdateViewMatrices`, `SprStream_BeginBlock`,
//! `SprStream_EndBlockAligned`) stay `gcall` calls by address so the call logs match the
//! generated twins'.
//!
//! Floats: the dynamic emitter's batch header step/time run on [`FpuF32`] (`cvt.s.w` and the two
//! `mul.s` operations in the old order). The ring entry copies keep the old unaligned qword
//! read/write pairs; the draw-state snapshot keeps its 0x14-byte read-before-write copy. Packet
//! and descriptor copies stay quadwise in the old read/write order.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the dead
//! guest stack scratch used to carry the batch header quad and the packet cursor, FPU/GPR
//! register leftovers, event back-edge delivery timing (native code charges no cycles, so the
//! 60 Hz boundary fixtures never make an event due; the old checks stay at the same back edges),
//! and stale argument lanes for callees that ignore them (`UpdateViewMatrices` ignores `a1`..;
//! `SprStream_EndBlockAligned` ignores `a3`). Kernel services: none. No function is held out of
//! `TYPED`.

use crate::abi::{arg, set_ret};
use crate::call::{Unwound, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::emitter::{PARTICLE_IN_DYNAMIC, read_dyn_emitter, read_particle_emitter};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `PS2GraphicsMan_UpdateViewMatrices(self)` (0x0037_d968).
const UPDATE_VIEW_MATRICES: u32 = 0x0037_d968;
/// `SprStream_BeginBlock(stream, buf, -1, 0)` (0x0038_f460).
const SPR_STREAM_BEGIN_BLOCK: u32 = 0x0038_f460;
/// `SprStream_EndBlockAligned(stream, end, 4)` (0x0038_f668).
const SPR_STREAM_END_BLOCK: u32 = 0x0038_f668;

// --- GP-relative globals. ---------------------------------------------------------------------

/// `D_004A4474`: the sprite-stream manager.
const GP_SPR_STREAM: u32 = 0x1384;
/// `D_004A44F8`: `DrawEmitter` disabled flag.
const GP_DRAW_EMITTER_DISABLED: u32 = 0x1408;
/// `D_004A44FC`: `DrawDynamicEmitter` disabled flag.
const GP_DRAW_DYNAMIC_EMITTER_DISABLED: u32 = 0x140c;

// --- cPS2GraphicsMan / render-state / ring layouts. --------------------------------------------

/// `cPS2GraphicsMan` fields.
const GM_STATE_TOP: u32 = 0x0e84;
const GM_RING: u32 = 0x18f0;
const GM_CURSOR: u32 = 0x5a00;
const GM_MATRICES_VALID: u32 = 0x6b90;

/// Render-state record fields.
const RS_WORD4: u32 = 0x04;
const RS_W2: u32 = 0x08;
const RS_W3: u32 = 0x0c;

/// `sPtRing` fields and entry layout.
const RING_COUNT: u32 = 0x00;
const RING_ENTRIES: u32 = 0x80;
const RING_KEY: u32 = 0x69cc0;
const RING_KEY_FLAGS: u32 = 0x69cc4;
const RING_CAPACITY: i64 = 2600;
const RING_ENTRY_STRIDE_SHIFT: u32 = 7;
const RING_ENTRY_BUF: u32 = 0x14;
const RING_ENTRY_NEXT: u32 = 0x18;
const RING_ENTRY_KEY: u32 = 0x1c;
const RING_ENTRY_FLAG: u32 = 0x1e;
const UNCACHED_ACCEL: u32 = 0x3000_0000;

/// `Emitter` fields read by the dynamic emitter draw (the fixtures place them by address).
#[cfg(test)]
const EMITTER_PARTICLE_COUNT: u32 = 0x20;
#[cfg(test)]
const EMITTER_RATE: u32 = 0x2c;
#[cfg(test)]
const EMITTER_CAPACITY: u32 = 0x178;
#[cfg(test)]
const EMITTER_CURSOR: u32 = 0x17c;
#[cfg(test)]
const EMITTER_POSITIONS: u32 = 0x1a0;
#[cfg(test)]
const EMITTER_VELOCITIES: u32 = 0x1a4;

/// Quad counts: one batch fills 64 particle quads.
const BATCH_QUADS: u32 = 64;
const QUAD_BYTES: u32 = 0x10;

/// Packet header constants (the old 64-bit shifts).
const EMITTER_BLOCK_KIND: u64 = 0x1000_0017;
const DYNAMIC_BLOCK_KIND: u64 = 0x1000_009a;
const EMITTER_BLOCK_TAG: u64 = 0xd82b_u64 << 47;
const DYNAMIC_BLOCK_TAG: u64 = 0xd931_u64 << 47;
const EMITTER_DATA_HEADER: u64 = 0x1400_0000_0000_0000;
const DYNAMIC_TAIL_HEADER: u64 = 0x1400_00a2_0000_0000;
const BLOCK_TAIL_TAG: u64 = 0x8800_u64 << 45;

/// Loop back-edge heads.
const EMITTER_COPY_HEAD: u32 = 0x0038_0650;
const DYNAMIC_LOOP_HEAD: u32 = 0x0038_0890;
const DYNAMIC_DESCRIPTOR_HEAD: u32 = 0x0038_0930;
const DYNAMIC_POSITIONS_HEAD: u32 = 0x0038_0a60;
const DYNAMIC_POSITIONS_WRAP_HEAD: u32 = 0x0038_0a98;
const DYNAMIC_POSITIONS_LAST_HEAD: u32 = 0x0038_0ac8;
const DYNAMIC_VELOCITIES_HEAD: u32 = 0x0038_0b08;
const DYNAMIC_VELOCITIES_WRAP_HEAD: u32 = 0x0038_0b40;
const DYNAMIC_VELOCITIES_LAST_HEAD: u32 = 0x0038_0b70;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn rd64u(c: &mut Cpu, a: u32) -> u64 {
    Addr(a).read_u64_unaligned(c)
}

#[inline]
fn wr64u(c: &mut Cpu, a: u32, v: u64) {
    Addr(a).write_u64_unaligned(c, v);
}

/// Signed 32-bit divide exactly as the old `div` (including its divisor-0 and `i32::MIN / -1`
/// results). Returns `(quotient, remainder)`.
fn sdiv(n: i32, d: i32) -> (i32, i32) {
    if d == 0 {
        (if n < 0 { 1 } else { -1 }, n)
    } else if n == i32::MIN && d == -1 {
        (i32::MIN, 0)
    } else {
        (n / d, n % d)
    }
}

/// A `CopyQuads` loop: read a quad, write it, advance both pointers by 16 until `dst == end`;
/// check the event at each back edge under `head`.
fn copy_quads(c: &mut Cpu, src: &mut u32, dst: &mut u32, end: u32, head: u32) {
    if *dst == end {
        return;
    }
    loop {
        let q = c.bus.read128(*src);
        c.bus.write128(*dst, q);
        *dst = dst.wrapping_add(QUAD_BYTES);
        let more = *dst != end;
        *src = src.wrapping_add(QUAD_BYTES);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, head);
        }
    }
}

/// A `CopyQuads` loop over the 21 descriptor quadwords of a typed emitter: write each into the
/// packet at `dst` (up to `end`), checking the event at each back edge under `head`.
fn copy_descriptor(c: &mut Cpu, quads: &[u128; 21], dst: &mut u32, end: u32, head: u32) {
    for q in quads {
        if *dst == end {
            return;
        }
        c.bus.write128(*dst, *q);
        *dst = dst.wrapping_add(QUAD_BYTES);
        if *dst != end && event_due(c) {
            deliver_event_here(c, head);
        }
    }
}

/// Append the current draw state and the two packet pointers to the deferred draw ring when the
/// ring count permits (the shared tail of both emitter draws, called after the caller has read
/// the ring, count and state pointer in its own order).
fn append_ring_entry(c: &mut Cpu, ring: u32, top: u32, pkt: u32, next: u32) {
    let w2 = rd32(c, top.wrapping_add(RS_W2));
    let key_flags = rd32(c, ring.wrapping_add(RING_KEY_FLAGS)) & 0x1f;
    let new_w2 = (w2 & 0xffff_ffe0) | key_flags;
    wr32(c, top.wrapping_add(RS_W2), new_w2);
    let count = rd32(c, ring.wrapping_add(RING_COUNT));
    let key = rd32(c, ring.wrapping_add(RING_KEY));
    let entries = ring.wrapping_add(RING_ENTRIES) | UNCACHED_ACCEL;
    let entry = count
        .wrapping_shl(RING_ENTRY_STRIDE_SHIFT)
        .wrapping_add(entries);
    wr32(c, ring.wrapping_add(RING_COUNT), count.wrapping_add(1));
    let q0 = rd64u(c, top);
    let q1 = rd64u(c, top.wrapping_add(8));
    let w10 = rd32(c, top.wrapping_add(0x10));
    wr64u(c, entry, q0);
    wr64u(c, entry.wrapping_add(8), q1);
    wr32(c, entry.wrapping_add(0x10), w10);
    wr32(c, entry.wrapping_add(RING_ENTRY_BUF), pkt);
    wr32(c, entry.wrapping_add(RING_ENTRY_NEXT), next);
    c.sh(entry.wrapping_add(RING_ENTRY_KEY), key as u64);
    c.sh(entry.wrapping_add(RING_ENTRY_FLAG), 0);
}

// --- PS2GraphicsMan_DrawEmitter (0x00380518). --------------------------------------------------

/// `void cPS2GraphicsMan_RenderParticleEmitter(PS2GraphicsMan* self, Emitter* emitter)`
/// (0x00380518): when the GP disabled flag is clear, duplicate the current draw-state record,
/// set its flags, open a sprite-stream block, write the emitter descriptor (21 quads) and a
/// fixed header pair, close the block, queue the draw-state snapshot in the deferred ring when
/// fewer than 2600 entries are queued, and retire the packet cursor and state pointer.
///
/// Returns the whole 64-bit `v0` the old epilogue leaves (`sx(flag)` when disabled, else
/// `sx(new cursor)`).
pub fn ps2_graphics_man_draw_emitter(c: &mut Cpu, gm: u32, emitter: u32) -> R<u32> {
    let gp = c.g[GP][0] as u32;
    let disabled = c.lw(gp.wrapping_add(GP_DRAW_EMITTER_DISABLED));
    if disabled != 0 {
        return Ok(disabled as u32);
    }

    // 'b_38066c: duplicate the current draw state at top + 0x14 (read all 0x14 bytes first).
    let top0 = rd32(c, gm.wrapping_add(GM_STATE_TOP));
    let q0 = rd64u(c, top0);
    let q1 = rd64u(c, top0.wrapping_add(8));
    let w10 = rd32(c, top0.wrapping_add(0x10));
    wr64u(c, top0.wrapping_add(0x14), q0);
    wr64u(c, top0.wrapping_add(0x1c), q1);
    wr32(c, top0.wrapping_add(0x24), w10);

    let a1 = rd32(c, gm.wrapping_add(GM_STATE_TOP));
    let stream = rd32(c, gp.wrapping_add(GP_SPR_STREAM));
    let new_top = a1.wrapping_add(0x14);
    wr32(c, gm.wrapping_add(GM_STATE_TOP), new_top);
    let v0 = rd32(c, a1.wrapping_add(0x14));
    wr32(c, a1.wrapping_add(0x14), (v0 & 0xffff_fc3f) | 0x100);
    let t = rd32(c, gm.wrapping_add(GM_STATE_TOP));
    let w3 = rd32(c, t.wrapping_add(RS_W3)) & 0xc000_0000;
    wr32(c, t.wrapping_add(RS_W3), w3);
    let t = rd32(c, gm.wrapping_add(GM_STATE_TOP));
    let w4 = (rd32(c, t.wrapping_add(RS_WORD4)) & 0xffff_fffc) | 2;
    wr32(c, t.wrapping_add(RS_WORD4), w4);
    let t = rd32(c, gm.wrapping_add(GM_STATE_TOP));
    let w2a = rd32(c, t.wrapping_add(RS_W2)) & 0xe000_03ff;
    wr32(c, t.wrapping_add(RS_W2), w2a);
    let t = rd32(c, gm.wrapping_add(GM_STATE_TOP));
    let w2b = (rd32(c, t.wrapping_add(RS_W2)) & 0xffff_fc1f) | 0xe0;
    wr32(c, t.wrapping_add(RS_W2), w2b);

    let pkt = rd32(c, gm.wrapping_add(GM_CURSOR));
    let block = gcall(c, SPR_STREAM_BEGIN_BLOCK, [stream, pkt, 0xffff_ffff, 0])?;

    // Block header and the emitter descriptor (21 quads from emitter + 0).
    c.sd(block, EMITTER_BLOCK_KIND);
    c.sd(block.wrapping_add(8), 0);
    c.sd(block.wrapping_add(0x10), 0);
    c.sd(block.wrapping_add(0x18), EMITTER_BLOCK_TAG);
    let quads = read_particle_emitter(c, emitter, |p| p.qwords());
    let mut dst = block.wrapping_add(0x20);
    let desc_end = block.wrapping_add(0x170);
    copy_descriptor(c, &quads, &mut dst, desc_end, EMITTER_COPY_HEAD);

    // The fixed two-qword data header at the end of the descriptor.
    let data_end = dst;
    c.sd(data_end, EMITTER_DATA_HEADER);
    c.sd(data_end.wrapping_add(8), BLOCK_TAIL_TAG);
    let stream_end = rd32(c, gp.wrapping_add(GP_SPR_STREAM));
    let end_block = data_end.wrapping_add(0x10);
    let next = gcall(c, SPR_STREAM_END_BLOCK, [stream_end, end_block, 4])?;

    let valid = rd32(c, gm.wrapping_add(GM_MATRICES_VALID));
    wr32(c, gm.wrapping_add(GM_CURSOR), next);
    if valid == 0 {
        gcall(c, UPDATE_VIEW_MATRICES, [gm])?;
    }

    let ring = rd32(c, gm.wrapping_add(GM_RING));
    let cursor = rd32(c, gm.wrapping_add(GM_CURSOR));
    let count = c.lw(ring.wrapping_add(RING_COUNT));
    let full = !((count as i64) < RING_CAPACITY);
    let top = rd32(c, gm.wrapping_add(GM_STATE_TOP));
    if !full {
        append_ring_entry(c, ring, top, pkt, cursor);
    }

    let cursor_now = rd32(c, gm.wrapping_add(GM_CURSOR));
    let top_now = rd32(c, gm.wrapping_add(GM_STATE_TOP));
    let new_cursor = cursor_now.wrapping_add(0x10);
    let restored_top = top_now.wrapping_sub(0x14);
    wr32(c, gm.wrapping_add(GM_CURSOR), new_cursor);
    wr32(c, gm.wrapping_add(GM_STATE_TOP), restored_top);
    Ok(new_cursor)
}

// --- PS2GraphicsMan_DrawDynamicEmitter (0x003807a0). -------------------------------------------

/// `void cPS2GraphicsMan_RenderDynamicParticleEmitter(PS2GraphicsMan* self, Emitter* emitter)`
/// (0x003807a0): when the GP disabled flag is clear, set the draw-state masks, refresh the view
/// matrices if invalid, then draw the emitter ring in batches of 64 sub-emitters. Each batch
/// opens a stream block, writes its descriptor, header quad and positions/velocities quads (with
/// ring wrap-around, padding and one last quad), closes the block, queues the ring snapshot when
/// the defer ring has room, and advances the packet cursor by 0x10. Finally clears the masks.
///
/// Returns the whole 64-bit `v0` the old epilogue leaves (`sx(flag)` when disabled, else
/// `sx(word & 0xc0000000)` of the draw state's word at +0xc).
pub fn ps2_graphics_man_draw_dynamic_emitter(c: &mut Cpu, gm: u32, emitter: u32) -> R<u32> {
    let gp = c.g[GP][0] as u32;
    let disabled = c.lw(gp.wrapping_add(GP_DRAW_DYNAMIC_EMITTER_DISABLED));
    if disabled != 0 {
        return Ok(disabled as u32);
    }

    // 'b_380820: set the draw-state masks and refresh the matrices if invalid.
    let top = rd32(c, gm.wrapping_add(GM_STATE_TOP));
    let w0 = (rd32(c, top) & 0xffff_fc3f) | 0x100;
    wr32(c, top, w0);
    let top = rd32(c, gm.wrapping_add(GM_STATE_TOP));
    let wc = rd32(c, top.wrapping_add(RS_W3)) & 0xc000_0000;
    wr32(c, top.wrapping_add(RS_W3), wc);
    if c.lw(gm.wrapping_add(GM_MATRICES_VALID)) == 0 {
        gcall(c, UPDATE_VIEW_MATRICES, [gm])?;
    }

    // 'b_380844: step and batch count.
    let size_init = read_dyn_emitter(c, emitter, |d| d.num_sub_emitters) as u32;
    let num_particles = read_particle_emitter(c, emitter.wrapping_add(PARTICLE_IN_DYNAMIC), |p| {
        p.num_particles
    });
    let (q, _rem) = sdiv(num_particles, size_init as i32);
    let v0_base = if (size_init as i32) >= 0 {
        size_init
    } else {
        size_init.wrapping_add(0x3f)
    };
    let shifted = ((v0_base as i32) >> 6) as u32;
    let batches = shifted.wrapping_add(1);
    let step = FpuF32::from_i32(q);
    let quotient_word = q as u32;

    let mut index: u32 = 0;
    let mut done: u32 = 0;

    if (batches as i32) > 0 {
        loop {
            // --- One batch (0x380890..0x380c88). ---
            let pkt_start = rd32(c, gm.wrapping_add(GM_CURSOR));
            let stream = rd32(c, gp.wrapping_add(GP_SPR_STREAM));
            let next_index = index.wrapping_add(1);
            let block = gcall(
                c,
                SPR_STREAM_BEGIN_BLOCK,
                [stream, pkt_start, 0xffff_ffff, 0],
            )?;

            // Block header.
            c.sd(block, DYNAMIC_BLOCK_KIND);
            let idx_shift = index.wrapping_shl(6);
            let batch_float = FpuF32::from_i32(idx_shift as i32);
            c.sd(block.wrapping_add(8), 0);
            c.sd(block.wrapping_add(0x10), 0);
            c.sd(block.wrapping_add(0x18), DYNAMIC_BLOCK_TAG);

            // Header quad values: remaining count, step quotient, step and batch time.
            let (quads, rate) =
                read_particle_emitter(c, emitter.wrapping_add(PARTICLE_IN_DYNAMIC), |p| {
                    (p.qwords(), FpuF32(p.time_step.to_bits()))
                });
            let (size_now, ring_cursor, positions, velocities) =
                read_dyn_emitter(c, emitter, |d| {
                    (
                        d.num_sub_emitters as u32,
                        d.sub_emitter_id as u32,
                        d.positions,
                        d.velocities,
                    )
                });
            let remaining = size_now.wrapping_sub(done);
            let time = (step * batch_float) * rate;
            let count1 = if (remaining as i32) < 65 {
                remaining
            } else {
                BATCH_QUADS
            };

            // Descriptor: 21 quads from emitter + 0x20 into block + 0x20..+0x170.
            let mut dst = block.wrapping_add(0x20);
            let desc_end = block.wrapping_add(0x170);
            copy_descriptor(c, &quads, &mut dst, desc_end, DYNAMIC_DESCRIPTOR_HEAD);

            // Header quad at block + 0x170 (was copied from the old guest stack scratch).
            let header_lo = (count1 as u64) | ((quotient_word as u64) << 32);
            let header_hi = (step.0 as u64) | ((time.0 as u64) << 32);
            let header_q = (header_lo as u128) | ((header_hi as u128) << 64);
            c.bus.write128(dst, header_q);
            let mut p = dst.wrapping_add(0x10);

            // Ring bookkeeping.
            let size = size_now;
            let cursor_plus1 = ring_cursor.wrapping_add(1);
            let div1_n = done.wrapping_add(cursor_plus1);
            let (_q1, r1) = sdiv(div1_n as i32, size as i32);
            let rem1 = r1 as u32;
            let done_after = done.wrapping_add(count1);
            done = done_after;
            let not_last = (done_after as i32) < (size as i32);

            let v1 = rem1.wrapping_add(count1);
            let a0 = size.wrapping_sub(rem1);
            let t2_raw = v1.wrapping_sub(size);
            let t0_raw = v1.wrapping_sub(rem1);
            let over = if (t2_raw as i32) < 0 { 0 } else { t2_raw };
            let first = if (a0 as i32) < (t0_raw as i32) {
                a0
            } else {
                t0_raw
            };
            let pad = BATCH_QUADS.wrapping_sub(over).wrapping_sub(first);

            // The two ring indices: start rem1 from the old `done`, end rem2 from the new `done`
            // (the old body uses `done - 1` in the final-batch branch).
            let (pos_base, last_vel_src, last_pos_src) = if not_last {
                let div2_n = done_after.wrapping_add(cursor_plus1);
                let (_q2, r2) = sdiv(div2_n as i32, size as i32);
                let rem2_off = (r2 as u32).wrapping_shl(4);
                let (pos, vel) = (positions, velocities);
                (pos, vel.wrapping_add(rem2_off), pos.wrapping_add(rem2_off))
            } else {
                let div2_n = done_after.wrapping_sub(1).wrapping_add(cursor_plus1);
                let vel = velocities;
                let (_q2, r2) = sdiv(div2_n as i32, size as i32);
                let pos = positions;
                let rem2_off = (r2 as u32).wrapping_shl(4);
                (pos, vel.wrapping_add(rem2_off), pos.wrapping_add(rem2_off))
            };

            let start_off = rem1.wrapping_shl(4);
            let first_bytes = first.wrapping_shl(4);
            let pad_bytes = pad.wrapping_shl(4);

            // positions[rem1 .. rem1 + first]
            let mut src = pos_base.wrapping_add(start_off);
            let mut dst = p;
            let end = p.wrapping_add(first_bytes);
            copy_quads(c, &mut src, &mut dst, end, DYNAMIC_POSITIONS_HEAD);
            p = dst;

            // positions[0 .. over]
            if (over as i32) > 0 {
                let wrap_base = positions;
                let wrap_end = p.wrapping_add(over.wrapping_shl(4));
                let mut src = wrap_base;
                let mut dst = p;
                copy_quads(c, &mut src, &mut dst, wrap_end, DYNAMIC_POSITIONS_WRAP_HEAD);
                p = dst;
            }

            // last position quad from positions + rem2*16
            let last_end = p.wrapping_add(QUAD_BYTES);
            let mut src = last_pos_src;
            let mut dst = p;
            copy_quads(c, &mut src, &mut dst, last_end, DYNAMIC_POSITIONS_LAST_HEAD);
            p = dst;

            // velocities[rem1 .. rem1 + first], after the padding
            let vel_base = velocities;
            let vel_start = vel_base.wrapping_add(start_off);
            let vel_dest = p.wrapping_add(pad_bytes);
            let vel_end = vel_dest.wrapping_add(first_bytes);
            let mut src = vel_start;
            let mut dst = vel_dest;
            copy_quads(c, &mut src, &mut dst, vel_end, DYNAMIC_VELOCITIES_HEAD);
            p = dst;

            // velocities[0 .. over]
            if (over as i32) > 0 {
                let wrap_base = velocities;
                let wrap_end = p.wrapping_add(over.wrapping_shl(4));
                let mut src = wrap_base;
                let mut dst = p;
                copy_quads(
                    c,
                    &mut src,
                    &mut dst,
                    wrap_end,
                    DYNAMIC_VELOCITIES_WRAP_HEAD,
                );
                p = dst;
            }

            // last velocity quad from velocities + rem2*16
            let last_vel_end = p.wrapping_add(QUAD_BYTES);
            let mut src = last_vel_src;
            let mut dst = p;
            copy_quads(
                c,
                &mut src,
                &mut dst,
                last_vel_end,
                DYNAMIC_VELOCITIES_LAST_HEAD,
            );
            p = dst;

            // Tail packet (after the padding), close the block and advance the cursor.
            let tail_dest = p.wrapping_add(pad_bytes);
            c.sd(tail_dest, DYNAMIC_TAIL_HEADER);
            c.sd(tail_dest.wrapping_add(8), BLOCK_TAIL_TAG);
            let stream_end = rd32(c, gp.wrapping_add(GP_SPR_STREAM));
            let end_block = tail_dest.wrapping_add(0x10);
            let next = gcall(c, SPR_STREAM_END_BLOCK, [stream_end, end_block, 4])?;

            let ring = rd32(c, gm.wrapping_add(GM_RING));
            wr32(c, gm.wrapping_add(GM_CURSOR), next);
            let count = c.lw(ring.wrapping_add(RING_COUNT));
            let full = !((count as i64) < RING_CAPACITY);
            let top_now = rd32(c, gm.wrapping_add(GM_STATE_TOP));
            if !full {
                append_ring_entry(c, ring, top_now, pkt_start, next);
            }

            let cursor_now = rd32(c, gm.wrapping_add(GM_CURSOR));
            index = next_index;
            let more = (index as i32) < (batches as i32);
            let cursor_next = cursor_now.wrapping_add(0x10);
            wr32(c, gm.wrapping_add(GM_CURSOR), cursor_next);
            if more {
                if event_due(c) {
                    deliver_event_here(c, DYNAMIC_LOOP_HEAD);
                }
                continue;
            }
            break;
        }
    }

    // Clear the draw-state bit groups again (and leave the masked word in v0).
    let top = rd32(c, gm.wrapping_add(GM_STATE_TOP));
    let w0 = rd32(c, top) & 0xffff_fc3f;
    wr32(c, top, w0);
    let top = rd32(c, gm.wrapping_add(GM_STATE_TOP));
    let result = rd32(c, top.wrapping_add(RS_W3)) & 0xc000_0000;
    wr32(c, top.wrapping_add(RS_W3), result);
    Ok(result)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ps2_graphics_man_draw_emitter(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_draw_emitter(c, arg(c, 0), arg(c, 1));
    done_u32(c, ra, r);
}

fn a_ps2_graphics_man_draw_dynamic_emitter(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_draw_dynamic_emitter(c, arg(c, 0), arg(c, 1));
    done_u32(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0038_0518,
        a_ps2_graphics_man_draw_emitter,
        "PS2GraphicsMan_DrawEmitter",
    ),
    (
        0x0038_07a0,
        a_ps2_graphics_man_draw_dynamic_emitter,
        "PS2GraphicsMan_DrawDynamicEmitter",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `particle_28`).
    const GATE: u32 = DATA + 0x3a50;
    const MAGIC: u32 = 0x5e25_0036;
    const UNWIND_PC: u32 = 0xdead_ff00;

    /// This module's private fixture range: `DATA + 0x144_0000 .. DATA + 0x148_0000`. The
    /// deferred ring's key words sit at +0x69cc0/+0x69cc4 past the nominal 0x40000-byte window
    /// (the ring layout is 0x69cc8 bytes), below this machine's stack window.
    const F: u32 = DATA + 0x144_0000;
    const RESULT: u32 = F;
    const CTRL: u32 = F + 0x100;
    const GM: u32 = F + 0x1000;
    const RS: u32 = F + 0x2000;
    const EMITTER: u32 = F + 0x4000;
    const RING: u32 = F + 0x8000;
    const POS: u32 = F + 0x10000;
    const VEL: u32 = F + 0x12000;
    const BLK: u32 = F + 0x18000;
    const STREAM: u32 = F + 0x21000;
    const PKT: u32 = F + 0x22000;
    const NEXT: u32 = F + 0x24000;

    const CTRL_BEGIN: u32 = CTRL + 0x00;
    const CTRL_END: u32 = CTRL + 0x04;
    const CTRL_UPDATE: u32 = CTRL + 0x08;
    const CTRL_UNWIND_UPDATE: u32 = CTRL + 0x0c;
    const CTRL_UNWIND_BEGIN: u32 = CTRL + 0x10;
    const CTRL_UNWIND_END: u32 = CTRL + 0x14;

    const ENTRY_EMITTER: u32 = 0x0038_0518;
    const ENTRY_DYNAMIC: u32 = 0x0038_07a0;

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    /// Gated `PS2GraphicsMan_UpdateViewMatrices` fake; leaves `v0 = 0`.
    fn fake_update(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_update),
                ssx3_ee::s12::f_0037d968__generated,
            );
        }
        let n = c.bus.read32(CTRL_UPDATE).wrapping_add(1);
        c.bus.write32(CTRL_UPDATE, n);
        c.g[V0][0] = 0;
        if c.bus.read32(CTRL_UNWIND_UPDATE) == n {
            c.pc = UNWIND_PC;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    /// Gated `SprStream_BeginBlock` fake; hands out a rotating block pointer in the fixture.
    fn fake_begin(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_begin),
                ssx3_ee::s12::f_0038f460__generated,
            );
        }
        let n = c.bus.read32(CTRL_BEGIN).wrapping_add(1);
        c.bus.write32(CTRL_BEGIN, n);
        let block = BLK + 0x2000 * ((n - 1) % 4);
        c.g[V0][0] = block as u64;
        if c.bus.read32(CTRL_UNWIND_BEGIN) == n {
            c.pc = UNWIND_PC;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    /// Gated `SprStream_EndBlockAligned` fake; returns a rotating next pointer in the fixture.
    fn fake_end(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_end), ssx3_ee::s12::f_0038f668__generated);
        }
        let n = c.bus.read32(CTRL_END).wrapping_add(1);
        c.bus.write32(CTRL_END, n);
        let next = NEXT + 0x100 * ((n - 1) % 8);
        c.g[V0][0] = next as u64;
        if c.bus.read32(CTRL_UNWIND_END) == n {
            c.pc = UNWIND_PC;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0037D968),
                fake_update,
                prev_cell(fake_update),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038F460),
                fake_begin,
                prev_cell(fake_begin),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038F668),
                fake_end,
                prev_cell(fake_end),
            );
        });
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.g[GP][0] = GAME_GP as u64;
        c.bus.write32(GATE, MAGIC);
        c.bus.write64(RESULT, 0);
        for off in (0..0x30u32).step_by(4) {
            c.bus.write32(CTRL + off, 0);
        }
        c.bus.write32(CTRL_UNWIND_UPDATE, u32::MAX);
        c.bus.write32(CTRL_UNWIND_BEGIN, u32::MAX);
        c.bus.write32(CTRL_UNWIND_END, u32::MAX);
        c.bus.write32(GM + GM_STATE_TOP, RS);
        c.bus.write32(GM + GM_RING, RING);
        c.bus.write32(GM + GM_CURSOR, PKT + (r.next_u32() & 0xff0));
        fill(c, &mut r, RS, 0x100 / 4);
        fill(c, &mut r, EMITTER, 0x200 / 4);
        fill(c, &mut r, POS, 0x1000 / 4);
        fill(c, &mut r, VEL, 0x1000 / 4);
        fill(c, &mut r, RING + RING_ENTRIES, 0x400 / 4);
        c.bus.write32(RING + RING_KEY, r.next_u32());
        c.bus.write32(RING + RING_KEY_FLAGS, r.next_u32());
        c.bus.write32(GAME_GP + GP_SPR_STREAM, STREAM);
        r
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    // --- PS2GraphicsMan_DrawEmitter. -----------------------------------------------------------

    /// Branches reached over the 240 seeds: disabled flag nonzero (no writes, returns the flag)
    /// and zero; matrices-valid flag zero (calls `PS2GraphicsMan_UpdateViewMatrices`) and nonzero;
    /// ring count below 2600 (appends an entry) and 2600..2602 (skips it); draw state at four
    /// 4-byte-aligned offsets; unwinds in the matrix call and in both stream calls. The copy loop
    /// back edge never delivers at 60 Hz (native code charges no cycles).
    #[test]
    fn ps2_graphics_man_draw_emitter_boundary() {
        install_fakes();
        fakes::boundary(old_emitter, new_emitter, 240, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_EMITTER);
            let disabled = seed % 8 == 0;
            let valid = (seed / 8) % 2 == 1;
            let full = (seed / 16) % 2 == 1;
            let top = RS + 4 * (seed % 4);

            c.bus
                .write32(GAME_GP + GP_DRAW_EMITTER_DISABLED, disabled as u32);
            c.bus.write32(GM + GM_STATE_TOP, top);
            c.bus.write32(GM + GM_MATRICES_VALID, valid as u32);
            c.bus.write32(GM + GM_CURSOR, PKT + 8 * (seed % 8));
            let count = if full {
                2600 + seed % 3
            } else {
                (seed / 32) % 4
            };
            c.bus.write32(RING + RING_COUNT, count);
            fill(c, &mut r, top, 0x40 / 4);

            if seed % 32 == 5 {
                c.bus.write32(CTRL_UNWIND_UPDATE, 1);
            }
            if seed % 32 == 6 {
                c.bus.write32(CTRL_UNWIND_BEGIN, 1);
            }
            if seed % 32 == 7 {
                c.bus.write32(CTRL_UNWIND_END, 1);
            }

            let high = |r: &mut Rng, seed: u32, a: u32| -> u64 {
                let hi = match seed % 4 {
                    0 => 0,
                    1 => 0xdead_beef_0000_0000,
                    2 => 0xffff_ffff_0000_0000,
                    _ => full64(r) & 0xffff_ffff_0000_0000,
                };
                hi | a as u64
            };
            c.g[A0][0] = high(&mut r, seed, GM);
            c.g[A1][0] = high(&mut r, seed + 1, EMITTER);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- PS2GraphicsMan_DrawDynamicEmitter. ----------------------------------------------------

    const SIZES: [i32; 12] = [1, 5, 63, 64, 65, 127, 128, 129, 200, -100, 70, 33];

    /// Branches reached over the 320 seeds: disabled flag nonzero and zero; matrices-valid flag
    /// zero (calls `UpdateViewMatrices`) and nonzero; ring capacities 1, 5, 33, 63, 64, 65, 70,
    /// 127, 128, 129, 200 (one to four batches, multi-batch and final-batch arms) and -100 (no
    /// batches); ring count below 2600 (appends) and 2600..2602 (skips); ring-cursor modes
    /// producing both the `first = count1` and `first = capacity - rem1` clamp arms, overflow
    /// (`over > 0`, wrap copy) and no-overflow arms, and the non-last and final-batch index
    /// branches; all six copy loops plus the descriptor and single-quad copies; unwinds in the
    /// matrix call and in both stream calls. Loop back edges never deliver at 60 Hz (native code
    /// charges no cycles).
    #[test]
    fn ps2_graphics_man_draw_dynamic_emitter_boundary() {
        install_fakes();
        fakes::boundary(old_dynamic, new_dynamic, 320, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_DYNAMIC);
            let disabled = seed % 16 == 0;
            let valid = (seed / 16) % 2 == 1;
            let full = (seed / 32) % 2 == 1;
            let size = SIZES[((seed / 4) % 12) as usize];
            let cursor_mode = seed % 4;

            c.bus
                .write32(GAME_GP + GP_DRAW_DYNAMIC_EMITTER_DISABLED, disabled as u32);
            c.bus.write32(GM + GM_STATE_TOP, RS);
            c.bus.write32(GM + GM_MATRICES_VALID, valid as u32);
            c.bus.write32(GM + GM_CURSOR, PKT + 8 * (seed % 8));
            let count = if full {
                2600 + seed % 3
            } else {
                (seed / 64) % 4
            };
            c.bus.write32(RING + RING_COUNT, count);

            let num = if seed % 13 == 0 {
                0
            } else {
                r.next_u32() % 10000
            };
            c.bus.write32(EMITTER + EMITTER_PARTICLE_COUNT, num);
            c.bus.write32(
                EMITTER + EMITTER_RATE,
                (1.0f32 + (seed % 5) as f32).to_bits(),
            );
            c.bus.write32(EMITTER + EMITTER_CAPACITY, size as u32);
            let ring_cursor = if size > 0 {
                match cursor_mode {
                    0 => 0,
                    1 => (size as u32).saturating_sub(10),
                    2 => (size as u32).saturating_sub(1),
                    _ => r.next_u32() % 300,
                }
            } else {
                r.next_u32() % 300
            };
            c.bus.write32(EMITTER + EMITTER_CURSOR, ring_cursor);
            c.bus.write32(EMITTER + EMITTER_POSITIONS, POS);
            c.bus.write32(EMITTER + EMITTER_VELOCITIES, VEL);

            if seed % 37 == 5 {
                c.bus.write32(CTRL_UNWIND_UPDATE, 1);
            }
            if seed % 41 == 6 {
                c.bus.write32(CTRL_UNWIND_BEGIN, 1);
            }
            if seed % 43 == 7 {
                c.bus.write32(CTRL_UNWIND_END, 1);
            }

            let high = |r: &mut Rng, seed: u32, a: u32| -> u64 {
                let hi = match seed % 4 {
                    0 => 0,
                    1 => 0xdead_beef_0000_0000,
                    2 => 0xffff_ffff_0000_0000,
                    _ => full64(r) & 0xffff_ffff_0000_0000,
                };
                hi | a as u64
            };
            c.g[A0][0] = high(&mut r, seed, GM);
            c.g[A1][0] = high(&mut r, seed + 1, EMITTER);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    pair!(
        old_emitter,
        new_emitter,
        ssx3_ee::s12::f_00380518__generated,
        a_ps2_graphics_man_draw_emitter
    );
    pair!(
        old_dynamic,
        new_dynamic,
        ssx3_ee::s12::f_003807a0__generated,
        a_ps2_graphics_man_draw_dynamic_emitter
    );
}
