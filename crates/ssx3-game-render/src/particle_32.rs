//! `particle_32` (render): `cPS2GridMesh_Draw` (0x00385c10, alias `cPS2GridMesh_Render1`).
//!
//! The grid mesh object (double-buffer index and flip flag, the two DMA tags, the scale) and the
//! graphics manager (render-state stack, packet cursor, deferred-draw ring) stay in guest RAM at
//! their real layouts. The packet cursor returned by `SprStream_BeginBlock` is a Rust value
//! threaded through the owned cursor core
//! [`crate::particle_17::ps2_graphics_man_emit_model_header_value`]; no frame cell is lent. The
//! scaled matrix is a Rust value too; only the packet bytes the header emits are written. The two
//! stream calls and `UpdateViewMatrices` stay by-address calls with whole 64-bit lanes.
//!
//! Not reproduced on purpose: cycle charges, guest stack frame and saved registers (the old
//! `0x140` frame held the unscaled copy of the matrix, the scale quad, the scaled product and the
//! cursor cell: all only read by `EmitModelHeader`, which now reads them as values), FPU/GPR
//! scratch leftovers (the VU0 registers the old multiply left are published). Kernel services:
//! none.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::particle_17::ps2_graphics_man_emit_model_header_rows;
use crate::particle_30::append_ring_entry;
use crate::ps2f::{Vec4, VuF32, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `PS2GraphicsMan_UpdateViewMatrices(PS2GraphicsMan*)` (0x0037_d968).
const UPDATE_VIEW_MATRICES: u32 = 0x0037_d968;
/// `SprStream_BeginBlock(stream, buf, -1, 0)` (0x0038_f460).
const SPR_STREAM_BEGIN_BLOCK: u32 = 0x0038_f460;
/// `SprStream_EndBlockAligned(stream, end, 4)` (0x0038_f668).
const SPR_STREAM_END_BLOCK: u32 = 0x0038_f668;

// --- Layouts. ----------------------------------------------------------------------------------

/// `D_004A4474`, the sprite-stream manager (gp-relative).
const GP_SPR_STREAM: u32 = 0x1384;

/// `cPS2GridMesh` fields.
const GRID_SCALE: u32 = 0x194;
const GRID_BUF: u32 = 0x1a0;
const GRID_FLIP: u32 = 0x1a4;
const GRID_TAGS: u32 = 0x1ac;
const GRID_GFX: u32 = 0x1c4;

/// `cPS2GraphicsMan` fields.
const GM_STATE_TOP: u32 = 0x0e84;
const GM_RING: u32 = 0x18f0;
const GM_CURSOR: u32 = 0x5a00;
const GM_MATRICES_VALID: u32 = 0x6b90;

/// Render-state record words.
const RS_WORD0: u32 = 0x00;
const RS_W3: u32 = 0x0c;
const RS_TEX: u32 = 0x10;

const RING_CAPACITY: i64 = 2600;
/// Model-header flags: with and without an extra matrix upload (`flag != 0`).
const HEADER_FLAGS_PLAIN: u64 = 0x20;
const HEADER_FLAGS_EXTRA: u64 = 0x22;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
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

type V4 = [VuF32; 4];

fn read_quad(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a & !0xf);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn publish_vf(c: &mut Cpu, reg: usize, v: V4) {
    vu0_scratch::set_vf(
        c,
        reg,
        0b1111,
        Vec4 {
            x: v[0],
            y: v[1],
            z: v[2],
            w: v[3],
        },
    );
}

// --- cPS2GridMesh_Draw (0x00385c10). -----------------------------------------------------------

/// `u64 cPS2GridMesh_Draw(cPS2GridMesh* self, const Mat4* mat, u16 tex, void* flag)` (0x00385c10):
/// flip the double buffer when requested, refresh the view matrices when invalid, set the
/// render-state prim bits and texture, scale the matrix rows by `(s, s, s, 1)` with the mesh scale
/// `s`, begin a stream block at the packet cursor, emit the model header (an extra matrix upload
/// from `flag` when it is set), write this buffer's DMA tag, close the block, queue the draw in the
/// deferred ring when fewer than 2600 entries are queued and advance the cursor. Returns the old
/// body's whole 64-bit `v0` (the sign-extended new cursor).
pub fn c_ps2_grid_mesh_draw(c: &mut Cpu, this: u32, mat: u32, tex: u32, flag: u64) -> R<u64> {
    let gp = c.g[GP][0] as u32;

    // 'b_385c58: double-buffer flip.
    if rd32(c, this.wrapping_add(GRID_FLIP)) != 0 {
        let buf = rd32(c, this.wrapping_add(GRID_BUF));
        wr32(c, this.wrapping_add(GRID_FLIP), 0);
        wr32(c, this.wrapping_add(GRID_BUF), buf.wrapping_add(1) & 1);
    }

    // 'b_385c74: view matrices.
    let gfx = rd32(c, this.wrapping_add(GRID_GFX));
    if rd32(c, gfx.wrapping_add(GM_MATRICES_VALID)) == 0 {
        call_full(c, UPDATE_VIEW_MATRICES, [sx(gfx), 0, 0, 0, 0, 0, 0, 0])?;
    }

    // 'b_385e88: render-state bits (each with a fresh read of the graphics manager and top).
    let gfx = rd32(c, this.wrapping_add(GRID_GFX));
    let top = rd32(c, gfx.wrapping_add(GM_STATE_TOP));
    let w0 = rd32(c, top.wrapping_add(RS_WORD0));
    wr32(c, top.wrapping_add(RS_WORD0), (w0 & 0xffff_fc3f) | 0xc0);
    let gfx = rd32(c, this.wrapping_add(GRID_GFX));
    let top = rd32(c, gfx.wrapping_add(GM_STATE_TOP));
    let w3 = rd32(c, top.wrapping_add(RS_W3));
    wr32(c, top.wrapping_add(RS_W3), w3 & 0xc000_0000);
    let gfx = rd32(c, this.wrapping_add(GRID_GFX));
    let top = rd32(c, gfx.wrapping_add(GM_STATE_TOP));
    c.sh(top.wrapping_add(RS_TEX), tex as u64);
    let gfx = rd32(c, this.wrapping_add(GRID_GFX));
    let cursor64 = c.lw(gfx.wrapping_add(GM_CURSOR));

    // The scaled matrix `m2`: row `i` times lane `i` of `(s, s, s, 1.0)` (VU0 `mul` by broadcast).
    let scale = VuF32(rd32(c, this.wrapping_add(GRID_SCALE)));
    let lanes = [scale, scale, scale, VuF32::ONE];
    let rows = [
        read_quad(c, mat),
        read_quad(c, mat.wrapping_add(0x10)),
        read_quad(c, mat.wrapping_add(0x20)),
        read_quad(c, mat.wrapping_add(0x30)),
    ];
    let mut m2 = rows;
    for (i, row) in m2.iter_mut().enumerate() {
        for lane in row.iter_mut() {
            *lane = *lane * lanes[i];
        }
    }
    for i in 0..4 {
        publish_vf(c, 1 + i, m2[i]);
        publish_vf(c, 8 + i, m2[i]);
    }
    for i in 1..4 {
        publish_vf(c, 4 + i, rows[i]);
    }
    // Begin the block, emit the model header, write the tag, end the block.
    let stream = c.lw(gp.wrapping_add(GP_SPR_STREAM));
    let begun = call_full(
        c,
        SPR_STREAM_BEGIN_BLOCK,
        [stream, cursor64, u64::MAX, 0, 0, 0, 0, 0],
    )?;
    let m2_quads = m2.map(|r| {
        (r[0].0 as u128)
            | ((r[1].0 as u128) << 32)
            | ((r[2].0 as u128) << 64)
            | ((r[3].0 as u128) << 96)
    });
    let flags = if flag == 0 {
        HEADER_FLAGS_PLAIN
    } else {
        HEADER_FLAGS_EXTRA
    };
    let p = ps2_graphics_man_emit_model_header_rows(c, m2_quads, 0, flag, 0, flags, begun as u32);
    let buf = rd32(c, this.wrapping_add(GRID_BUF));
    let tag = c.lw(this.wrapping_add(GRID_TAGS).wrapping_add(buf << 2)) as u32;
    c.sd(p, ((tag as u64) << 32) | 0x5000_0000);
    c.sd(p.wrapping_add(8), 0);
    let p = p.wrapping_add(0x10);
    let stream = c.lw(gp.wrapping_add(GP_SPR_STREAM));
    let end64 = call_full(c, SPR_STREAM_END_BLOCK, [stream, sx(p), 4, 0, 0, 0, 0, 0])?;
    let end = end64 as u32;

    // Deferred-draw ring entry, then the cursor.
    let gfx = rd32(c, this.wrapping_add(GRID_GFX));
    let ring = rd32(c, gfx.wrapping_add(GM_RING));
    let cur = rd32(c, gfx.wrapping_add(GM_CURSOR));
    let count = c.lw(ring);
    let top = rd32(c, gfx.wrapping_add(GM_STATE_TOP));
    if (count as i64) < RING_CAPACITY {
        append_ring_entry(c, ring, top, cur, end);
    }
    let gfx = rd32(c, this.wrapping_add(GRID_GFX));
    let next = end.wrapping_add(0x10);
    wr32(c, gfx.wrapping_add(GM_CURSOR), next);
    Ok(sx(next))
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_c_ps2_grid_mesh_draw(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_grid_mesh_draw(c, arg(c, 0), arg(c, 1), arg(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x0038_5c10, a_c_ps2_grid_mesh_draw, "cPS2GridMesh_Draw")];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `particle_32`).
    const GATE: u32 = DATA + 0x3a90;
    const MAGIC: u32 = 0x5e25_003a;
    const UNWIND_PC: u32 = 0x00de_ad00;
    const UNWIND_MARKER: u64 = 0xdead_beef_dead_beef;

    /// This module's private fixture range: `DATA + 0x154_0000 .. DATA + 0x158_0000`. The deferred
    /// ring's key/scissor words at `ring + 0x69cc0` extend past the nominal window because the
    /// ring layout is `0x69cc8` bytes.
    const F: u32 = DATA + 0x154_0000;
    const RESULT: u32 = F;
    const CTRL: u32 = F + 0x100;
    const CTRL_UPDATE: u32 = CTRL;
    const CTRL_BEGIN: u32 = CTRL + 0x04;
    const CTRL_END: u32 = CTRL + 0x08;
    const CTRL_UNWIND_UPDATE: u32 = CTRL + 0x0c;
    const CTRL_UNWIND_BEGIN: u32 = CTRL + 0x10;
    const CTRL_UNWIND_END: u32 = CTRL + 0x14;

    const TOP: u32 = F + 0x1000;
    const STREAM: u32 = F + 0x3000;
    const GFX: u32 = F + 0x4000;
    const MESH: u32 = F + 0x2_0000;
    const MAT: u32 = F + 0x2_1000;
    const EXTRA: u32 = F + 0x2_1100;
    const PKT: u32 = F + 0x2_2000;
    const RING: u32 = F + 0x2_4000;

    const ENTRY: u32 = 0x0038_5c10;

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32, a: u32) -> u64 {
        let hi = match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        };
        hi | a as u64
    }

    fn prepare(c: &mut Cpu, seed: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
        c.pc = ENTRY;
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
        r
    }

    fn unwind_or_return(c: &mut Cpu, n: u32, at: u32) {
        if c.bus.read32(at) == n {
            c.g[V0][0] = UNWIND_MARKER;
            c.pc = UNWIND_PC;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    /// Gated `PS2GraphicsMan_UpdateViewMatrices` fake.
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
        unwind_or_return(c, n, CTRL_UNWIND_UPDATE);
    }

    /// Gated `SprStream_BeginBlock` fake: hands out a packet block in the fixture with high
    /// marker bits in `v0` (the body keeps the low word only).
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
        let block = PKT + 0x400 * ((n - 1) % 4);
        c.g[V0][0] = 0xdead_beef_0000_0000 | block as u64;
        unwind_or_return(c, n, CTRL_UNWIND_BEGIN);
    }

    /// Gated `SprStream_EndBlockAligned` fake: returns `end + 0x20` with high marker bits.
    fn fake_end(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_end), ssx3_ee::s12::f_0038f668__generated);
        }
        let n = c.bus.read32(CTRL_END).wrapping_add(1);
        c.bus.write32(CTRL_END, n);
        let next = c.g[A1][0] as u32;
        c.g[V0][0] = 0xffff_ffff_0000_0000 | next.wrapping_add(0x20) as u64;
        unwind_or_return(c, n, CTRL_UNWIND_END);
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

    /// `EmitModelHeader` and its two packet emitters run for real on the old side and as value
    /// cores on the typed side, so their calls are not compared (their packet bytes are).
    fn draw_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x0037_e120 | 0x0037_e040 | 0x0037_e098 => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    fn old_draw(c: &mut Cpu) {
        ssx3_ee::s12::f_00385c10__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_draw(c: &mut Cpu) {
        a_c_ps2_grid_mesh_draw(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    // --- cPS2GridMesh_Draw. -------------------------------------------------------------------
    // Branches reached over the 192 seeds: flip flag clear / set (buffer index toggles 0 <-> 1);
    // matrices-valid flag clear (calls the update) and set; `flag` zero (header flags 0x20) and
    // a whole 64-bit matrix pointer (flags 0x22, the extra-matrix upload); the buffer index 0 and
    // 1 DMA tags; ring count below 2600 (appends the snapshot, key and flag fields) and at/above
    // 2600 (skips it); unwinds in the update, begin and end stream calls; high halves on `self`,
    // `mat` and `tex`; edge and normal matrix and scale floats through the VU0 multiply; four
    // packet cursor offsets.

    #[test]
    fn c_ps2_grid_mesh_draw_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_draw,
            new_draw,
            192,
            &|c, seed| {
                let mut r = prepare(c, seed);
                let un_update = seed % 32 == 5;
                let un_begin = seed % 32 == 6;
                let un_end = seed % 32 == 7;
                let valid = ((seed / 2) % 2 == 1) && !un_update;
                let full = (seed / 4) % 2 == 1;
                let flip = (seed / 8) % 2 == 1;
                let extra = (seed / 16) % 2 == 1;

                c.bus.write32(GAME_GP + GP_SPR_STREAM, STREAM);
                c.bus.write32(MESH + GRID_GFX, GFX);
                c.bus.write32(MESH + GRID_FLIP, flip as u32);
                c.bus.write32(MESH + GRID_BUF, (seed / 3) % 2);
                c.bus.write32(MESH + GRID_TAGS, r.next_u32());
                c.bus.write32(MESH + GRID_TAGS + 4, r.next_u32());
                let s = if seed % 4 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(3.0)
                };
                c.bus.write32(MESH + GRID_SCALE, s);
                c.bus.write32(GFX + GM_STATE_TOP, TOP);
                c.bus.write32(GFX + GM_MATRICES_VALID, valid as u32);
                c.bus.write32(GFX + GM_RING, RING);
                c.bus
                    .write32(GFX + GM_CURSOR, PKT + 0x400 * 4 + 0x10 * ((seed / 32) % 4));
                fill(c, &mut r, TOP, 0x20 / 4);
                for i in 0..16u32 {
                    let v = if seed % 5 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(4.0)
                    };
                    c.bus.write32(MAT + 4 * i, v);
                    c.bus.write32(EXTRA + 4 * i, r.f32(2.0));
                }
                fill(c, &mut r, PKT, 0x1000 / 4);
                let count = if full {
                    2600 + (seed % 5)
                } else {
                    (seed / 8) % 4
                };
                fill(c, &mut r, RING + 0x80, 0x400 / 4);
                c.bus.write32(RING, count);
                c.bus.write32(RING + 0x69cc0, r.next_u32());
                c.bus.write32(RING + 0x69cc4, r.next_u32());
                if un_update {
                    c.bus.write32(CTRL_UNWIND_UPDATE, 1);
                }
                if un_begin {
                    c.bus.write32(CTRL_UNWIND_BEGIN, 1);
                }
                if un_end {
                    c.bus.write32(CTRL_UNWIND_END, 1);
                }
                c.g[A0][0] = high_bits(&mut r, seed, MESH);
                c.g[A1][0] = high_bits(&mut r, seed + 1, MAT);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = if extra {
                    high_bits(&mut r, seed + 2, EXTRA)
                } else {
                    0
                };
            },
            draw_map,
            &[],
        );
    }
}
