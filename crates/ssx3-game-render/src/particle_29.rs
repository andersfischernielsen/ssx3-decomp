//! `particle_29` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-particle-29`): the `mEmitter` particle-ring renderer
//! (`PS2GraphicsMan_DrawMEmitter`) and the trail matrix packet renderer
//! (`PS2GraphicsMan_v85`).
//!
//! The graphics manager, render-state stack, sprite stream, deferred draw ring, `mEmitter` ring
//! object and its position/colour buffers, and the trail's matrix packet stay in guest RAM at
//! their original layouts, reached through the named offsets below. Calls into code that is still
//! register-level (`PS2GraphicsMan_UpdateViewMatrices`, `SprStream_BeginBlock`,
//! `SprStream_EndBlockAligned`) stay by-address calls with whole 64-bit argument lanes, so the
//! call logs match the generated twins'.
//!
//! Floats: `PS2GraphicsMan_DrawMEmitter` computes the segment header `fstep`/`v` on [`FpuF32`] in
//! the old `cvt.s.w`/`mul.s` order. `PS2GraphicsMan_v85` multiplies the two matrices through the
//! old VU0 `mula`/`madda`/`madda`/`madd` row combination on [`VuF32`] and publishes the final
//! VF1..VF15 and ACC leftovers through `vu0_scratch`. The unaligned qword snapshot copies keep the
//! old `ldl`/`ldr` and `sdl`/`sdr` behavior through [`Addr`].
//!
//! The `EA_MemCopy` calls in `PS2GraphicsMan_DrawMEmitter` copy into the old stack `cols[44]`
//! buffer, which is then copied to the packet. They are folded into native byte copies here (no
//! legacy scratch is lent); the boundary maps those old call records away. The old stack buffer's
//! unwritten tail is uninitialised garbage there and zero in the native local buffer (the fixture
//! zeroes the stack window).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale argument
//! registers for callees that ignore them, FPU register leftovers, the `l_381128` empty counted
//! loop, event back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary
//! fixtures never make an event due; the old event checks stay at the same back edges), and stale
//! VU0 leftovers other than the VF/ACC values `PS2GraphicsMan_v85` writes. Kernel services: none.
//! No function is held out of `TYPED`.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::ps2f::{FpuF32, Vec4, VuF32, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::emitter::{
    PARTICLE_IN_DYNAMIC, read_colour_emitter, read_dyn_emitter, read_particle_emitter,
};

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

/// `PS2GraphicsMan_UpdateViewMatrices(self)` (0x0037_d968).
const UPDATE_VIEW_MATRICES: u32 = 0x0037_d968;
/// `SprStream_BeginBlock(stream, buf, -1, 0)` (0x0038_f460).
const SPR_STREAM_BEGIN_BLOCK: u32 = 0x0038_f460;
/// `SprStream_EndBlockAligned(stream, pend, 4)` (0x0038_f668).
const SPR_STREAM_END_BLOCK: u32 = 0x0038_f668;

// --- Guest layouts and constants. --------------------------------------------------------------

/// `gp + 0x140c` (`D_004A44FC`): nonzero stops the `mEmitter` draw.
const GP_MEMITTER_STOP: u32 = 0x140c;
/// `gp + 0x1384` (`D_004A4474`): the sprite-stream manager.
const GP_SPR_STREAM: u32 = 0x1384;

/// `cPS2GraphicsMan` fields.
const GM_TOP: u32 = 0x0e84;
const GM_RING: u32 = 0x18f0;
const GM_VIEW_MATRIX: u32 = 0x5860;
const GM_CURSOR: u32 = 0x5a00;
const GM_MATRICES_VALID: u32 = 0x6b90;

/// `sPtRenderState` fields.
const STATE_F0: u32 = 0x00;
const STATE_F4: u32 = 0x04;
const STATE_F8: u32 = 0x08;
const STATE_FC: u32 = 0x0c;
const STATE_TEX_WORD: u32 = 0x10;

/// `sPtRing` / `sPtRingEnt` layout.
const RING_COUNT: u32 = 0x00;
const RING_ENTS: u32 = 0x80;
const RING_KEY: u32 = 0x69cc0;
const RING_KEY_FLAGS: u32 = 0x69cc4;
const RING_MAX_ENTRIES: i64 = 2600;
const UNCACHED_ACCEL: u32 = 0x3000_0000;

/// `sTrail_0CE0` (the dynamic emitter) fields, for the fixtures: the code reads them through
/// `DynEmitter`, `ParticleEmitter` and `ColourEmitter`.
#[cfg(test)]
const MITTER_SCALE: u32 = 0x2c;
#[cfg(test)]
const MITTER_COUNT: u32 = 0x178;
#[cfg(test)]
const MITTER_HEAD: u32 = 0x17c;
#[cfg(test)]
const MITTER_POS_A: u32 = 0x1a0;
#[cfg(test)]
const MITTER_POS_B: u32 = 0x1a4;
#[cfg(test)]
const MITTER_ALT: u32 = 0x200;
#[cfg(test)]
const MITTER_COLS: u32 = 0x204;

/// Segment header fields and the fixed 44-quad slot layout.
const HDR_QUADS: u32 = 0x150; // 0x15 quads of trail quads
const HDR_OFFSET: u32 = 0x20 + HDR_QUADS;
const SEG_MAX: i32 = 0x2b; // 43
const SEG_LIMIT: i64 = 44; // `< 44` keeps count - done, else 43
const COLS_BYTES: usize = 0xb0; // 11 quads = 44 four-byte colours
const COLS_QUADS: usize = 11;
const PACKET_HEADER: u32 = 0x20;

/// `sPtMatPacket` fields.
const TRAIL_Q_QUADS: i32 = 5;
const TRAIL_MATRIX: u32 = 0x50;
const TRAIL_MATRIX_QUADS: usize = 4;
const TRAIL_V0_OFFSET: u32 = 0x60;
const TRAIL_V1_OFFSET: u32 = 0x70;
const TRAIL_Q_OFFSET: u32 = 0x80;
const TRAIL_TAG_OFFSET: u32 = 0xd0;
const TRAIL_PEND_OFFSET: u32 = 0xe0;

/// Loop back-edge heads (event delivery points in the generated bodies).
const ME_QP_COPY_HEAD: u32 = 0x0038_0e88;
const ME_A_FIRST_HEAD: u32 = 0x0038_0fc0;
const ME_A_OVER_HEAD: u32 = 0x0038_0ff8;
const ME_A_LAST_HEAD: u32 = 0x0038_1028;
const ME_B_FIRST_HEAD: u32 = 0x0038_1068;
const ME_B_OVER_HEAD: u32 = 0x0038_10a0;
const ME_B_LAST_HEAD: u32 = 0x0038_10d0;
const ME_COLS_HEAD: u32 = 0x0038_1190;
const ME_LOOP_HEAD: u32 = 0x0038_0dd8;
const TRAIL_MATRIX_HEAD: u32 = 0x0038_14d8;
const TRAIL_Q_HEAD: u32 = 0x0038_1568;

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

/// `div` with the PS2 division semantics (including divide-by-zero and `i32::MIN / -1`).
fn ps2_div(n: i32, d: i32) -> (i32, i32) {
    if d == 0 {
        (if n < 0 { 1 } else { -1 }, n)
    } else if n == i32::MIN && d == -1 {
        (i32::MIN, 0)
    } else {
        (n / d, n % d)
    }
}

/// One `CopyQuads` loop: copy `n` 16-byte quads from `src` to `dst`, with the old back-edge event
/// check after each non-final iteration (`head` is the old loop address).
fn copy_quads(c: &mut Cpu, mut dst: u32, mut src: u32, n: i32, head: u32) {
    if n <= 0 {
        return;
    }
    for i in 0..n {
        let q = c.bus.read128(src);
        c.bus.write128(dst, q);
        dst = dst.wrapping_add(0x10);
        src = src.wrapping_add(0x10);
        if i + 1 < n && event_due(c) {
            deliver_event_here(c, head);
        }
    }
}

/// `copy_quads` from a typed source: write the quads of `src` to `dst`, with the old back-edge
/// event check after each non-final quad.
fn write_quads(c: &mut Cpu, mut dst: u32, src: &[u128], head: u32) {
    for (i, q) in src.iter().enumerate() {
        c.bus.write128(dst, *q);
        dst = dst.wrapping_add(0x10);
        if i + 1 < src.len() && event_due(c) {
            deliver_event_here(c, head);
        }
    }
}

/// Copy `dst.len()` guest bytes from `src` to `dst` (the native form of `EA_MemCopy`).
fn read_bytes(c: &mut Cpu, src: u32, dst: &mut [u8]) {
    for (i, b) in dst.iter_mut().enumerate() {
        *b = c.bus.read8(src.wrapping_add(i as u32));
    }
}

/// Write the native 11-quad colour buffer to the packet at `dst`, retaining the old back-edge event
/// check after each non-final quad.
fn write_local_quads(c: &mut Cpu, mut dst: u32, bytes: &[u8; COLS_BYTES], head: u32) {
    for i in 0..COLS_QUADS {
        let base = 16 * i;
        for j in 0..16u32 {
            c.sb(dst.wrapping_add(j), bytes[base + j as usize] as u64);
        }
        dst = dst.wrapping_add(0x10);
        if i + 1 < COLS_QUADS && event_due(c) {
            deliver_event_here(c, head);
        }
    }
}

fn read_quad(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn quad_bits(v: V4) -> u128 {
    (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96
}

fn to_vec4(v: V4) -> Vec4 {
    Vec4 {
        x: v[0],
        y: v[1],
        z: v[2],
        w: v[3],
    }
}

/// The old VU0 `mula`/`madda`/`madda`/`madd` row combination, lane by lane: returns the result
/// and the final ACC.
fn combine(rows: &[V4; 4], v: V4) -> (V4, V4) {
    let mut out = [VuF32::ZERO; 4];
    let mut acc = [VuF32::ZERO; 4];
    for l in 0..4 {
        let a0 = rows[0][l] * v[0];
        let a1 = VuF32::madd(a0, rows[1][l], v[1]);
        let a2 = VuF32::madd(a1, rows[2][l], v[2]);
        acc[l] = a2;
        out[l] = VuF32::madd(a2, rows[3][l], v[3]);
    }
    (out, acc)
}

/// Append the render-state snapshot to the deferred ring when fewer than 2600 entries are queued.
fn queue_ring_entry(c: &mut Cpu, ring: u32, top: u32, buf: u32, next: u64) {
    let f8 = c.lw(top.wrapping_add(STATE_F8)) & 0xffff_ffff_ffff_ffe0;
    let flags = c.lw(ring.wrapping_add(RING_KEY_FLAGS)) & 0x1f;
    let ents = ring.wrapping_add(RING_ENTS) | UNCACHED_ACCEL;
    c.sw(top.wrapping_add(STATE_F8), f8 | flags);
    let count = c.lw(ring.wrapping_add(RING_COUNT)) as u32;
    let key = c.lw(ring.wrapping_add(RING_KEY));
    let e = count.wrapping_shl(7).wrapping_add(ents);
    c.sw(ring.wrapping_add(RING_COUNT), count.wrapping_add(1) as u64);
    let q0 = Addr(top).read_u64_unaligned(c);
    let q1 = Addr(top.wrapping_add(8)).read_u64_unaligned(c);
    let w = c.lw(top.wrapping_add(STATE_TEX_WORD));
    Addr(e).write_u64_unaligned(c, q0);
    Addr(e.wrapping_add(8)).write_u64_unaligned(c, q1);
    c.sw(e.wrapping_add(0x10), w);
    c.sw(e.wrapping_add(0x14), buf as u64);
    c.sw(e.wrapping_add(0x18), next);
    c.sh(e.wrapping_add(0x1c), key);
    c.sh(e.wrapping_add(0x1e), 0);
}

// --- PS2GraphicsMan_DrawMEmitter (0x00380ce0). -------------------------------------------------

/// `void cPS2GraphicsMan_RenderDynamicParticleEmitter1(PS2GraphicsMan* self, sTrail_0CE0* obj)`
/// (0x380ce0): builds the segmented trail packets from the ring's position/colour buffers in a
/// `SprStream_BeginBlock`/`SprStream_EndBlockAligned` block per segment group, queues each block
/// in the deferred ring, then restores the render-state masks. Returns the whole 64-bit `v0` the
/// old epilogue leaves (the early-return stop flag, or the masked final `fC`).
pub fn ps2gm_draw_m_emitter(c: &mut Cpu, this_full: u64, obj_full: u64) -> R<u64> {
    let gfx = this_full as u32;
    let obj = obj_full as u32;
    let gp = c.g[GP][0] as u32;

    let stop = c.lw(gp.wrapping_add(GP_MEMITTER_STOP));
    if stop != 0 {
        return Ok(stop);
    }

    // 'b_380d60: preset the render-state blend/layer masks, refresh matrices when invalid.
    let top = c.lw(gfx.wrapping_add(GM_TOP)) as u32;
    let v = (c.lw(top.wrapping_add(STATE_F0)) & 0xffff_ffff_ffff_fc3f) | 0x100;
    c.sw(top.wrapping_add(STATE_F0), v);
    let top = c.lw(gfx.wrapping_add(GM_TOP)) as u32;
    let v = c.lw(top.wrapping_add(STATE_FC)) & 0xffff_ffff_c000_0000;
    c.sw(top.wrapping_add(STATE_FC), v);
    if c.lw(gfx.wrapping_add(GM_MATRICES_VALID)) == 0 {
        call_full(c, UPDATE_VIEW_MATRICES, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    }

    // 'b_380d78 / 'b_380db8: count, segment step, float step, block count and program word.
    // One read per struct: the particle emitter (`+0x20`: the 21 copied quads, `NumParticles`,
    // `TimeStep`), the dynamic part (ring length, head, ring pointers) and the colour tail.
    let (descriptor, step_src, time_step) =
        read_particle_emitter(c, obj.wrapping_add(PARTICLE_IN_DYNAMIC), |p| {
            (p.qwords(), p.num_particles, p.time_step.to_bits())
        });
    let (count_i, head, pos_a_ptr, pos_b_ptr) = read_dyn_emitter(c, obj, |d| {
        (
            d.num_sub_emitters,
            d.sub_emitter_id as u32,
            d.positions,
            d.velocities,
        )
    });
    let (alt, cols_ptr) = read_colour_emitter(c, obj, |k| (k.is_avalanche, k.colours));
    let (q1, _r1) = ps2_div(count_i, SEG_MAX);
    let (step, _r2) = ps2_div(step_src, count_i);
    let nb = q1.wrapping_add(1);
    let fstep = FpuF32::from_i32(step);
    let prog = if alt != 0 {
        0xf10u32 >> 3
    } else {
        0xa00u32 >> 3
    };

    if nb > 0 {
        let mut done: i32 = 0;
        let mut i: i32 = 0;
        // The old stack `cols[44]` slot is reused across loop iterations: only the bytes the old
        // memcpy/last-colour stores write are overwritten each iteration.
        let mut cols = [0u8; COLS_BYTES];
        loop {
            // 'b_380ea4: open the stream block for this group.
            let buf_full = c.lw(gfx.wrapping_add(GM_CURSOR));
            let buf_low = buf_full as u32;
            let stream_full = c.lw(gp.wrapping_add(GP_SPR_STREAM));
            let next_i = i.wrapping_add(1);
            let p0 = call_full(
                c,
                SPR_STREAM_BEGIN_BLOCK,
                [stream_full, buf_full, u64::MAX, 0, 0, 0, 0, 0],
            )?;
            let base = p0 as u32;

            // Header p[0..3] (4 words = 0x20 bytes) and the per-block segment fields.
            c.sd(base, 0x1000_007c);
            let a1_const = 0xd8ddu64 << 47;
            c.sd(base.wrapping_add(8), 0);
            c.sd(base.wrapping_add(0x10), 0);
            c.sd(base.wrapping_add(0x18), a1_const);
            let prod = i.wrapping_mul(SEG_MAX);
            let hv = (fstep * FpuF32::from_i32(prod)) * FpuF32(time_step);
            let diff = (count_i as u32).wrapping_sub(done as u32) as i32;
            let seg = if (diff as i64) < SEG_LIMIT {
                diff
            } else {
                SEG_MAX
            };

            // Copy the 21 trail quads and the 16-byte segment header.
            write_quads(
                c,
                base.wrapping_add(PACKET_HEADER),
                &descriptor,
                ME_QP_COPY_HEAD,
            );
            let hdr_offset = base.wrapping_add(HDR_OFFSET);
            let hdr_q0 = (seg as u32 as u64) | ((step as u32 as u64) << 32);
            let hdr_q1 = (fstep.0 as u64) | ((hv.0 as u64) << 32);
            c.sd(hdr_offset, hdr_q0);
            c.sd(hdr_offset.wrapping_add(8), hdr_q1);
            let mut cursor = base.wrapping_add(HDR_OFFSET + 0x10);

            // 'b_380ef4 / 'b_380f68: wrap, segment bounds, pad and last-element index.
            let wrap = head.wrapping_add(1);
            let m_full = count_i as i64;
            let m_u32 = count_i as u32;
            let (_, s_rem) = ps2_div((done as u32).wrapping_add(wrap) as i32, m_u32 as i32);
            let s = s_rem;
            done = (done as u32).wrapping_add(seg as u32) as i32;
            let done_below_m = (done as i64) < m_full;
            let sum = (s as u32).wrapping_add(seg as u32) as i32;
            let m_minus_s = m_u32.wrapping_sub(s as u32) as i32;
            let over_raw = (sum as u32).wrapping_sub(m_u32) as i32;
            let seg_copy = (sum as u32).wrapping_sub(s as u32) as i32;
            let first = if (m_minus_s as i64) < (seg_copy as i64) {
                m_minus_s
            } else {
                seg_copy
            };
            let mut over = over_raw;
            if !((-1i64) < (over_raw as i64)) {
                over = 0;
            }
            let v_after = (SEG_MAX as u32).wrapping_sub(over as u32) as i32;
            let pad = (v_after as u32).wrapping_sub(first as u32) as i32;

            let last_idx: i32;
            if !done_below_m {
                // 'b_380f5c: last index from done - 1.
                let v = (done as u32).wrapping_sub(1);
                let v2 = v.wrapping_add(wrap);
                let (_, rem) = ps2_div(v2 as i32, m_u32 as i32);
                last_idx = rem;
            } else {
                // 'b_380f44: last index from done.
                let v2 = (done as u32).wrapping_add(wrap);
                let (_, rem) = ps2_div(v2 as i32, m_u32 as i32);
                last_idx = rem;
            }

            // 'b_380fdc: address and length setup.
            let e_u = last_idx as u32;
            let e4 = e_u.wrapping_shl(2);
            let e16 = e_u.wrapping_shl(4);
            let last_c_addr = cols_ptr.wrapping_add(e4);
            let last_b_addr = pos_b_ptr.wrapping_add(e16);
            let last_a_addr = pos_a_ptr.wrapping_add(e16);
            let s16 = (s as u32).wrapping_shl(4);
            let first16 = (first as u32).wrapping_shl(4);
            let src_a = pos_a_ptr.wrapping_add(s16);
            let pad16 = (pad as u32).wrapping_shl(4);
            let s4 = (s as u32).wrapping_shl(2);
            let cols_end_idx = (first as u32).wrapping_add(over as u32);
            let first4 = (first as u32).wrapping_shl(2);

            // posA: first quads, wrapped over quads, then the last quad.
            if first != 0 {
                copy_quads(c, cursor, src_a, first, ME_A_FIRST_HEAD);
                cursor = cursor.wrapping_add(first16);
            } else {
                cursor = cursor.wrapping_add(first16);
            }
            if over > 0 {
                copy_quads(c, cursor, pos_a_ptr, over, ME_A_OVER_HEAD);
                cursor = cursor.wrapping_add((over as u32).wrapping_shl(4));
            }
            copy_quads(c, cursor, last_a_addr, 1, ME_A_LAST_HEAD);
            cursor = cursor.wrapping_add(0x10);

            // posB: pad to the fixed 44-quad slot, then first/over/last.
            let src_b = pos_b_ptr.wrapping_add(s16);
            cursor = cursor.wrapping_add(pad16);
            let dst_b = cursor;
            if first != 0 {
                copy_quads(c, dst_b, src_b, first, ME_B_FIRST_HEAD);
            }
            cursor = dst_b.wrapping_add(first16);
            if over > 0 {
                copy_quads(c, cursor, pos_b_ptr, over, ME_B_OVER_HEAD);
                cursor = cursor.wrapping_add((over as u32).wrapping_shl(4));
            }
            copy_quads(c, cursor, last_b_addr, 1, ME_B_LAST_HEAD);
            cursor = cursor.wrapping_add(0x10);

            // Second pad to the fixed 44-quad slot, then the colour header.
            cursor = cursor.wrapping_add(pad16);
            c.sd(cursor, 0);
            c.sd(cursor.wrapping_add(8), 0x6e2c_c06e_u64 << 32);
            cursor = cursor.wrapping_add(0x10);

            // Folded EA_MemCopy calls into the old stack colour buffer.
            let cols_src = cols_ptr;
            let first_bytes = first4 as usize;
            if first > 0 {
                read_bytes(c, cols_src.wrapping_add(s4), &mut cols[..first_bytes]);
            }
            if over > 0 {
                let cols_src2 = cols_ptr;
                let over_bytes = (over as u32).wrapping_shl(2) as usize;
                let dst_off = first4 as usize;
                read_bytes(
                    c,
                    cols_src2,
                    &mut cols[dst_off..dst_off.wrapping_add(over_bytes)],
                );
            }
            let last_off = (cols_end_idx as usize).wrapping_mul(4);
            read_bytes(
                c,
                last_c_addr,
                &mut cols[last_off..last_off.wrapping_add(4)],
            );

            write_local_quads(c, cursor, &cols, ME_COLS_HEAD);
            cursor = cursor.wrapping_add(COLS_BYTES as u32);

            // Final block header, close the block and queue the deferred ring entry.
            let tag_hi = ((prog | 0x1400_0000u32) as u64) << 32;
            let tag_lo = 0x8800u64 << 45;
            c.sd(cursor, tag_hi);
            c.sd(cursor.wrapping_add(8), tag_lo);
            let pend = cursor.wrapping_add(0x10);
            let stream_end = c.lw(gp.wrapping_add(GP_SPR_STREAM));
            let next = call_full(
                c,
                SPR_STREAM_END_BLOCK,
                [stream_end, sx(pend), 4, 0, 0, 0, 0, 0],
            )?;

            let ring = c.lw(gfx.wrapping_add(GM_RING)) as u32;
            c.sw(gfx.wrapping_add(GM_CURSOR), next);
            let ring_count = c.lw(ring.wrapping_add(RING_COUNT)) as i64;
            let top = c.lw(gfx.wrapping_add(GM_TOP)) as u32;
            if ring_count < RING_MAX_ENTRIES {
                queue_ring_entry(c, ring, top, buf_low, next);
            }

            // Advance the stream cursor and loop over the remaining group indices.
            let next_cursor = (c.lw(gfx.wrapping_add(GM_CURSOR)) as u32).wrapping_add(0x10);
            c.sw(gfx.wrapping_add(GM_CURSOR), next_cursor as u64);
            if (next_i as i64) < (nb as i64) {
                if event_due(c) {
                    deliver_event_here(c, ME_LOOP_HEAD);
                }
                i = next_i;
            } else {
                break;
            }
        }
    }

    // Restore the render-state masks and return the masked final fC.
    let top = c.lw(gfx.wrapping_add(GM_TOP)) as u32;
    let v = c.lw(top.wrapping_add(STATE_F0)) & 0xffff_ffff_ffff_fc3f;
    c.sw(top.wrapping_add(STATE_F0), v);
    let top = c.lw(gfx.wrapping_add(GM_TOP)) as u32;
    let fc = c.lw(top.wrapping_add(STATE_FC)) & 0xffff_ffff_c000_0000;
    c.sw(top.wrapping_add(STATE_FC), fc);
    Ok(fc)
}

// --- PS2GraphicsMan_v85 (0x00381310). ----------------------------------------------------------

/// `void cPS2GraphicsMan_RenderTrailMatrix(PS2GraphicsMan* self, sPtMatPacket* obj)` (0x381310):
/// sets the trail render-state masks, refresh matrices when invalid, composes
/// `self->m5860 * obj->mat` through VU0, builds the GIF packet (matrix, the zero/one corner
/// vectors and the five trail quads), closes the stream block, queues the deferred ring entry,
/// restores the masks and returns the masked final `fC` as whole 64-bit `v0`.
pub fn ps2gfx_draw_trail(c: &mut Cpu, this_full: u64, obj_full: u64) -> R<u64> {
    let gfx = this_full as u32;
    let obj = obj_full as u32;
    let gp = c.g[GP][0] as u32;

    // Render-state masks and view-matrix refresh.
    let top = c.lw(gfx.wrapping_add(GM_TOP)) as u32;
    let v = (c.lw(top.wrapping_add(STATE_F0)) & 0xffff_ffff_ffff_fc3f) | 0x140;
    c.sw(top.wrapping_add(STATE_F0), v);
    let top = c.lw(gfx.wrapping_add(GM_TOP)) as u32;
    let v = c.lw(top.wrapping_add(STATE_FC)) & 0xffff_ffff_c000_0000;
    c.sw(top.wrapping_add(STATE_FC), v);
    let top = c.lw(gfx.wrapping_add(GM_TOP)) as u32;
    let v = (c.lw(top.wrapping_add(STATE_F4)) & 0xffff_ffff_ffff_fffc) | 2;
    c.sw(top.wrapping_add(STATE_F4), v);
    let top = c.lw(gfx.wrapping_add(GM_TOP)) as u32;
    let mask_f8 = 0xffff_ffff_e000_0000u64 | 0x3ff;
    let v = c.lw(top.wrapping_add(STATE_F8)) & mask_f8;
    c.sw(top.wrapping_add(STATE_F8), v);
    if c.lw(gfx.wrapping_add(GM_MATRICES_VALID)) == 0 {
        call_full(c, UPDATE_VIEW_MATRICES, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    }

    // 'b_3814f4: MulMatV(self->m5860, obj->mat) through the VU0 row combination.
    let mut a = [[VuF32::ZERO; 4]; 4];
    for k in 0..4u32 {
        a[k as usize] = read_quad(c, gfx.wrapping_add(GM_VIEW_MATRIX).wrapping_add(0x10 * k));
    }
    let mut b = [[VuF32::ZERO; 4]; 4];
    for k in 0..4u32 {
        b[k as usize] = read_quad(c, obj.wrapping_add(TRAIL_MATRIX).wrapping_add(0x10 * k));
    }
    let mut out = [[VuF32::ZERO; 4]; 4];
    let mut acc = [VuF32::ZERO; 4];
    for k in 0..4usize {
        let (row, ac) = combine(&a, b[k]);
        out[k] = row;
        acc = ac;
    }
    // Publish the VU0 leftovers at the point the old body finishes its VU0 instructions (before
    // the stream calls, which see the same VF/ACC state the old body left).
    vu0_scratch::set_vf(c, 1, 0b1111, to_vec4(out[0]));
    vu0_scratch::set_vf(c, 2, 0b1111, to_vec4(out[1]));
    vu0_scratch::set_vf(c, 3, 0b1111, to_vec4(out[2]));
    vu0_scratch::set_vf(c, 4, 0b1111, to_vec4(out[3]));
    vu0_scratch::set_vf(c, 5, 0b1111, to_vec4(a[1]));
    vu0_scratch::set_vf(c, 6, 0b1111, to_vec4(a[2]));
    vu0_scratch::set_vf(c, 7, 0b1111, to_vec4(a[3]));
    vu0_scratch::set_vf(c, 8, 0b1111, to_vec4(b[0]));
    vu0_scratch::set_vf(c, 9, 0b1111, to_vec4(b[1]));
    vu0_scratch::set_vf(c, 10, 0b1111, to_vec4(b[2]));
    vu0_scratch::set_vf(c, 11, 0b1111, to_vec4(b[3]));
    vu0_scratch::set_vf(c, 12, 0b1111, to_vec4(out[0]));
    vu0_scratch::set_vf(c, 13, 0b1111, to_vec4(out[1]));
    vu0_scratch::set_vf(c, 14, 0b1111, to_vec4(out[2]));
    vu0_scratch::set_vf(c, 15, 0b1111, to_vec4(out[3]));
    vu0_scratch::set_acc(c, 0b1111, to_vec4(acc));

    // Open the stream block and write the header.
    let buf_full = c.lw(gfx.wrapping_add(GM_CURSOR));
    let buf_low = buf_full as u32;
    let stream_full = c.lw(gp.wrapping_add(GP_SPR_STREAM));
    let p0 = call_full(
        c,
        SPR_STREAM_BEGIN_BLOCK,
        [stream_full, buf_full, u64::MAX, 0, 0, 0, 0, 0],
    )?;
    let base = p0 as u32;
    c.sd(base, 0x1000_000d);
    let a0_const = 0xd817u64 << 47;
    c.sd(base.wrapping_add(8), 0);
    c.sd(base.wrapping_add(0x10), 0);
    c.sd(base.wrapping_add(0x18), a0_const);

    // Copy the 4 result matrix rows to the packet.
    for k in 0..TRAIL_MATRIX_QUADS {
        c.bus.write128(
            base.wrapping_add(PACKET_HEADER + 0x10 * k as u32),
            quad_bits(out[k]),
        );
        if k + 1 < TRAIL_MATRIX_QUADS && event_due(c) {
            deliver_event_here(c, TRAIL_MATRIX_HEAD);
        }
    }
    // v0 = (0,0,0,0), v1 = (1,1,0,0).
    c.bus.write128(base.wrapping_add(TRAIL_V0_OFFSET), 0);
    let v1_bits = 0x3f80_0000u128 | (0x3f80_0000u128 << 32);
    c.bus.write128(base.wrapping_add(TRAIL_V1_OFFSET), v1_bits);
    // The five trail quads.
    copy_quads(
        c,
        base.wrapping_add(TRAIL_Q_OFFSET),
        obj,
        TRAIL_Q_QUADS,
        TRAIL_Q_HEAD,
    );

    // Final packet tag and EndBlockAligned.
    let tag = base.wrapping_add(TRAIL_TAG_OFFSET);
    let tag_hi = (0x1400_0000u64) << 32;
    let tag_lo = 0x8800u64 << 45;
    c.sd(tag, tag_hi);
    c.sd(tag.wrapping_add(8), tag_lo);
    let pend = base.wrapping_add(TRAIL_PEND_OFFSET);
    let stream_end = c.lw(gp.wrapping_add(GP_SPR_STREAM));
    let next = call_full(
        c,
        SPR_STREAM_END_BLOCK,
        [stream_end, sx(pend), 4, 0, 0, 0, 0, 0],
    )?;
    let ring = c.lw(gfx.wrapping_add(GM_RING)) as u32;
    c.sw(gfx.wrapping_add(GM_CURSOR), next);
    let ring_count = c.lw(ring.wrapping_add(RING_COUNT)) as i64;
    let top = c.lw(gfx.wrapping_add(GM_TOP)) as u32;
    if ring_count < RING_MAX_ENTRIES {
        queue_ring_entry(c, ring, top, buf_low, next);
    }

    // Retire the cursor and restore the render-state masks.
    let next_cursor = (c.lw(gfx.wrapping_add(GM_CURSOR)) as u32).wrapping_add(0x10);
    let top = c.lw(gfx.wrapping_add(GM_TOP)) as u32;
    c.sw(gfx.wrapping_add(GM_CURSOR), next_cursor as u64);
    let f4 = c.lw(top.wrapping_add(STATE_F4)) & 0xffff_ffff_ffff_fffc;
    c.sw(top.wrapping_add(STATE_F4), f4);
    let top = c.lw(gfx.wrapping_add(GM_TOP)) as u32;
    let f8 = c.lw(top.wrapping_add(STATE_F8)) & 0xffff_ffff_e000_03ff;
    c.sw(top.wrapping_add(STATE_F8), f8);
    let top = c.lw(gfx.wrapping_add(GM_TOP)) as u32;
    let f0 = c.lw(top.wrapping_add(STATE_F0)) & 0xffff_ffff_ffff_fc3f;
    c.sw(top.wrapping_add(STATE_F0), f0);
    let top = c.lw(gfx.wrapping_add(GM_TOP)) as u32;
    let fc = c.lw(top.wrapping_add(STATE_FC)) & 0xffff_ffff_c000_0000;
    c.sw(top.wrapping_add(STATE_FC), fc);
    Ok(fc)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ps2gm_draw_m_emitter(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2gm_draw_m_emitter(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ps2gfx_draw_trail(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2gfx_draw_trail(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0038_0ce0,
        a_ps2gm_draw_m_emitter,
        "PS2GraphicsMan_DrawMEmitter",
    ),
    (0x0038_1310, a_ps2gfx_draw_trail, "PS2GraphicsMan_v85"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`DATA+0x3a60` / `0x5e25_0037`).
    const GATE: u32 = DATA + 0x3a60;
    const MAGIC: u32 = 0x5e25_0037;
    /// `EA_MemCopy(dst, src, n)` (0x003e_6574; folded natively, so only the test map names it).
    const EA_MEM_COPY: u32 = 0x003e_6574;
    const RING_ENTRY_STRIDE: u32 = 0x80;

    // Private fixture range: DATA + 0x1480000 .. DATA + 0x14c0000. The ring's key/flag words at
    // +0x69cc0 extend past the nominal 0x40000 window because the ring layout is 0x69cc8 bytes.
    const F: u32 = DATA + 0x148_0000;
    const RESULT0: u32 = F + 0x3c_000;
    const RESULT1: u32 = F + 0x3c_008;
    const CALLS: u32 = F + 0x3c_010;
    const RING: u32 = F + 0x4000;
    const SELF: u32 = F + 0x10_000;
    const TOP0: u32 = F + 0x2000;
    const TOP1: u32 = F + 0x2100;
    const EMITTER: u32 = F + 0x8000;
    const TRAIL_OBJ: u32 = F + 0x9000;
    const POS_A: u32 = F + 0x18_000;
    const POS_B: u32 = F + 0x19_000;
    const COLS: u32 = F + 0x1a_000;
    const OUT: u32 = F + 0x28_000;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 9);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);
        c.bus.write64(RESULT0, 0);
        c.bus.write64(RESULT1, 0);
        c.bus.write32(CALLS, 0);
        // The old stack `cols` tail is copied to the packet; make both sides see zeros.
        let sp = crate::difftest::SP;
        for a in ((sp - 0x400)..sp).step_by(4) {
            c.bus.write32(a, 0);
        }
        r
    }

    fn fake_update_view_matrices(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_update_view_matrices),
                ssx3_ee::s12::f_0037d968__generated,
            );
        }
        fakes::fake_call(c, UPDATE_VIEW_MATRICES);
    }

    fn fake_spr_stream_begin_block(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_spr_stream_begin_block),
                ssx3_ee::s12::f_0038f460__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, SPR_STREAM_BEGIN_BLOCK);
        if c.pc == ra {
            let n = c.bus.read32(CALLS);
            c.bus.write32(CALLS, n + 1);
            c.g[V0][0] = (OUT + 0x1000 * (n % 8)) as u64;
        }
    }

    fn fake_spr_stream_end_block(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_spr_stream_end_block),
                ssx3_ee::s12::f_0038f668__generated,
            );
        }
        fakes::fake_call(c, SPR_STREAM_END_BLOCK);
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0037D968),
                fake_update_view_matrices,
                prev_cell(fake_update_view_matrices),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038F460),
                fake_spr_stream_begin_block,
                prev_cell(fake_spr_stream_begin_block),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038F668),
                fake_spr_stream_end_block,
                prev_cell(fake_spr_stream_end_block),
            );
        });
    }

    /// The old `EA_MemCopy` calls into the stack colour scratch are folded natively.
    fn mem_copy_map(c: &mut Cpu, rec: &[u64; 7]) -> fakes::Map {
        if rec[0] as u32 == EA_MEM_COPY {
            fakes::Map::Drop(0)
        } else {
            fakes::kernel_map(c, rec)
        }
    }

    fn old_draw_m_emitter(c: &mut Cpu) {
        ssx3_ee::s12::f_00380ce0__generated(c);
        c.bus.write64(RESULT0, c.g[V0][0]);
    }

    fn new_draw_m_emitter(c: &mut Cpu) {
        a_ps2gm_draw_m_emitter(c);
        c.bus.write64(RESULT0, c.g[V0][0]);
    }

    fn old_draw_trail(c: &mut Cpu) {
        ssx3_ee::s12::f_00381310__generated(c);
        c.bus.write64(RESULT1, c.g[V0][0]);
    }

    fn new_draw_trail(c: &mut Cpu) {
        a_ps2gfx_draw_trail(c);
        c.bus.write64(RESULT1, c.g[V0][0]);
    }

    /// Fixture for `PS2GraphicsMan_DrawMEmitter`: one to several 44-particle blocks, ring head
    /// placements that wrap and do not wrap, count = 43/44 and 86/87 (zero-width tail block),
    /// `alt` zero/nonzero, `texReady` zero/nonzero, ring count below and at/above 2600, zeroed
    /// stack window, and high-bit whole `self` lanes forwarded to the view update. Branches not
    /// reached: loop back-edge event delivery (no cycles charged) and callee-unwind early exits
    /// (the boundary fake never unwinds).
    fn draw_m_emitter_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0038_0ce0);
        c.bus.write32(
            GAME_GP + GP_MEMITTER_STOP,
            if seed % 16 == 0 {
                1 + r.next_u32() % 7
            } else {
                0
            },
        );
        let ring_count = if seed % 7 == 0 {
            2600 + (seed % 3) as u32
        } else {
            seed % 40
        };
        c.bus.write32(RING, ring_count);
        c.bus.write32(RING + RING_KEY, r.next_u32());
        c.bus.write32(RING + RING_KEY + 4, r.next_u32());
        if ring_count < 2600 {
            let ent = RING + RING_ENTS + ring_count * RING_ENTRY_STRIDE;
            fill(c, &mut r, ent, 0x20 / 4);
        }
        c.bus.write32(SELF + GM_TOP, TOP0);
        c.bus.write32(SELF + GM_RING, RING);
        c.bus
            .write32(SELF + GM_MATRICES_VALID, if seed % 3 == 0 { 0 } else { 1 });
        c.bus.write32(SELF + GM_CURSOR, r.next_u32());
        fill(c, &mut r, TOP0, 0x20 / 4);

        for k in 0..(0x214 / 4) {
            c.bus.write32(EMITTER + 4 * k, r.next_u32());
        }
        let counts = [1u32, 5, 43, 44, 50, 86, 87, 100];
        let count = counts[(seed % 8) as usize];
        let head = match seed % 5 {
            0 => count - 1,
            1 => count.wrapping_sub(2) % count,
            _ => r.next_u32() % count,
        };
        c.bus.write32(EMITTER + MITTER_COUNT, count);
        c.bus.write32(EMITTER + MITTER_HEAD, head);
        c.bus.write32(EMITTER + MITTER_POS_A, POS_A);
        c.bus.write32(EMITTER + MITTER_POS_B, POS_B);
        c.bus.write32(EMITTER + MITTER_COLS, COLS);
        c.bus.write32(
            EMITTER + MITTER_ALT,
            if seed % 2 == 0 {
                0
            } else {
                1 + r.next_u32() % 5
            },
        );
        let scale = if seed % 4 == 0 {
            r.edge_f32()
        } else {
            r.f32(8.0)
        };
        c.bus.write32(EMITTER + MITTER_SCALE, scale);
        for i in 0..(count * 4) {
            c.bus.write32(POS_A + 4 * i, r.next_u32());
            c.bus.write32(POS_B + 4 * i, r.next_u32());
        }
        for i in 0..count {
            c.bus.write32(COLS + 4 * i, r.next_u32());
        }
        c.g[A0][0] = match seed % 13 {
            0 => 0xdead_beef_0000_0000u64 | SELF as u64,
            1 => 0xffff_ffff_0000_0000u64 | SELF as u64,
            _ => SELF as u64,
        };
        c.g[A1][0] = if seed % 11 == 0 {
            0x1234_5678_0000_0000u64 | EMITTER as u64
        } else {
            EMITTER as u64
        };
        c.g[A2][0] = r.next_u32() as u64;
        c.g[A3][0] = r.next_u32() as u64;
    }

    /// Fixture for `PS2GraphicsMan_v85`: edge and ordinary view/object matrices, five random trail
    /// quads, `texReady` zero/nonzero, ring count below and at/above 2600, zeroed stack window and
    /// high-bit whole `self` arguments. Branches not reached: loop back-edge event delivery (no
    /// cycles charged) and callee-unwind early exits (the boundary fake never unwinds).
    fn draw_trail_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0038_1310);
        let ring_count = if seed % 4 == 0 {
            2600 + (seed % 3) as u32
        } else {
            seed % 32
        };
        c.bus.write32(RING, ring_count);
        c.bus.write32(RING + RING_KEY, r.next_u32());
        c.bus.write32(RING + RING_KEY + 4, r.next_u32());
        if ring_count < 2600 {
            let ent = RING + RING_ENTS + ring_count * RING_ENTRY_STRIDE;
            fill(c, &mut r, ent, 0x20 / 4);
        }
        c.bus.write32(SELF + GM_TOP, TOP1);
        c.bus.write32(SELF + GM_RING, RING);
        c.bus
            .write32(SELF + GM_MATRICES_VALID, if seed % 3 == 0 { 0 } else { 1 });
        c.bus.write32(SELF + GM_CURSOR, r.next_u32());
        fill(c, &mut r, TOP1, 0x20 / 4);
        for i in 0..16u32 {
            let w = if seed % 4 == 0 {
                r.edge_f32()
            } else {
                r.f32(4.0)
            };
            c.bus.write32(SELF + GM_VIEW_MATRIX + 4 * i, w);
        }
        for i in 0..(0x90 / 4) {
            c.bus.write32(TRAIL_OBJ + 4 * i, r.next_u32());
        }
        for i in 0..16u32 {
            let w = if seed % 5 == 0 {
                r.edge_f32()
            } else {
                r.f32(2.0)
            };
            c.bus.write32(TRAIL_OBJ + TRAIL_MATRIX + 4 * i, w);
        }
        c.g[A0][0] = match seed % 13 {
            0 => 0xdead_beef_0000_0000u64 | SELF as u64,
            1 => 0xffff_ffff_0000_0000u64 | SELF as u64,
            _ => SELF as u64,
        };
        c.g[A1][0] = if seed % 11 == 0 {
            0x1234_5678_0000_0000u64 | TRAIL_OBJ as u64
        } else {
            TRAIL_OBJ as u64
        };
        c.g[A2][0] = r.next_u32() as u64;
        c.g[A3][0] = r.next_u32() as u64;
    }

    #[test]
    fn ps2gm_draw_m_emitter_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_draw_m_emitter,
            new_draw_m_emitter,
            160,
            &draw_m_emitter_setup,
            mem_copy_map,
            &[],
        );
    }

    #[test]
    fn ps2gfx_draw_trail_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_draw_trail,
            new_draw_trail,
            80,
            &draw_trail_setup,
            mem_copy_map,
            &[],
        );
    }
}
