//! `particle_34` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-particle-34`): the trail/board-wake ribbon packet builders and the board-wake
//! renderer (`PS2GraphicsMan_EmitShadowStrips`, `PS2GraphicsMan_v90`, `PS2GraphicsMan_EmitBoardWakeStrips`).
//!
//! The graphics manager, its render state, the live deferred-draw ring (`0x0080_95f0`), the vertex
//! ring tables, the VIF packet buffers and the two ribbon globals (`gp+0x12b0`/`gp+0x12c0` and the
//! trail `lastPair` at `0x004a43a8`) stay in guest RAM at their real layouts and offsets (named
//! below). Calls into code that is still register-level or already owned elsewhere stay calls by
//! address with whole 64-bit argument lanes (`PS2GraphicsMan_UpdateViewMatrices`, `EA_MemSet`,
//! `PS2GraphicsMan_EmitBoardWakeStrips`), so the call logs match the generated twins.
//!
//! Floats: the alpha accumulation in the two strip emitters runs through [`FpuF32`] in the old
//! `cvt.s.w`/`mul.s`/`add.s` order (`fa += fb * (float)batchCount`, `f12`/`f13`). Packet words
//! reproduce the old sign-extending `lw`/`lwu`/`mfc1`/`mult` operations and the unaligned
//! `ldl`/`ldr` + `sdl`/`sdr` render-state copy pairs.
//!
//! The strip emitters are leaves; their only scratch (`sp+0`/`sp+4` for the trail pair) is written
//! and read by the same body and becomes a Rust local. `PS2GraphicsMan_v90`'s frame only saves
//! registers and the FPU round trip (`f20`/`f21`), so it holds no legacy scratch.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, GPR/FPU
//! scratch leftovers (including the `mult`/`div` LO/HI words), stale argument registers for
//! callees that ignore them, the incidental `v0` of the strip emitters' intermediate values (the
//! final masked packet cursor is returned by the adapters), and event back-edge delivery timing
//! (native code charges no cycles, so the 60 Hz boundary fixtures never make an event due; the old
//! event checks stay at the same loop backs). Kernel services: none.

use crate::abi::{arg, arg64, farg, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::wake::{wake_qwords, wake_row};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `PS2GraphicsMan_UpdateViewMatrices(self)` (0x0037_d968).
const UPDATE_VIEW_MATRICES: u32 = 0x0037_d968;
/// `EA_MemSet(ptr, value, size)` (0x003e_6448).
const EA_MEMSET: u32 = 0x003e_6448;
/// `PS2GraphicsMan_EmitBoardWakeStrips(self, tbl, start, total, n, ia, ib, fa, fb)` (0x0038_85e0).
const EMIT_BOARD_WAKE_STRIPS: u32 = 0x0038_85e0;

// --- Guest layouts, globals and constants. -----------------------------------------------------

/// `gp + 0x12b0`: trail-ribbon first-call flag (cleared by `EmitShadowStrips`).
const GP_TRAIL_RIBBON_FIRST: u32 = 0x12b0;
/// `gp + 0x12c0`: wake-ribbon first-call flag (cleared by `EmitBoardWakeStrips`).
const GP_WAKE_RIBBON_FIRST: u32 = 0x12c0;
/// `gp + 0x2a94`: GS packet helper pointer passed to `EA_MemSet` by `PS2GraphicsMan_v90`.
const GP_GS_PACKET: u32 = 0x2a94;
/// `D_004A43A8`: global `{ int a; int b; }` trail last-pair.
const TRAIL_LAST_PAIR: u32 = 0x004a_43a8;
/// `D_00501420`: default render state copied over the top of the stack at the end of the draw.
const DEFAULT_RENDER_STATE: u32 = 0x0050_1420;

/// `cPS2GraphicsMan` fields.
const GM_TOP: u32 = 0x0e84;
const GM_RING: u32 = 0x18f0;
const GM_BUF_ADDR: u32 = 0x5a00;
const GM_MATRICES_VALID: u32 = 0x6b90;

/// Deferred-draw ring (`cPS2DeferManager`) fields.
#[cfg(test)]
const RING_COUNT: u32 = 0x00;
const RING_ENTRIES: u32 = 0x80;
const RING_KEY: u32 = 0x69cc0;
const RING_FLAGS: u32 = 0x69cc4;
const RING_CAPACITY: i64 = 2600;
const RING_ENTRY_SHIFT: u32 = 7;
const RING_UNCACHED: u32 = 0x3000_0000;

/// Render-state record (`0x14` bytes) and queued entry fields.
const RS_W8: u32 = 0x08;
const RS_WC: u32 = 0x0c;
const RS_TEX: u32 = 0x10;
const ENTRY_BUF: u32 = 0x14;
const ENTRY_NEXT: u32 = 0x18;
const ENTRY_KEY: u32 = 0x1c;
const ENTRY_FLAG: u32 = 0x1e;

/// Packet cursor mask and the `PS2GraphicsMan_v90` cursor advance / live return word.
const PACKET_MASK: u32 = 0x0fff_ffff;
const CURSOR_ADVANCE: u32 = 0x10;
const DRAW_LIVE_V0: u64 = 0x0050_0000;
const GS_HELPER_SIZE: u32 = 0x30;

/// Strip packet constants.
const VU_UNCACHED: u32 = 0x3000_0000;
const VIF_ADDR_BIAS: u32 = 0x1400_0000;
const VU_TARGET_A: u32 = 0x3a00;
const VU_TARGET_B: u32 = 0x3a08;
const REG_LIST_TEXTURED: u64 = 0x412;
const REG_LIST_FLAT: u64 = 0x41f;
const UNPACK_CMD: u64 = 0x6c00_0000;
const P0_UNPACK: u64 = 0x1000_0001;
const P0_DIRECT3: u64 = 0x1000_0003;
const P0_INLINE4: u64 = 0x1000_0004;
const P0_INLINE7: u64 = 0x1000_0007;
const P2_DMA: u64 = 0x0100_0101u64 << 32;
const P3_TAG: u64 = 0x0d805u64 << 47;
const VIF_PRIM_BASE: u64 = 0x8000u64 << 31;
const VIF_C000_46: u64 = 0xc000u64 << 46;
const WAKE_PRIM: u64 = 0xb900u64 << 38;
const WAKE_LEAD_P3: u64 = (0x6c03_0000u64 | 0x8002) << 32;
const UNPACK_HEAD2: u64 = 0x8002;
const S4_UNCACHED: u64 = 0x3000_0000;
const S3_LINEAR: u64 = 0x68000;
const VERTEX_STRIDE: u32 = 0x30;

/// Loop back-edge heads where the old bodies deliver due events.
const SHADOW_LOOP_HEAD: u32 = 0x0038_7fb8;
const WAKE_LOOP_HEAD: u32 = 0x0038_86a0;
const DRAW_LOOP_HEAD: u32 = 0x0038_8470;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Signed 32-bit division remainder as the old `div`/`mfhi` pair produces it (including the
/// `d == 0` and `INT_MIN / -1` edge cases).
fn sdiv_rem(n: i32, d: i32) -> i32 {
    if d == 0 {
        n
    } else if n == i32::MIN && d == -1 {
        0
    } else {
        n % d
    }
}

/// The old `mult(0, rd, rs, rt)`: the low 32-bit signed product, sign-extended into the GPR.
fn mult_low_sx(a: u32, b: u32) -> u64 {
    let r = (a as i32 as i64).wrapping_mul(b as i32 as i64);
    sx(r as u32)
}

/// Read eight bytes without alignment requirements (the old `ldl`/`ldr` pair).
fn rd64_unaligned(c: &mut Cpu, a: u32) -> u64 {
    let mut b = [0u8; 8];
    for (i, byte) in b.iter_mut().enumerate() {
        *byte = c.bus.read8(a.wrapping_add(i as u32));
    }
    u64::from_le_bytes(b)
}

/// Write eight bytes without alignment requirements (the old `sdl`/`sdr` pair).
fn wr64_unaligned(c: &mut Cpu, a: u32, v: u64) {
    let b = v.to_le_bytes();
    for (i, byte) in b.into_iter().enumerate() {
        c.bus.write8(a.wrapping_add(i as u32), byte);
    }
}

/// Copy the 0x14-byte render-state record: the old body reads both unaligned qword pairs and the
/// trailing word before writing any of them.
fn copy_render_state(c: &mut Cpu, dst: u32, src: u32) {
    let q0 = rd64_unaligned(c, src);
    let q1 = rd64_unaligned(c, src.wrapping_add(8));
    let w = c.lw(src.wrapping_add(RS_TEX));
    wr64_unaligned(c, dst, q0);
    wr64_unaligned(c, dst.wrapping_add(8), q1);
    c.sw(dst.wrapping_add(RS_TEX), w);
}

/// Copy one 0x30-byte vertex record (three quadwords, read at 16-byte-aligned addresses like the
/// old `lq`/`sq` sequence) from `src` to the packet at `dst`: the typed wake vertex when a live
/// wake block holds `src` at a vertex boundary, else the guest bytes (a trail vertex). The source
/// is the ring, the destination the packet, so reading all three first changes nothing.
fn copy_vertex(c: &mut Cpu, dst: u32, src: u32) {
    for (k, q) in wake_qwords(c, src & !0xf, 1).into_iter().enumerate() {
        c.bus.write128(dst.wrapping_add(0x10 * k as u32), q);
    }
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

// --- PS2GraphicsMan_EmitShadowStrips (0x00387ec0). --------------------------------------------

/// One word of the ring-pointer table the strip emitters walk. The table is the rider's typed
/// part (`BoardWakeFx.wake_verts`, `BoardTrailFx.buf_verts`) passed by pointer: `wake_row` opens
/// it to raw code first.
fn peek_slot(c: &mut Cpu, at: u32) -> u32 {
    wake_row(c, at, 0)
}

/// `void cPS2GraphicsMan_sendTrailRibbon(self, tbl, start, n, ia, ib, flag, fa, fb)`
/// (0x00387ec0): emit the trail ribbon between vertex rings `ia` and `ib` in batches of up to 36
/// vertices, writing GIF/VIF packet headers, ring unpack descriptors and the last two inline
/// vertices into the packet buffer at `self+0x5a00`; returns the masked final cursor.
pub fn ps2_graphics_man_emit_shadow_strips(
    c: &mut Cpu,
    self_lo: u32,
    tbl_lo: u32,
    start_lo: u32,
    n_full: u64,
    ia_lo: u32,
    ib_lo: u32,
    flag: bool,
    fa_in: FpuF32,
    fb: FpuF32,
) -> u32 {
    let gp = c.g[GP][0] as u32;
    let first_flag = c.lw(gp.wrapping_add(GP_TRAIL_RIBBON_FIRST));
    let target_addr = if first_flag == 0 {
        VU_TARGET_B
    } else {
        VU_TARGET_A
    };
    let vif_addr = target_addr >> 3;
    c.sw(gp.wrapping_add(GP_TRAIL_RIBBON_FIRST), 0);
    let (prim_bits, reg_list) = if flag {
        (0x5cu64, REG_LIST_TEXTURED)
    } else {
        (0x4u64, REG_LIST_FLAT)
    };
    let buf = rd32(c, self_lo.wrapping_add(GM_BUF_ADDR));
    let mut cursor = buf | VU_UNCACHED;
    if n_full == 0 {
        let v = cursor & PACKET_MASK;
        wr32(c, self_lo.wrapping_add(GM_BUF_ADDR), v);
        c.f[12] = fa_in.0;
        return v;
    }
    let prim = (prim_bits << 47) | VIF_PRIM_BASE;
    let mscal_hi = ((vif_addr | VIF_ADDR_BIAS) as u64) << 32;
    let slot_ia = tbl_lo.wrapping_add(ia_lo.wrapping_shl(2));
    let slot_ib = tbl_lo.wrapping_add(ib_lo.wrapping_shl(2));
    let mut fa = fa_in;
    let fb_bits = fb.0 as u64;
    let mut start = start_lo;
    let mut n = n_full;
    let mut v0_less37 = ((n as i64) < 37) as u64;

    loop {
        let t6: u64 = if v0_less37 != 0 { n } else { 0x24 };
        let mut t4 = sx((0x36u32).wrapping_sub(start));
        if (t6 as i64) < (t4 as i64) {
            t4 = t6;
        }
        let mut t3 = sx((t6 as u32).wrapping_sub(t4 as u32));
        let v0_not_last = ((t6 as i64) < (n as i64)) as u64;
        let v1_pos = ((-1i64) < (t3 as i64)) as u64;
        let pair = c.bus.read64(TRAIL_LAST_PAIR);
        let mut last_a = pair as u32 as i32;
        let mut last_b = (pair >> 32) as u32 as i32;
        if v1_pos == 0 {
            t3 = 0;
        }
        if v0_not_last == 0 {
            let sum = sx(start.wrapping_add(t6 as u32));
            let n1 = (sum as u32).wrapping_sub(2) as i32;
            let h1 = sdiv_rem(n1, 54);
            let n2 = (sum as u32).wrapping_sub(1) as i32;
            let wrap_lt2 = ((t3 as i64) < 2) as u64;
            last_a = h1;
            let h2 = sdiv_rem(n2, 54);
            last_b = h2;
            if wrap_lt2 != 0 {
                let v = sx((t4 as u32).wrapping_sub(2));
                t4 = sx((v as u32).wrapping_add(t3 as u32));
                t3 = 0;
            } else {
                t3 = sx((t3 as u32).wrapping_sub(2));
            }
        }

        // Batch header (8 qwords).
        let fa_sx = sx(fa.0);
        let t6_low = t6 as u32;
        let a0_2 = sx(t6_low << 1);
        let v1_t6_sh = t6 << 32;
        let mut a1_hi = fa_sx;
        let v0_hdr = a0_2 | 0x8000;
        let a0_mix = sx((a0_2 as u32).wrapping_add(t6_low)) | v1_t6_sh;
        let mut a2 = v0_hdr | prim;
        a1_hi <<= 32;
        let p7 = fb_bits | a1_hi;
        a2 |= VIF_C000_46;
        c.sd(cursor.wrapping_add(0x20), a2);
        c.sd(cursor, P0_DIRECT3);
        c.sd(cursor.wrapping_add(0x30), a0_mix);
        c.sd(cursor.wrapping_add(0x18), P3_TAG);
        c.sd(cursor.wrapping_add(0x38), p7);
        c.sd(cursor.wrapping_add(0x08), 0);
        c.sd(cursor.wrapping_add(0x10), P2_DMA);
        c.sd(cursor.wrapping_add(0x28), reg_list);
        let mut vu_addr: u64 = 2;
        cursor = cursor.wrapping_add(0x40);

        // Ring ia: head vertices.
        if t4 != 0 {
            let v0_head2 = sx((t4 as u32) << 1);
            c.sd(cursor, P0_UNPACK);
            let head_q = sx((v0_head2 as u32).wrapping_add(t4 as u32));
            c.sd(cursor.wrapping_add(0x08), 0);
            let mut v1_h = sx((head_q as u32) << 16);
            c.sd(cursor.wrapping_add(0x10), P2_DMA);
            v1_h |= UNPACK_HEAD2;
            let prod = mult_low_sx(start, VERTEX_STRIDE);
            v1_h |= UNPACK_CMD;
            let a1_h = head_q | S4_UNCACHED;
            v1_h <<= 32;
            vu_addr = sx((head_q as u32).wrapping_add(2));
            c.sd(cursor.wrapping_add(0x18), v1_h);
            let ring = peek_slot(c, slot_ia);
            c.sd(cursor.wrapping_add(0x28), 0);
            let addr = sx(ring.wrapping_add(prod as u32));
            c.sd(cursor.wrapping_add(0x20), (addr << 32) | a1_h);
            cursor = cursor.wrapping_add(0x30);
        }

        // Ring ia: wrapped vertices.
        if t3 != 0 {
            let v1_2 = sx((t3 as u32) << 1);
            c.sd(cursor, P0_UNPACK);
            let wrap_q = sx((v1_2 as u32).wrapping_add(t3 as u32));
            c.sd(cursor.wrapping_add(0x08), 0);
            let mut v0_w = sx((wrap_q as u32) << 16);
            c.sd(cursor.wrapping_add(0x10), P2_DMA);
            v0_w |= 0x8000;
            let a0_w = wrap_q | S4_UNCACHED;
            v0_w |= vu_addr;
            v0_w |= UNPACK_CMD;
            vu_addr = sx((vu_addr as u32).wrapping_add(wrap_q as u32));
            v0_w <<= 32;
            c.sd(cursor.wrapping_add(0x18), v0_w);
            let ring = peek_slot(c, slot_ia);
            c.sd(cursor.wrapping_add(0x28), 0);
            c.sd(cursor.wrapping_add(0x20), ((ring as u64) << 32) | a0_w);
            cursor = cursor.wrapping_add(0x30);
        }

        // Ring ia: the last two vertices inline.
        if last_a >= 0 {
            let v0_base = vu_addr | S3_LINEAR;
            c.sd(cursor, P0_INLINE7);
            let v0_p3 = (v0_base | UNPACK_CMD) << 32;
            c.sd(cursor.wrapping_add(0x08), 0);
            c.sd(cursor.wrapping_add(0x10), P2_DMA);
            c.sd(cursor.wrapping_add(0x18), v0_p3);
            vu_addr = sx((vu_addr as u32).wrapping_add(6));
            cursor = cursor.wrapping_add(0x20);
            let prod = mult_low_sx(last_a as u32, VERTEX_STRIDE);
            let ring = peek_slot(c, slot_ia);
            let src = sx(ring.wrapping_add(prod as u32)) as u32;
            copy_vertex(c, cursor, src);
            cursor = cursor.wrapping_add(0x30);
            let prod_b = mult_low_sx(last_b as u32, VERTEX_STRIDE);
            let ring_b = peek_slot(c, slot_ia);
            let src_b = sx(ring_b.wrapping_add(prod_b as u32)) as u32;
            copy_vertex(c, cursor, src_b);
            cursor = cursor.wrapping_add(0x30);
        }

        // Ring ib: head vertices.
        if t4 != 0 {
            c.sd(cursor, P0_UNPACK);
            let v0_head2 = sx((t4 as u32) << 1);
            let head_q = sx((v0_head2 as u32).wrapping_add(t4 as u32));
            c.sd(cursor.wrapping_add(0x08), 0);
            let mut v1_h = sx((head_q as u32) << 16);
            c.sd(cursor.wrapping_add(0x10), P2_DMA);
            v1_h |= 0x8000;
            let prod = mult_low_sx(start, VERTEX_STRIDE);
            v1_h |= vu_addr;
            let a1_h = head_q | S4_UNCACHED;
            v1_h |= UNPACK_CMD;
            vu_addr = sx((vu_addr as u32).wrapping_add(head_q as u32));
            v1_h <<= 32;
            c.sd(cursor.wrapping_add(0x18), v1_h);
            let ring = peek_slot(c, slot_ib);
            c.sd(cursor.wrapping_add(0x28), 0);
            let addr = sx(ring.wrapping_add(prod as u32));
            c.sd(cursor.wrapping_add(0x20), (addr << 32) | a1_h);
            cursor = cursor.wrapping_add(0x30);
        }

        // Ring ib: wrapped vertices.
        if t3 != 0 {
            c.sd(cursor, P0_UNPACK);
            let v1_2 = sx((t3 as u32) << 1);
            let wrap_q = sx((v1_2 as u32).wrapping_add(t3 as u32));
            c.sd(cursor.wrapping_add(0x08), 0);
            let mut v0_w = sx((wrap_q as u32) << 16);
            c.sd(cursor.wrapping_add(0x10), P2_DMA);
            v0_w |= 0x8000;
            let a0_w = wrap_q | S4_UNCACHED;
            v0_w |= vu_addr;
            v0_w |= UNPACK_CMD;
            vu_addr = sx((vu_addr as u32).wrapping_add(wrap_q as u32));
            v0_w <<= 32;
            c.sd(cursor.wrapping_add(0x18), v0_w);
            let ring = peek_slot(c, slot_ib);
            c.sd(cursor.wrapping_add(0x28), 0);
            c.sd(cursor.wrapping_add(0x20), ((ring as u64) << 32) | a0_w);
            cursor = cursor.wrapping_add(0x30);
        }

        // Ring ib: the last two vertices inline.
        if last_a >= 0 {
            let v0_base = vu_addr | S3_LINEAR;
            c.sd(cursor.wrapping_add(0x10), P2_DMA);
            let v0_p3 = (v0_base | UNPACK_CMD) << 32;
            c.sd(cursor, P0_INLINE7);
            c.sd(cursor.wrapping_add(0x08), 0);
            c.sd(cursor.wrapping_add(0x18), v0_p3);
            cursor = cursor.wrapping_add(0x20);
            let prod = mult_low_sx(last_a as u32, VERTEX_STRIDE);
            let ring = peek_slot(c, slot_ib);
            let src = sx(ring.wrapping_add(prod as u32)) as u32;
            copy_vertex(c, cursor, src);
            cursor = cursor.wrapping_add(0x30);
            let prod_b = mult_low_sx(last_b as u32, VERTEX_STRIDE);
            let ring_b = peek_slot(c, slot_ib);
            let src_b = sx(ring_b.wrapping_add(prod_b as u32)) as u32;
            copy_vertex(c, cursor, src_b);
            cursor = cursor.wrapping_add(0x30);
        }

        // Batch footer (4 qwords) and alpha / counter update.
        c.sd(cursor, P0_UNPACK);
        c.sd(cursor.wrapping_add(0x08), 0);
        n = sx((n as u32).wrapping_sub(t6 as u32)) as u64;
        c.sd(cursor.wrapping_add(0x10), 0);
        let cvt = FpuF32::from_i32(t6 as u32 as i32);
        let prod_f = fb * cvt;
        c.sd(cursor.wrapping_add(0x18), mscal_hi);
        fa = fa + prod_f;
        let done = (n as i64) <= 0;
        cursor = cursor.wrapping_add(0x20);
        if !done {
            let sum = sx(start.wrapping_add(t6 as u32));
            let v0 = (sum as u32).wrapping_sub(1);
            n = sx((n as u32).wrapping_add(1)) as u64;
            let rem = sdiv_rem(v0 as i32, 54);
            start = rem as u32;
        }
        let more = n != 0;
        v0_less37 = ((n as i64) < 37) as u64;
        if more {
            if event_due(c) {
                deliver_event_here(c, SHADOW_LOOP_HEAD);
            }
            continue;
        }
        break;
    }

    c.f[12] = fa.0;
    let v = cursor & PACKET_MASK;
    wr32(c, self_lo.wrapping_add(GM_BUF_ADDR), v);
    v
}

// --- PS2GraphicsMan_v90 / DrawBoardWake (0x003883b8). -----------------------------------------

/// `void PS2GraphicsMan_v90(self, a1, n, a3, a4, a5, f0, f1)` (0x003883b8): clear the top
/// render-state blend bits, refresh the view matrices when stale, clear the 0x30-byte GS helper
/// block with `EA_MemSet`, emit the wake ribbons between consecutive rings, queue the deferred
/// packet record when the ring has room, advance the cursor by 0x10 and restore the default render
/// state. Returns the old epilogue's live `v0` (`0x500000` on the normal path).
pub fn draw_board_wake(
    c: &mut Cpu,
    self_full: u64,
    a1_full: u64,
    n_lane: u64,
    a3_full: u64,
    a4_full: u64,
    a5_full: u64,
    fa: FpuF32,
    fb: FpuF32,
) -> R<u64> {
    let self_lo = self_full as u32;
    let top = rd32(c, self_lo.wrapping_add(GM_TOP));
    let w0 = c.lw(top) & 0xffff_ffff_ffff_fc3f | 0xc0;
    c.sw(top, w0);
    let top = rd32(c, self_lo.wrapping_add(GM_TOP));
    let wc = c.lw(top.wrapping_add(RS_WC)) & 0xffff_ffff_c000_0000;
    c.sw(top.wrapping_add(RS_WC), wc);
    if c.lw(self_lo.wrapping_add(GM_MATRICES_VALID)) == 0 {
        call_full(c, UPDATE_VIEW_MATRICES, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    }

    let gp = c.g[GP][0] as u32;
    let dma_block = c.lw(gp.wrapping_add(GP_GS_PACKET));
    let buf_before = rd32(c, self_lo.wrapping_add(GM_BUF_ADDR));
    call_full(
        c,
        EA_MEMSET,
        [dma_block, 0, GS_HELPER_SIZE as u64, 0, 0, 0, 0, 0],
    )?;

    let n_minus_1 = sx((n_lane as u32).wrapping_sub(1));
    if (n_minus_1 as i64) > 0 {
        let mut i: u64 = 0;
        let mut next: u64 = 1;
        loop {
            c.f[12] = fa.0;
            c.f[13] = fb.0;
            call_full(
                c,
                EMIT_BOARD_WAKE_STRIPS,
                [self_full, a1_full, a3_full, a4_full, a5_full, i, next, 0],
            )?;
            i = next;
            let more = (i as i64) < (n_minus_1 as i64);
            next = sx((i as u32).wrapping_add(1));
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, DRAW_LOOP_HEAD);
            }
        }
    }

    let ring = rd32(c, self_lo.wrapping_add(GM_RING));
    let next_buf = rd32(c, self_lo.wrapping_add(GM_BUF_ADDR));
    let count_raw = c.lw(ring);
    if (count_raw as i64) < RING_CAPACITY {
        let top = rd32(c, self_lo.wrapping_add(GM_TOP));
        let a0 = c.lw(top.wrapping_add(RS_W8)) & 0xffff_ffff_ffff_ffe0;
        let flags = c.lw(ring.wrapping_add(RING_FLAGS)) & 0x1f;
        let entries = (ring.wrapping_add(RING_ENTRIES)) | RING_UNCACHED;
        let new_w8 = a0 | flags;
        c.sw(top.wrapping_add(RS_W8), new_w8);
        let count2_raw = c.lw(ring);
        let key = c.lw(ring.wrapping_add(RING_KEY));
        let count_sh = sx((count2_raw as u32).wrapping_shl(RING_ENTRY_SHIFT));
        let new_count = sx((count2_raw as u32).wrapping_add(1));
        let entry = sx((count_sh as u32).wrapping_add(entries)) as u32;
        c.sw(ring, new_count);
        let q0 = rd64_unaligned(c, top);
        let q1 = rd64_unaligned(c, top.wrapping_add(8));
        let w10 = c.lw(top.wrapping_add(0x10));
        wr64_unaligned(c, entry, q0);
        wr64_unaligned(c, entry.wrapping_add(8), q1);
        c.sw(entry.wrapping_add(0x10), w10);
        c.sw(entry.wrapping_add(ENTRY_BUF), buf_before as u64);
        c.sw(entry.wrapping_add(ENTRY_NEXT), next_buf as u64);
        c.sh(entry.wrapping_add(ENTRY_KEY), key);
        c.sh(entry.wrapping_add(ENTRY_FLAG), 0);
    }

    let cursor = rd32(c, self_lo.wrapping_add(GM_BUF_ADDR));
    let new_cursor = cursor.wrapping_add(CURSOR_ADVANCE);
    wr32(c, self_lo.wrapping_add(GM_BUF_ADDR), new_cursor);
    let top = rd32(c, self_lo.wrapping_add(GM_TOP));
    let w0 = c.lw(top) & 0xffff_ffff_ffff_fc3f;
    c.sw(top, w0);
    let top = rd32(c, self_lo.wrapping_add(GM_TOP));
    let wc = c.lw(top.wrapping_add(RS_WC)) & 0xffff_ffff_c000_0000;
    c.sw(top.wrapping_add(RS_WC), wc);
    let top = rd32(c, self_lo.wrapping_add(GM_TOP));
    copy_render_state(c, top, DEFAULT_RENDER_STATE);
    Ok(DRAW_LIVE_V0)
}

// --- PS2GraphicsMan_EmitBoardWakeStrips (0x003885e0). -----------------------------------------

/// `void cPS2GraphicsMan_sendWakeRibbon(self, tbl, start, total, n, ia, ib, fa, fb)`
/// (0x003885e0): emit the board-wake ribbon between vertex rings `ia` and `ib` over `n` vertices
/// starting at `start` (wrapping modulo `total`), writing the GIF/VIF packet blocks into
/// `self+0x5a00`; returns the masked final cursor.
pub fn ps2_graphics_man_emit_board_wake_strips(
    c: &mut Cpu,
    self_lo: u32,
    tbl_lo: u32,
    start_full: u64,
    total_lo: u32,
    n_full: u64,
    ia_lo: u32,
    ib_lo: u32,
    fa_in: FpuF32,
    fb: FpuF32,
) -> u32 {
    let gp = c.g[GP][0] as u32;
    let first_flag = c.lw(gp.wrapping_add(GP_WAKE_RIBBON_FIRST));
    let target_addr = if first_flag == 0 {
        VU_TARGET_B
    } else {
        VU_TARGET_A
    };
    c.sw(gp.wrapping_add(GP_WAKE_RIBBON_FIRST), 0);
    let buf = rd32(c, self_lo.wrapping_add(GM_BUF_ADDR));
    let mut cursor = buf | VU_UNCACHED;
    let mut n = n_full;
    if n == 0 {
        let v = cursor & PACKET_MASK;
        wr32(c, self_lo.wrapping_add(GM_BUF_ADDR), v);
        c.f[12] = fa_in.0;
        return v;
    }
    let vif_addr = target_addr >> 3;
    let mscal_p3 = ((vif_addr | VIF_ADDR_BIAS) as u64) << 32;
    let slot_ia = tbl_lo.wrapping_add(ia_lo.wrapping_shl(2));
    let slot_ib = tbl_lo.wrapping_add(ib_lo.wrapping_shl(2));
    let fb_bits = fb.0 as u64;
    let mut fa = fa_in;
    let mut start = start_full;
    let mut first = true;
    let mut v0_less37 = ((n as i64) < 37) as u64;

    loop {
        let t8: u64 = if v0_less37 != 0 { n } else { 0x24 };
        let mut t4 = sx(total_lo.wrapping_sub(start as u32));
        if (t8 as i64) < (t4 as i64) {
            t4 = t8;
        }
        let t5_raw = sx((t8 as u32).wrapping_sub(t4 as u32));
        let t5_ok = (-1i64 < (t5_raw as i64)) as u64;
        let t5 = if t5_ok == 0 { 0 } else { t5_raw };
        let mut lead: u64 = 1;
        if first {
            lead = start;
            t4 = sx((t4 as u32).wrapping_sub(1));
            start = sx((start as u32).wrapping_add(1));
        }

        // Batch header (8 qwords).
        let fa_sx = sx(fa.0);
        let t8_low = t8 as u32;
        let mut a0 = sx(t8_low << 1);
        let mut v0 = a0 | 0x8000;
        let mut a1 = fa_sx;
        a0 = sx((a0 as u32).wrapping_add(t8_low));
        let v1_prim = WAKE_PRIM;
        a1 <<= 32;
        let mut a2 = v0 | v1_prim;
        a1 |= fb_bits;
        v0 = VIF_C000_46;
        let v1_t8_sh = t8 << 32;
        a2 |= v0;
        a0 |= v1_t8_sh;
        let v0_p0 = P0_DIRECT3;
        let v1_p3 = P3_TAG;
        v0 = 0x412;
        c.sd(cursor, v0_p0);
        c.sd(cursor.wrapping_add(0x18), v1_p3);
        c.sd(cursor.wrapping_add(0x20), a2);
        let mut vu_addr: u64 = 2;
        c.sd(cursor.wrapping_add(0x30), a0);
        c.sd(cursor.wrapping_add(0x38), a1);
        c.sd(cursor.wrapping_add(0x08), 0);
        c.sd(cursor.wrapping_add(0x10), P2_DMA);
        c.sd(cursor.wrapping_add(0x28), v0);
        let lead_neg = (lead as i64) < 0;
        cursor = cursor.wrapping_add(0x40);

        // Ring ia: lead vertex.
        if !lead_neg {
            c.sd(cursor, P0_INLINE4);
            c.sd(cursor.wrapping_add(0x18), WAKE_LEAD_P3);
            let prod = mult_low_sx(lead as u32, VERTEX_STRIDE);
            c.sd(cursor.wrapping_add(0x08), 0);
            vu_addr = 5;
            c.sd(cursor.wrapping_add(0x10), P2_DMA);
            cursor = cursor.wrapping_add(0x20);
            let ring = peek_slot(c, slot_ia);
            let src = sx((prod as u32).wrapping_add(ring)) as u32;
            copy_vertex(c, cursor, src);
            cursor = cursor.wrapping_add(0x30);
        }

        // Ring ia: middle vertices.
        if t4 != 0 {
            let v0_2 = sx((t4 as u32) << 1);
            c.sd(cursor, P0_UNPACK);
            let v0_3 = sx((v0_2 as u32).wrapping_add(t4 as u32));
            c.sd(cursor.wrapping_add(0x08), 0);
            let mut v1_m = sx((v0_3 as u32) << 16);
            c.sd(cursor.wrapping_add(0x10), P2_DMA);
            v1_m |= 0x8000;
            let prod = mult_low_sx(start as u32, VERTEX_STRIDE);
            v1_m |= vu_addr;
            let a1_m = v0_3 | S4_UNCACHED;
            v1_m |= UNPACK_CMD;
            vu_addr = sx((vu_addr as u32).wrapping_add(v0_3 as u32));
            v1_m <<= 32;
            c.sd(cursor.wrapping_add(0x18), v1_m);
            let ring = peek_slot(c, slot_ia);
            c.sd(cursor.wrapping_add(0x28), 0);
            let addr = sx(ring.wrapping_add(prod as u32));
            c.sd(cursor.wrapping_add(0x20), (addr << 32) | a1_m);
            cursor = cursor.wrapping_add(0x30);
        }

        // Ring ia: wrapped vertices.
        if t5 != 0 {
            let v1_2 = sx((t5 as u32) << 1);
            c.sd(cursor, P0_UNPACK);
            let v1_3 = sx((v1_2 as u32).wrapping_add(t5 as u32));
            c.sd(cursor.wrapping_add(0x08), 0);
            let mut v0_r = sx((v1_3 as u32) << 16);
            c.sd(cursor.wrapping_add(0x10), P2_DMA);
            v0_r |= 0x8000;
            let a0_r = v1_3 | S4_UNCACHED;
            v0_r |= vu_addr;
            v0_r |= UNPACK_CMD;
            vu_addr = sx((vu_addr as u32).wrapping_add(v1_3 as u32));
            v0_r <<= 32;
            c.sd(cursor.wrapping_add(0x18), v0_r);
            let ring = peek_slot(c, slot_ia);
            c.sd(cursor.wrapping_add(0x28), 0);
            c.sd(cursor.wrapping_add(0x20), ((ring as u64) << 32) | a0_r);
            cursor = cursor.wrapping_add(0x30);
        }

        // Ring ib: lead vertex.
        if !lead_neg {
            let mut v0_b = 0x30000u64;
            c.sd(cursor, P0_INLINE4);
            v0_b |= 0x8000;
            c.sd(cursor.wrapping_add(0x08), 0);
            v0_b |= vu_addr;
            c.sd(cursor.wrapping_add(0x10), P2_DMA);
            v0_b |= UNPACK_CMD;
            let prod = mult_low_sx(lead as u32, VERTEX_STRIDE);
            v0_b <<= 32;
            vu_addr = sx((vu_addr as u32).wrapping_add(3));
            c.sd(cursor.wrapping_add(0x18), v0_b);
            cursor = cursor.wrapping_add(0x20);
            let ring = peek_slot(c, slot_ib);
            let src = sx(ring.wrapping_add(prod as u32)) as u32;
            copy_vertex(c, cursor, src);
            cursor = cursor.wrapping_add(0x30);
        }

        // Ring ib: middle vertices.
        if t4 != 0 {
            let v0_2 = sx((t4 as u32) << 1);
            c.sd(cursor, P0_UNPACK);
            let v0_3 = sx((v0_2 as u32).wrapping_add(t4 as u32));
            c.sd(cursor.wrapping_add(0x08), 0);
            let mut v1_m = sx((v0_3 as u32) << 16);
            c.sd(cursor.wrapping_add(0x10), P2_DMA);
            v1_m |= 0x8000;
            let prod = mult_low_sx(start as u32, VERTEX_STRIDE);
            v1_m |= vu_addr;
            let a1_m = v0_3 | S4_UNCACHED;
            v1_m |= UNPACK_CMD;
            vu_addr = sx((vu_addr as u32).wrapping_add(v0_3 as u32));
            v1_m <<= 32;
            c.sd(cursor.wrapping_add(0x18), v1_m);
            let ring = peek_slot(c, slot_ib);
            c.sd(cursor.wrapping_add(0x28), 0);
            let addr = sx(ring.wrapping_add(prod as u32));
            c.sd(cursor.wrapping_add(0x20), (addr << 32) | a1_m);
            cursor = cursor.wrapping_add(0x30);
        }

        // Ring ib: wrapped vertices.
        if t5 != 0 {
            let v0_2 = sx((t5 as u32) << 1);
            c.sd(cursor.wrapping_add(0x10), P2_DMA);
            let v0_3 = sx((v0_2 as u32).wrapping_add(t5 as u32));
            c.sd(cursor, P0_UNPACK);
            let v1_r = sx((v0_3 as u32) << 16);
            c.sd(cursor.wrapping_add(0x08), 0);
            let v1_r = v1_r | 0x8000;
            let v0_low = v0_3 | S4_UNCACHED;
            let mut v1_c = vu_addr | v1_r;
            v1_c |= UNPACK_CMD;
            v1_c <<= 32;
            c.sd(cursor.wrapping_add(0x18), v1_c);
            let ring = peek_slot(c, slot_ib);
            c.sd(cursor.wrapping_add(0x28), 0);
            c.sd(cursor.wrapping_add(0x20), ((ring as u64) << 32) | v0_low);
            cursor = cursor.wrapping_add(0x30);
        }

        // Batch footer (4 qwords) and alpha / counter update.
        let cvt = FpuF32::from_i32(t8 as u32 as i32);
        let prod_f = fb * cvt;
        c.sd(cursor, P0_UNPACK);
        c.sd(cursor.wrapping_add(0x08), 0);
        n = sx((n as u32).wrapping_sub(t8 as u32)) as u64;
        c.sd(cursor.wrapping_add(0x10), 0);
        c.sd(cursor.wrapping_add(0x18), mscal_p3);
        cursor = cursor.wrapping_add(0x20);
        fa = fa + prod_f;
        let done = (n as i64) <= 0;
        if !done {
            let sum = sx((start as u32).wrapping_add(t8 as u32));
            let v0 = (sum as u32).wrapping_sub(1);
            n = sx((n as u32).wrapping_add(1)) as u64;
            let rem = sdiv_rem(v0 as i32, total_lo as i32);
            first = false;
            start = sx(rem as u32);
        }
        let more = n != 0;
        v0_less37 = ((n as i64) < 37) as u64;
        if more {
            if event_due(c) {
                deliver_event_here(c, WAKE_LOOP_HEAD);
            }
            continue;
        }
        break;
    }

    c.f[12] = fa.0;
    let v = cursor & PACKET_MASK;
    wr32(c, self_lo.wrapping_add(GM_BUF_ADDR), v);
    v
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_ps2_graphics_man_emit_shadow_strips(c: &mut Cpu) {
    let v = ps2_graphics_man_emit_shadow_strips(
        c,
        arg(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg64(c, 3),
        arg(c, 4),
        arg(c, 5),
        arg64(c, 6) != 0,
        farg(c, 0),
        farg(c, 1),
    );
    c.g[V0][0] = v as u64;
    ret(c);
}

fn a_draw_board_wake(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = draw_board_wake(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        farg(c, 0),
        farg(c, 1),
    );
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ps2_graphics_man_emit_board_wake_strips(c: &mut Cpu) {
    let v = ps2_graphics_man_emit_board_wake_strips(
        c,
        arg(c, 0),
        arg(c, 1),
        arg64(c, 2),
        arg(c, 3),
        arg64(c, 4),
        arg(c, 5),
        arg(c, 6),
        farg(c, 0),
        farg(c, 1),
    );
    c.g[V0][0] = v as u64;
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0038_7ec0,
        a_ps2_graphics_man_emit_shadow_strips,
        "PS2GraphicsMan_EmitShadowStrips",
    ),
    (0x0038_83b8, a_draw_board_wake, "PS2GraphicsMan_v90"),
    (
        0x0038_85e0,
        a_ps2_graphics_man_emit_board_wake_strips,
        "PS2GraphicsMan_EmitBoardWakeStrips",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::Cpu;
    use ssx3_game_base::wake::adopt_wake_verts;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `particle_34`).
    const GATE: u32 = DATA + 0x3ab0;
    const MAGIC: u32 = 0x5e25_003c;

    /// Private fixture range: `DATA + 0x15c_0000 .. DATA + 0x160_0000`.
    const F: u32 = DATA + 0x15c_0000;
    const RESULT: u32 = F;
    const GM: u32 = F + 0x1000;
    const TOP: u32 = F + 0x8000;
    const TABLE: u32 = F + 0x8100;
    const CTRL: u32 = F + 0x8200;
    const JOURNAL: u32 = F + 0x8300;
    const VERT: u32 = F + 0x9000;
    const PACKET: u32 = F + 0x1_0000;
    /// The live deferred-draw ring (`cPS2DeferManager` singleton).
    const LIVE_DEFER: u32 = 0x0080_95f0;
    /// The GS helper block pointer stored at `gp+0x2a94`.
    const DMA_BLOCK: u32 = F + 0x2_0000;

    const CTRL_UPDATE_CALLS: u32 = CTRL + 0x00;
    const CTRL_MEMSET_CALLS: u32 = CTRL + 0x04;
    const CTRL_EMIT_CALLS: u32 = CTRL + 0x08;
    const CTRL_UNWIND_UPDATE: u32 = CTRL + 0x0c;
    const CTRL_UNWIND_MEMSET: u32 = CTRL + 0x10;
    const CTRL_UNWIND_EMIT: u32 = CTRL + 0x14;
    const JOURNAL_UPDATE: u32 = JOURNAL + 0x000;
    const JOURNAL_MEMSET: u32 = JOURNAL + 0x040;
    const JOURNAL_EMIT: u32 = JOURNAL + 0x100;
    const JOURNAL_EMIT_STRIDE: u32 = 0x40;

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_word(r: &mut Rng, seed: u32) -> u64 {
        match seed % 5 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            3 => (r.next_u32() as u64) << 32,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ salt, calls);
        c.bus.write32(GATE, MAGIC);
        c.bus.write64(RESULT, 0);
        r
    }

    // --- Gated fakes. -------------------------------------------------------------------------

    fn fake_update_view_matrices(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_update_view_matrices),
                ssx3_ee::s12::f_0037d968__generated,
            );
        }
        let n = c.bus.read32(CTRL_UPDATE_CALLS).wrapping_add(1);
        c.bus.write32(CTRL_UPDATE_CALLS, n);
        c.bus.write64(JOURNAL_UPDATE, c.g[A0][0]);
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, UPDATE_VIEW_MATRICES, ra);
        if c.bus.read32(CTRL_UNWIND_UPDATE) == n {
            c.pc = 0xdead_0000 | (n << 4);
        }
    }

    fn fake_ea_memset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ea_memset),
                ssx3_ee::s14::f_003e6448__generated,
            );
        }
        let n = c.bus.read32(CTRL_MEMSET_CALLS).wrapping_add(1);
        c.bus.write32(CTRL_MEMSET_CALLS, n);
        for (i, r) in [A0, A1, A2].into_iter().enumerate() {
            c.bus.write64(JOURNAL_MEMSET + 8 * i as u32, c.g[r][0]);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, EA_MEMSET, ra);
        if c.bus.read32(CTRL_UNWIND_MEMSET) == n {
            c.pc = 0xdead_0000 | (n << 4);
        }
    }

    fn fake_emit_board_wake_strips(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_emit_board_wake_strips),
                ssx3_ee::s12::f_003885e0__generated,
            );
        }
        let n = c.bus.read32(CTRL_EMIT_CALLS);
        c.bus.write32(CTRL_EMIT_CALLS, n.wrapping_add(1));
        if n < 8 {
            let base = JOURNAL_EMIT.wrapping_add(JOURNAL_EMIT_STRIDE * n);
            for (i, r) in [A0, A1, A2, A3, T0, T1, T2].into_iter().enumerate() {
                c.bus.write64(base.wrapping_add(8 * i as u32), c.g[r][0]);
            }
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, EMIT_BOARD_WAKE_STRIPS, ra);
        if c.bus.read32(CTRL_UNWIND_EMIT) == n.wrapping_add(1) {
            c.pc = 0xdead_0000 | (n.wrapping_add(1) << 4);
        }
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
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6448),
                fake_ea_memset,
                prev_cell(fake_ea_memset),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_003885E0),
                fake_emit_board_wake_strips,
                prev_cell(fake_emit_board_wake_strips),
            );
        });
    }

    fn old_shadow(c: &mut Cpu) {
        ssx3_ee::s12::f_00387ec0__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_shadow(c: &mut Cpu) {
        a_ps2_graphics_man_emit_shadow_strips(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn old_draw(c: &mut Cpu) {
        ssx3_ee::s12::f_003883b8__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_draw(c: &mut Cpu) {
        a_draw_board_wake(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn old_wake(c: &mut Cpu) {
        ssx3_ee::s12::f_003885e0__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_wake(c: &mut Cpu) {
        a_ps2_graphics_man_emit_board_wake_strips(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn seed_emit_scene(c: &mut Cpu, r: &mut Rng, flag_off: u32, flag: u32) {
        fill(c, r, GM, 0x5a90 / 4);
        fill(c, r, TOP, 0x40 / 4);
        fill(c, r, TABLE, 0x40 / 4);
        fill(c, r, VERT, 0x3000 / 4);
        fill(c, r, PACKET, 0x4000 / 4);
        c.bus.write32(GAME_GP + flag_off, flag);
        for k in 0..16u32 {
            let p = VERT + 0x10 * (r.next_u32() % 16);
            c.bus.write32(TABLE + 4 * k, p);
        }
    }

    // --- PS2GraphicsMan_EmitShadowStrips. -----------------------------------------------------
    // 192 seeds cover: ribbon flag zero/nonzero (target 0x3a08/0x3a00); textured flag zero/nonzero
    // including a high-word-only flag; n = 0,1,2,3,35,36,37,38,54,72,73,100; starts 0..53 including
    // wrap at 50..53 and full-ring head=0 (start 54 never; starts include 50/52/53 with head 0..);
    // batch < n (skip global last pair) and last-batch modulo override; global lastPair.a negative
    // (skip inline) and nonnegative (inline); wrapCount 0,1,>=2 (head trimmed vs wrap-2); alpha
    // accumulation with edge float bits; every packet block and vertex copy. The wrapCount<0 clamp
    // and negative-n loop are not reachable with nonnegative counts (dead in normal use).

    #[test]
    fn ps2_graphics_man_emit_shadow_strips_boundary() {
        fakes::boundary_mapped(
            old_shadow,
            new_shadow,
            192,
            &|c, seed| {
                c.pc = 0x0038_7ec0;
                let mut r = prepare(c, seed, 0x0038_7ec0, 0);
                let flag = match seed % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0x8000_0000,
                    _ => r.next_u32() | 1,
                };
                seed_emit_scene(c, &mut r, GP_TRAIL_RIBBON_FIRST, flag);
                let pair_a: i32 = [0, 5, 53, -1, -7, 10][((seed / 3) % 6) as usize];
                let pair_b: i32 = [0, 1, 52, 53, 7, 20][((seed / 5) % 6) as usize];
                c.bus.write64(
                    TRAIL_LAST_PAIR,
                    ((pair_b as u32 as u64) << 32) | pair_a as u32 as u64,
                );
                let count =
                    [0u32, 1, 2, 3, 35, 36, 37, 38, 54, 72, 73, 100][((seed / 8) % 12) as usize];
                let start = [0u32, 1, 2, 5, 10, 50, 52, 53][(seed % 8) as usize];
                let ia = (seed / 2) % 6;
                let ib = (seed / 3) % 6;
                let buf = PACKET + ((seed % 4) * 0x10);
                c.bus.write32(GM + GM_BUF_ADDR, buf);
                let flag_t2: u64 = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 0x1_0000_0000,
                    3 => 0xffff_ffff_ffff_ffff,
                    _ => ((r.next_u32() as u64) << 32) | 1,
                };
                c.g[A0][0] = high_word(&mut r, seed) | GM as u64;
                c.g[A1][0] = high_word(&mut r, seed / 2) | TABLE as u64;
                c.g[A2][0] = (high_word(&mut r, seed / 3) & !0xffff_ffffu64) | start as u64;
                c.g[A3][0] = count as u64;
                c.g[T0][0] = (high_word(&mut r, seed / 4) & !0xffff_ffffu64) | ia as u64;
                c.g[T1][0] = (high_word(&mut r, seed / 5) & !0xffff_ffffu64) | ib as u64;
                c.g[T2][0] = flag_t2;
                let fa_bits = match seed % 5 {
                    0 => r.edge_f32(),
                    1 => 0,
                    2 => 0x3f80_0000,
                    3 => 0xbf80_0000,
                    _ => r.next_u32(),
                };
                let fb_bits = match seed % 4 {
                    0 => r.edge_f32(),
                    1 => 0,
                    2 => 0x4049_0fdb,
                    _ => r.next_u32(),
                };
                c.f[12] = fa_bits;
                c.f[13] = fb_bits;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_EmitBoardWakeStrips. --------------------------------------------------
    // 192 seeds cover: wake flag zero/nonzero (target 0x3a08/0x3a00, flag cleared); n = 0 and the
    // 12 bounded counts; batch=min(n,36) both arms; m=min(c, total-start) both arms (lim < c and
    // c <= lim; lim 0 with total=start); first batch lead=start (positive, high-word-positive and
    // negative/high-bit so both lead<0 skip and lead>=0 inline blocks run) and later iterations
    // lead=1; wrap r=0 and r>0 for both rings; modulo update with totals 0,1,2,3,5,54 (total=0
    // exercising the old div-by-zero remainder); alpha accumulation with edge float bits. The
    // r<0 clamp is not reachable for these bounded nonnegative counts.

    #[test]
    fn ps2_graphics_man_emit_board_wake_strips_boundary() {
        fakes::boundary_mapped(
            old_wake,
            new_wake,
            192,
            &|c, seed| {
                c.pc = 0x0038_85e0;
                let mut r = prepare(c, seed, 0x0038_85e0, 0);
                let flag = match seed % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0x8000_0000,
                    _ => r.next_u32() | 1,
                };
                seed_emit_scene(c, &mut r, GP_WAKE_RIBBON_FIRST, flag);
                // Odd seeds hold the vertex block as a typed `WakeVerts` at `VERT`, with the ring
                // table pointing at its 0x30-byte vertex boundaries (after every raw write).
                if seed % 2 == 1 {
                    for k in 0..16u32 {
                        c.bus
                            .write32(TABLE + 4 * k, VERT + 0x30 * ((seed / 2 + 5 * k) % 16));
                    }
                    c.note_block(VERT, 0x1e00);
                    adopt_wake_verts(c, VERT);
                }
                let count =
                    [0u32, 1, 2, 3, 35, 36, 37, 38, 54, 72, 73, 100][((seed / 8) % 12) as usize];
                let start_low = [0u32, 1, 2, 5, 10, 20, 50, 53][(seed % 8) as usize];
                let start_full = match (seed / 3) % 5 {
                    0 => start_low as u64,
                    1 => 0x1234_5678_0000_0000 | start_low as u64,
                    2 => 0xffff_ffff_0000_0000 | start_low as u64,
                    3 => 0x8000_0000_0000_0000 | start_low as u64,
                    _ => ((r.next_u32() as u64) << 32) | start_low as u64,
                };
                let total = [0u32, 1, 2, 3, 5, 54, 30, 4][((seed / 5) % 8) as usize];
                let ia = (seed / 2) % 6;
                let ib = (seed / 3) % 6;
                let buf = PACKET + ((seed % 4) * 0x10);
                c.bus.write32(GM + GM_BUF_ADDR, buf);
                c.g[A0][0] = high_word(&mut r, seed) | GM as u64;
                c.g[A1][0] = high_word(&mut r, seed / 2) | TABLE as u64;
                c.g[A2][0] = start_full;
                c.g[A3][0] = (high_word(&mut r, seed / 3) & !0xffff_ffffu64) | total as u64;
                c.g[T0][0] = count as u64;
                c.g[T1][0] = (high_word(&mut r, seed / 4) & !0xffff_ffffu64) | ia as u64;
                c.g[T2][0] = (high_word(&mut r, seed / 5) & !0xffff_ffffu64) | ib as u64;
                let fa_bits = match seed % 5 {
                    0 => r.edge_f32(),
                    1 => 0,
                    2 => 0x3f80_0000,
                    3 => 0xbf80_0000,
                    _ => r.next_u32(),
                };
                let fb_bits = match seed % 4 {
                    0 => r.edge_f32(),
                    1 => 0,
                    2 => 0x4049_0fdb,
                    _ => r.next_u32(),
                };
                c.f[12] = fa_bits;
                c.f[13] = fb_bits;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_v90 / DrawBoardWake. --------------------------------------------------
    // 200 seeds cover: texReady nonzero (skip) and zero (UpdateViewMatrices call with whole 64-bit
    // self lane, journaled); EA_MemSet call with the sign-extended gp+0x2a94 pointer; strip count
    // n = 0,1 (no loop) and 2,3,4 (1..3 EmitBoardWakeStrips calls, whole a0..a3/t0..t2 arguments
    // and f12/f13 forwarded); ring counts 0,1,5,2599,2600,2601,0xffffffff,0x80000000,0x7fffffff
    // (queue vs skip and wrapped entry addresses); top aliasing the ring count on a few seeds;
    // default-state copy to top and cursor advance; unwind paths at UpdateViewMatrices, EA_MemSet
    // and EmitBoardWakeStrips (seeds 20,21,44,46,48). The old loop event back edge is never due at
    // 60 Hz.

    #[test]
    fn draw_board_wake_boundary() {
        install_fakes();
        let setup = |c: &mut Cpu, seed: u32| {
            c.pc = 0x0038_83b8;
            let mut r = prepare(c, seed, 0x0038_83b8, 0);
            fill(c, &mut r, GM, 0x6c00 / 4);
            fill(c, &mut r, TOP, 0x40 / 4);
            fill(c, &mut r, CTRL, 0x30 / 4);
            fill(c, &mut r, JOURNAL, 0x400 / 4);
            fill(c, &mut r, LIVE_DEFER.wrapping_sub(0x10), 0x20 / 4);
            fill(c, &mut r, LIVE_DEFER, 0x80 / 4);
            fill(c, &mut r, LIVE_DEFER + RING_ENTRIES, 0x400 / 4);
            fill(c, &mut r, DEFAULT_RENDER_STATE, 5);
            c.bus.write32(CTRL_UNWIND_UPDATE, u32::MAX);
            c.bus.write32(CTRL_UNWIND_MEMSET, u32::MAX);
            c.bus.write32(CTRL_UNWIND_EMIT, u32::MAX);
            if seed == 20 {
                c.bus.write32(CTRL_UNWIND_UPDATE, 1);
            }
            if seed == 21 {
                c.bus.write32(CTRL_UNWIND_MEMSET, 1);
            }
            if seed == 44 {
                c.bus.write32(CTRL_UNWIND_EMIT, 1);
            }
            if seed == 46 {
                c.bus.write32(CTRL_UNWIND_EMIT, 2);
            }
            if seed == 48 {
                c.bus.write32(CTRL_UNWIND_EMIT, 2);
            }
            let dma = if seed % 3 == 0 {
                0x8000_0000 | DMA_BLOCK
            } else {
                DMA_BLOCK
            };
            c.bus.write32(GAME_GP + GP_GS_PACKET, dma);
            let top = if seed % 17 == 16 {
                LIVE_DEFER.wrapping_sub(8)
            } else {
                TOP
            };
            c.bus.write32(GM + GM_TOP, top);
            c.bus.write32(GM + GM_RING, LIVE_DEFER);
            c.bus
                .write32(GM + GM_MATRICES_VALID, ((seed / 10) % 2) as u32);
            let buf = PACKET + ((seed % 4) * 0x10);
            c.bus.write32(GM + GM_BUF_ADDR, buf);
            let counts = [
                0u32,
                1,
                5,
                2599,
                2600,
                2601,
                0xffff_ffff,
                0x8000_0000,
                0x7fff_ffff,
                r.next_u32() % 2600,
            ];
            let count = counts[(seed % 10) as usize];
            c.bus.write32(LIVE_DEFER + RING_COUNT, count);
            c.bus.write32(LIVE_DEFER + RING_KEY, r.next_u32());
            c.bus.write32(LIVE_DEFER + RING_FLAGS, r.next_u32());
            let n_lane =
                ((full64(&mut r) & 0xffff_ffff_0000_0000) | (((seed / 10) % 5) as u64)) as u64;
            let self_full = high_word(&mut r, seed) | GM as u64;
            let a1_full = match seed % 4 {
                0 => full64(&mut r),
                1 => high_word(&mut r, seed / 2) | (PACKET as u64),
                2 => (TABLE as u64) | 0x1234_0000_0000_0000,
                _ => full64(&mut r),
            };
            let a3_full = full64(&mut r);
            let a4_full = full64(&mut r);
            let a5_full = full64(&mut r);
            c.g[A0][0] = self_full;
            c.g[A1][0] = a1_full;
            c.g[A2][0] = n_lane;
            c.g[A3][0] = a3_full;
            c.g[T0][0] = a4_full;
            c.g[T1][0] = a5_full;
            c.g[T2][0] = full64(&mut r);
            c.f[12] = match seed % 4 {
                0 => r.edge_f32(),
                1 => 0,
                2 => 0x3f80_0000,
                _ => r.next_u32(),
            };
            c.f[13] = match seed % 3 {
                0 => r.edge_f32(),
                1 => 0x4049_0fdb,
                _ => r.next_u32(),
            };
        };
        fakes::boundary(old_draw, new_draw, 200, &setup);
        // And with each call in turn not coming back.
        fakes::boundary_mapped_unwinding(
            old_draw,
            new_draw,
            120,
            6,
            &setup,
            |_, _| fakes::Map::Keep,
            &[],
        );
    }
}
