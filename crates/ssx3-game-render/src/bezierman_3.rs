//! `bezierman_3` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-bezierman-3`): the Bezier patch manager's debug grid, projective-light
//! pass emitter and patch-queue clear from `src/render/bezierman.cpp`.
//!
//! The renderer, its projective-texture array, current draw state, defer manager and the
//! queued patch entries stay in guest RAM at their real layouts and are reached through the
//! named offsets below. Calls into code that is still register-level (the graphics manager's
//! `RenderLineStrip` slot 73 at `vt+0x248`/`0x24c`) stay `call_full` calls by address with whole
//! 64-bit argument lanes, so the call logs match the generated body's; the v-table and slot are
//! read fresh before every strip call.
//!
//! `PS2BezierMan_DebugDrawGrid` builds its 64-entry `tBxVertex` array (`0x30` bytes each) in lent
//! guest memory (`scratch::lend`) for the `RenderLineStrip` calls, which read it; the body never
//! reads it back.
//!
//! Floats: none. Every vertex, packet and state word is moved as raw bits; the only constant is
//! `1.0f` (`0x3f80_0000`). `PS2BezierMan_EmitPatchProjectorPasses` mirrors the old body's 20-byte
//! current-state copy (two unaligned `ldl`/`ldr` + `sdl`/`sdr` qword pairs and one word) with the
//! same snapshot qword/word unaligned copy, so a halfword-aligned draw-state pointer copies the
//! same bytes.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the lent vertex buffer), stale argument registers for callees that ignore them, and event
//! back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures never
//! make an event due). Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `gp + 0x2a90`: `cGraphicsMan_TheGraphicsMan` (the PS2 graphics manager singleton).
const GP_GRAPHICS_MAN: u32 = 0x2a90;

/// `cPS2GraphicsMan` fields.
const GFX_CURRENT_DRAW_STATE: u32 = 0xe84;
const GFX_NUM_SHDW: u32 = 0x13ec;
const GFX_PROJ_TEXTURES: u32 = 0x13f0;
const GFX_DEFER_MAN: u32 = 0x18f0;
const GFX_VTABLE: u32 = 0x10d8;

/// `tProjTexInfo` fields.
const PROJ_TEX_STRIDE: u32 = 0xa0;
const PROJ_TEX_PROJ_MAT: u32 = 0x50;
const PROJ_TEX_TEXID: u32 = 0x94;

/// `sDrawState` fields.
const STATE_BIT_GROUPS: u32 = 0x00;
const STATE_TEXID_1: u32 = 0x12;

/// `cPS2DeferManager` fields.
const RING_COUNT: u32 = 0x00;
const RING_SUBMITS: u32 = 0x80;
const RING_HI_BASE: u32 = 0x68000;
const RING_ACTIVE_VIEW: u32 = 0x1cc0;
const RING_ACTIVE_PORT: u32 = 0x1cc4;
const RING_MAX_SUBMITS: i64 = 2600;

/// `tDeferSubmit` fields.
const SUBMIT_PACKET: u32 = 0x14;
const SUBMIT_TAIL: u32 = 0x18;
const SUBMIT_VIEW_INDEX: u32 = 0x1c;
const SUBMIT_CONTINUATION: u32 = 0x1e;

/// `tBezierPatchEntry` field used by the projector pass (`mClip` / program index).
const PATCH_EXTRA: u32 = 0x04;

/// The uncached alias ORed into packet and defer-record addresses.
const UNCACHED_ALIAS: u32 = 0x3000_0000;

/// The graphics manager's `RenderLineStrip` slot (`{ i16 delta; i16; u32 fn }`).
const RENDER_LINE_STRIP_SLOT: u32 = 0x248;

/// `tBxVertex` (0x30 bytes) fields.
const VERTEX_STRIDE: u32 = 0x30;
const VERTEX_U: u32 = 0x00;
const VERTEX_V: u32 = 0x04;
const VERTEX_ONE: u32 = 0x08;
const VERTEX_R: u32 = 0x10;
const VERTEX_G: u32 = 0x14;
const VERTEX_B: u32 = 0x18;
const VERTEX_A: u32 = 0x1c;
const VERTEX_P: u32 = 0x20;
const VERTEX_ONE_BITS: u32 = 0x3f80_0000;
const VERTEX_COLOUR: u32 = 0x80;

/// `t3Vector` and `t2Vector` element strides.
const POINT_STRIDE: u32 = 0x0c;
const UV_STRIDE: u32 = 0x08;

/// `cPS2BezierMan` patch queue counters, cleared by `PS2BezierMan_BeginPass`.
const PATCH_COUNT_4X4: u32 = 0x0458;
const PATCH_COUNT_6X6: u32 = 0x3c9c;
const PATCH_COUNT_8X8: u32 = 0x4a60;
const PATCH_COUNT_MIXED: u32 = 0x4d84;

/// The debug grid's vertex array: 64 `tBxVertex` entries, lent to `RenderLineStrip`.
const DEBUG_GRID_VERTICES: u32 = 64 * VERTEX_STRIDE;

/// Loop heads for back-edge event delivery.
const DEBUG_GRID_ROW_LOOP_HEAD: u32 = 0x0038_c5d8;
const DEBUG_GRID_ROW_VERTEX_HEAD: u32 = 0x0038_c608;
const DEBUG_GRID_COL_LOOP_HEAD: u32 = 0x0038_c6a0;
const DEBUG_GRID_COL_VERTEX_HEAD: u32 = 0x0038_c6d0;
const EMIT_PROJECTOR_LOOP_HEAD: u32 = 0x0038_d4d0;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.bus.write32(a, v);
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

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- PS2BezierMan_DebugDrawGrid (0x0038c590). -------------------------------------------------

/// Fill one `tBxVertex` at `dst` from the point at `point` and the UV at `uv` (raw words).
fn set_grid_vertex(c: &mut Cpu, dst: u32, point: u32, uv: u32) {
    let u = rd32(c, uv);
    let v = rd32(c, uv.wrapping_add(4));
    let x = rd32(c, point);
    let y = rd32(c, point.wrapping_add(4));
    let z = rd32(c, point.wrapping_add(8));
    wr32(c, dst.wrapping_add(VERTEX_U), u);
    wr32(c, dst.wrapping_add(VERTEX_V), v);
    wr32(c, dst.wrapping_add(VERTEX_ONE), VERTEX_ONE_BITS);
    wr32(c, dst.wrapping_add(VERTEX_P), x);
    wr32(c, dst.wrapping_add(VERTEX_P + 4), y);
    wr32(c, dst.wrapping_add(VERTEX_P + 8), z);
    wr32(c, dst.wrapping_add(VERTEX_P + 0xc), VERTEX_ONE_BITS);
    for off in [VERTEX_R, VERTEX_G, VERTEX_B, VERTEX_A] {
        wr32(c, dst.wrapping_add(off), VERTEX_COLOUR);
    }
}

/// Call the graphics manager's `RenderLineStrip(n, frame, 0)` virtual slot with the current
/// v-table and signed slot delta.
fn render_line_strip(c: &mut Cpu, gfx: u32, n_full: u64, frame: u32) -> R<()> {
    let vt = rd32(c, gfx.wrapping_add(GFX_VTABLE));
    let slot = vt.wrapping_add(RENDER_LINE_STRIP_SLOT);
    let delta = c.bus.read16(slot) as i16 as i32 as u32;
    let target = rd32(c, slot.wrapping_add(4));
    let this = sx(gfx.wrapping_add(delta));
    call_full(c, target, [this, n_full, sx(frame), 0, 0, 0, 0, 0])?;
    Ok(())
}

/// `void PS2BezierMan_DebugDrawGrid(t3Vector* pts, t2Vector* uvs, int n)`
/// (0x0038c590, `drawPatchGridLines`): turn the n x n grid into vertices (position, UV, constant
/// colour 0x80) and draw every row and then every column as a line strip. No call for n <= 0.
pub fn ps2_bezier_man_debug_draw_grid(
    c: &mut Cpu,
    pts_full: u64,
    uvs_full: u64,
    n_full: u64,
) -> R<()> {
    let pts = pts_full as u32;
    let uvs = uvs_full as u32;
    let n_low = n_full as u32;
    let n_signed = n_full as i64;

    lend(c, DEBUG_GRID_VERTICES, |c, frame| -> R<()> {
        let gp = c.g[GP][0] as u32;
        let gfx = rd32(c, gp.wrapping_add(GP_GRAPHICS_MAN));

        // Row strips.
        let mut index: u64 = 0;
        if n_signed > 0 {
            loop {
                let next = sx((index as u32).wrapping_add(1));
                if n_signed > 0 {
                    let rn = (index as u32).wrapping_mul(n_low);
                    let mut point = pts.wrapping_add(rn.wrapping_mul(POINT_STRIDE));
                    let mut uv = uvs.wrapping_add(rn.wrapping_shl(3));
                    let mut remaining = n_full;
                    let mut dst = frame;
                    loop {
                        set_grid_vertex(c, dst, point, uv);
                        remaining = sx((remaining as u32).wrapping_sub(1));
                        point = point.wrapping_add(POINT_STRIDE);
                        uv = uv.wrapping_add(UV_STRIDE);
                        dst = dst.wrapping_add(VERTEX_STRIDE);
                        if remaining == 0 {
                            break;
                        }
                        if event_due(c) {
                            deliver_event_here(c, DEBUG_GRID_ROW_VERTEX_HEAD);
                        }
                    }
                }
                render_line_strip(c, gfx, n_full, frame)?;
                index = next;
                if !((index as i64) < n_signed) {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, DEBUG_GRID_ROW_LOOP_HEAD);
                }
            }
        }

        // Column strips.
        let mut index: u64 = 0;
        if n_signed > 0 {
            loop {
                let next = sx((index as u32).wrapping_add(1));
                if n_signed > 0 {
                    let col = index as u32;
                    let uv_step = n_low.wrapping_shl(3);
                    let mut uv = uvs.wrapping_add(col.wrapping_shl(3));
                    let mut point_index = col;
                    let mut remaining = n_full;
                    let mut dst = frame;
                    loop {
                        let point = pts.wrapping_add(point_index.wrapping_mul(POINT_STRIDE));
                        set_grid_vertex(c, dst, point, uv);
                        point_index = point_index.wrapping_add(n_low);
                        remaining = sx((remaining as u32).wrapping_sub(1));
                        uv = uv.wrapping_add(uv_step);
                        dst = dst.wrapping_add(VERTEX_STRIDE);
                        if remaining == 0 {
                            break;
                        }
                        if event_due(c) {
                            deliver_event_here(c, DEBUG_GRID_COL_VERTEX_HEAD);
                        }
                    }
                }
                render_line_strip(c, gfx, n_full, frame)?;
                index = next;
                if !((index as i64) < n_signed) {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, DEBUG_GRID_COL_LOOP_HEAD);
                }
            }
        }

        Ok(())
    })
}

// --- PS2BezierMan_EmitPatchProjectorPasses (0x0038d448). ---------------------------------------

/// `void PS2BezierMan_EmitPatchProjectorPasses(self, int kind, void* tbl, sPatch* patch,
/// unsigned lights, unsigned* handle)` (0x38d448, `cPS2BezierMan::addProjectorPasses`): for each
/// projective texture `i < mNumShdw` whose mask bit is set, bind its texture id as context 1,
/// set the draw-state bits to 0x30, write the 0x70-byte VIF packet (light projection matrix +
/// program address) at `*handle | 0x30000000`, record the state and packet in the defer ring when
/// it holds fewer than 2600 entries, and advance `*handle` past the packet and its link tag.
/// `self` and `kind` are unused.
pub fn ps2_bezier_man_emit_patch_projector_passes(
    c: &mut Cpu,
    tbl: u32,
    patch: u32,
    mask: u32,
    handle: u32,
) {
    let gp = c.g[GP][0] as u32;
    let gfx = rd32(c, gp.wrapping_add(GP_GRAPHICS_MAN));
    let num_shdw = c.lw(gfx.wrapping_add(GFX_NUM_SHDW));
    let extra = rd32(c, patch.wrapping_add(PATCH_EXTRA));
    if num_shdw == 0 {
        return;
    }
    let program_table = tbl.wrapping_add(extra.wrapping_mul(8));

    let mut i: u64 = 0;
    loop {
        let bit = (mask.wrapping_shr((i as u32) & 31)) & 1;
        if bit != 0 {
            let info = gfx
                .wrapping_add(GFX_PROJ_TEXTURES)
                .wrapping_add((i as u32).wrapping_mul(PROJ_TEX_STRIDE));
            let tex_id = rd32(c, info.wrapping_add(PROJ_TEX_TEXID));
            let state_ptr = rd32(c, gfx.wrapping_add(GFX_CURRENT_DRAW_STATE));
            let buf = rd32(c, handle);
            c.bus
                .write16(state_ptr.wrapping_add(STATE_TEXID_1), tex_id as u16);
            let cursor = buf | UNCACHED_ALIAS;
            let matrix_dst = cursor.wrapping_add(0x20);

            let state_for_bits = rd32(c, gfx.wrapping_add(GFX_CURRENT_DRAW_STATE));
            let w0 = rd32(c, state_for_bits);
            wr32(c, state_for_bits, (w0 & !0x30) | 0x30);

            c.bus.write64(cursor, 0x0000_0000_1000_0006);
            c.bus.write64(cursor.wrapping_add(0x08), 0);
            c.bus.write64(cursor.wrapping_add(0x10), 0x2000_0000);
            c.bus
                .write64(cursor.wrapping_add(0x18), 0x6c04_8080_0000_0000);

            let proj_mat = info.wrapping_add(PROJ_TEX_PROJ_MAT);
            let mat = [
                c.bus.read128(proj_mat),
                c.bus.read128(proj_mat.wrapping_add(0x10)),
                c.bus.read128(proj_mat.wrapping_add(0x20)),
                c.bus.read128(proj_mat.wrapping_add(0x30)),
            ];
            for (lane, quad) in mat.into_iter().enumerate() {
                c.bus
                    .write128(matrix_dst.wrapping_add(0x10 * lane as u32), quad);
            }

            c.bus.write64(cursor.wrapping_add(0x60), 0);
            let program = rd32(c, program_table.wrapping_add(0x30));
            let program_tag = ((program | 0x1400_0000) as u64) << 32;
            c.bus.write64(cursor.wrapping_add(0x68), program_tag);

            let next_cursor = sx(cursor.wrapping_add(0x70));
            let next = next_cursor & 0x0fff_ffff;
            wr32(c, handle, next as u32);

            let ring = rd32(c, gfx.wrapping_add(GFX_DEFER_MAN));
            let count = c.lw(ring.wrapping_add(RING_COUNT)) as i64;
            let state2 = rd32(c, gfx.wrapping_add(GFX_CURRENT_DRAW_STATE));
            if count < RING_MAX_SUBMITS {
                let ring_hi = ring.wrapping_add(RING_HI_BASE);
                let w2 = rd32(c, state2.wrapping_add(STATE_BIT_GROUPS + 8));
                let port = rd32(c, ring_hi.wrapping_add(RING_ACTIVE_PORT));
                let submit_base = ring.wrapping_add(RING_SUBMITS) | UNCACHED_ALIAS;
                wr32(
                    c,
                    state2.wrapping_add(STATE_BIT_GROUPS + 8),
                    (w2 & !0x1f) | (port & 0x1f),
                );

                let count_low = c.lw(ring.wrapping_add(RING_COUNT)) as u32;
                let active_view = rd32(c, ring_hi.wrapping_add(RING_ACTIVE_VIEW));
                let rec = count_low.wrapping_shl(7).wrapping_add(submit_base);
                wr32(c, ring.wrapping_add(RING_COUNT), count_low.wrapping_add(1));

                // Snapshot the 0x14-byte draw state (two unaligned qwords and one word) before
                // storing the record fields.
                let q0 = rd64_unaligned(c, state2);
                let q1 = rd64_unaligned(c, state2.wrapping_add(8));
                let last_word = rd32(c, state2.wrapping_add(0x10));
                wr64_unaligned(c, rec, q0);
                wr64_unaligned(c, rec.wrapping_add(8), q1);
                wr32(c, rec.wrapping_add(0x10), last_word);
                // The remaining old record stores: flag, packet, tail, view index.
                c.bus.write16(rec.wrapping_add(SUBMIT_CONTINUATION), 1);
                wr32(c, rec.wrapping_add(SUBMIT_PACKET), buf);
                wr32(c, rec.wrapping_add(SUBMIT_TAIL), next as u32);
                c.bus
                    .write16(rec.wrapping_add(SUBMIT_VIEW_INDEX), active_view as u16);
            }
            // Room for the link tag that `RenderFrame` writes after the packet.
            let end = rd32(c, handle);
            wr32(c, handle, end.wrapping_add(0x10));
        }

        let num = c.lw(gfx.wrapping_add(GFX_NUM_SHDW));
        i = sx((i as u32).wrapping_add(1));
        if !(i < num) {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, EMIT_PROJECTOR_LOOP_HEAD);
        }
    }
}

// --- PS2BezierMan_BeginPass (0x0038b178). -----------------------------------------------------

/// `void PS2BezierMan_BeginPass(cPS2BezierMan* self)` (0x0038b178, `cPS2BezierMan::ClearPatches`):
/// zero the four patch-queue counters of the Bezier manager.
pub fn ps2_bezier_man_begin_pass(c: &mut Cpu, this: u32) {
    wr32(c, this.wrapping_add(PATCH_COUNT_MIXED), 0);
    wr32(c, this.wrapping_add(PATCH_COUNT_4X4), 0);
    wr32(c, this.wrapping_add(PATCH_COUNT_6X6), 0);
    wr32(c, this.wrapping_add(PATCH_COUNT_8X8), 0);
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_debug_draw_grid(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_bezier_man_debug_draw_grid(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_emit_patch_projector_passes(c: &mut Cpu) {
    let ra = c.g[RA][0];
    ps2_bezier_man_emit_patch_projector_passes(c, arg(c, 2), arg(c, 3), arg(c, 4), arg(c, 5));
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_begin_pass(c: &mut Cpu) {
    let ra = c.g[RA][0];
    ps2_bezier_man_begin_pass(c, arg(c, 0));
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

/// The replacements of this unit: (address, adapter, name).
/// PS2BezierMan_EmitPatchProjectorPasses called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_emit_patch_projector_passes(
    c: &mut Cpu,
    x2: u32,
    x3: u32,
    x4: u32,
    x5: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0038d448;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_emit_patch_projector_passes)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, 0, x2, x3, x4, x5]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [0, 0, x2 as u64, x3 as u64, x4 as u64, x5 as u64, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::T1][0] = ssx3_ee_rt::cpu::sx(x5);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        ps2_bezier_man_emit_patch_projector_passes(c, x2, x3, x4, x5);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0038_c590, a_debug_draw_grid, "PS2BezierMan_DebugDrawGrid"),
    (
        0x0038_d448,
        a_emit_patch_projector_passes,
        "PS2BezierMan_EmitPatchProjectorPasses",
    ),
    (0x0038_b178, a_begin_pass, "PS2BezierMan_BeginPass"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `bezierman_3`).
    const GATE: u32 = DATA + 0x3720;
    const MAGIC: u32 = 0x5e25_0003;

    /// This module's private fixture range: `DATA + 0x78_0000 .. 0x7c_0000`.
    const F: u32 = DATA + 0x78_0000;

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

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put32(c, GATE, MAGIC);
        r
    }

    fn delta_for(seed: u32, r: &mut Rng) -> i16 {
        match seed % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & !3,
        }
    }

    // --- PS2BezierMan_DebugDrawGrid. ---------------------------------------------------------
    // Branches: n <= 0 (both loops skipped, no call) vs n > 0; row strips and column strips;
    // inner vertex-loop continue/exit and outer loop continue/exit for both passes; signed slot
    // deltas (0, +4, -4, 0x7ffc, i16::MIN, random aligned) and targets FAKE/FAKE+0x10. The whole
    // 64-bit n lane is compared signed: negative values with a nonzero low word (high word set)
    // take the skip path while canonical 1..4 run the strips bounded (a positive noncanonical n
    // would make the generated outer loop run billions of times). The redundant inner
    // `n <= 0` guard of the generated body cannot be taken once the outer loop is entered with
    // fixed S0; event back-edge delivery is not reached in these 60 Hz fixtures.

    const GRID_GFX: u32 = F + 0x0000;
    const GRID_VT: u32 = F + 0x1000;
    const GRID_POINTS: u32 = F + 0x4000;
    const GRID_UVS: u32 = F + 0x6000;

    fn new_debug_draw_grid(c: &mut Cpu) {
        a_debug_draw_grid(c);
    }

    #[test]
    fn ps2_bezier_man_debug_draw_grid_boundary() {
        fakes::boundary(new_debug_draw_grid, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0038_c590);
            let n: u64 = [
                0,
                1,
                2,
                3,
                4,
                0xffff_ffff_ffff_fffe,
                0xdead_beef_0000_0003,
                u64::MAX,
            ][seed as usize % 8];
            fill(c, &mut r, GRID_GFX, 0x1100 / 4);
            for i in 0..0xa0u32 {
                put32(c, GRID_VT + 4 * i, FAKE);
            }
            let delta = delta_for(seed, &mut r);
            c.bus
                .write16(GRID_VT + RENDER_LINE_STRIP_SLOT, delta as u16);
            put32(
                c,
                GRID_VT + RENDER_LINE_STRIP_SLOT + 4,
                if seed % 3 == 0 { FAKE + 0x10 } else { FAKE },
            );
            put32(c, GRID_GFX + GFX_VTABLE, GRID_VT);
            put32(c, GAME_GP + GP_GRAPHICS_MAN, GRID_GFX);
            fill(c, &mut r, GRID_POINTS, 0x400 / 4);
            fill(c, &mut r, GRID_UVS, 0x300 / 4);

            c.g[A0][0] = high_bits(&mut r, seed) | GRID_POINTS as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | GRID_UVS as u64;
            c.g[A2][0] = n;
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- PS2BezierMan_EmitPatchProjectorPasses. ----------------------------------------------
    // Branches: mNumShdw == 0 (early return) vs 1..8 iterations; mask bit clear and set; ring
    // count below and above 2600 (record queued vs skipped, packet and handle still written);
    // active-port bits masked into w2; active view copied as the record key; program-table index
    // `extra` 0..3; aligned and halfword-aligned current draw state (unaligned ldl/ldr copy);
    // negative/high texture ids; high garbage on the unused self/kind and all four arguments.
    // Event back-edge delivery is not reached in these 60 Hz fixtures.

    const EMIT_GFX: u32 = F + 0x0000;
    const EMIT_RING: u32 = F + 0x2000;
    const EMIT_TABLE: u32 = F + 0x8000;
    const EMIT_PATCH: u32 = F + 0x9000;
    const EMIT_HANDLE: u32 = F + 0x9100;
    const EMIT_STATE: u32 = F + 0xa000;
    const EMIT_PACKET: u32 = F + 0xb000;

    fn new_emit_patch_projector_passes(c: &mut Cpu) {
        a_emit_patch_projector_passes(c);
    }

    #[test]
    fn ps2_bezier_man_emit_patch_projector_passes_boundary() {
        fakes::boundary_mapped(
            new_emit_patch_projector_passes,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0038_d448);
                fill(c, &mut r, EMIT_GFX, 0x1900 / 4);
                let num_shdw = match seed % 9 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    _ => 8,
                };
                put32(c, GAME_GP + GP_GRAPHICS_MAN, EMIT_GFX);
                put32(c, EMIT_GFX + GFX_NUM_SHDW, num_shdw);
                let state = if seed % 2 == 0 {
                    EMIT_STATE
                } else {
                    EMIT_STATE + 4
                };
                put32(c, EMIT_GFX + GFX_CURRENT_DRAW_STATE, state);
                fill(c, &mut r, EMIT_STATE, 0x20 / 4);
                put32(c, EMIT_GFX + GFX_DEFER_MAN, EMIT_RING);

                let count = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 2599,
                    4 => 2600,
                    _ => 3000,
                };
                put32(c, EMIT_RING + RING_COUNT, count);
                put32(c, EMIT_RING + RING_HI_BASE + RING_ACTIVE_PORT, r.next_u32());
                put32(c, EMIT_RING + RING_HI_BASE + RING_ACTIVE_VIEW, r.next_u32());
                fill(c, &mut r, EMIT_RING + RING_SUBMITS, 0x280 / 4);

                fill(c, &mut r, EMIT_TABLE, 0x80 / 4);
                fill(c, &mut r, EMIT_PATCH, 0x10 / 4);
                let extra = seed % 4;
                put32(c, EMIT_PATCH + PATCH_EXTRA, extra);

                fill(c, &mut r, EMIT_PACKET, 0x400 / 4);
                let cursor = EMIT_PACKET + 0x10 * (seed % 8);
                put32(c, EMIT_HANDLE, cursor);

                let mask = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 0x0f,
                    3 => r.next_u32(),
                    4 => u32::MAX,
                    _ => 1u32 << (seed % 8),
                };
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = high_bits(&mut r, seed) | EMIT_TABLE as u64;
                c.g[A3][0] = high_bits(&mut r, seed / 2) | EMIT_PATCH as u64;
                c.g[T0][0] = high_bits(&mut r, seed / 3) | mask as u64;
                c.g[T1][0] = high_bits(&mut r, seed / 4) | EMIT_HANDLE as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2BezierMan_BeginPass. -------------------------------------------------------------
    // Leaf; no branches. The four queue counters at +0x458, +0x3c9c, +0x4a60 and +0x4d84 are
    // zeroed (32-bit) in the old order, with surrounding manager words filled to catch stray
    // stores; high bits on the incoming self pointer are ignored by the old low-word address.

    const CLEAR_BASE: u32 = F + 0x0000;

    fn new_begin_pass(c: &mut Cpu) {
        a_begin_pass(c);
    }

    #[test]
    fn ps2_bezier_man_begin_pass_0038b178_boundary() {
        fakes::boundary_mapped(
            new_begin_pass,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0038_b178);
                let base = CLEAR_BASE + 0x1000 * (seed % 8);
                fill(c, &mut r, base, 0x4e00 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | base as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.g[V0][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
