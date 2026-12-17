//! `bezierman_5` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-bezerman-5`): the snow-sparkle patch FX draw.
//!
//! `PS2BezierMan_DrawPatchFX` (0x0038d690): when the patch record's flag bit 23 is set it derives
//! the sparkle count `n` from the box diagonal, the two GP-relative scales and the graphics
//! manager's detail scale, halves it for low lods, and when `n > 0` starts a stream block
//! (`SprStream_BeginBlock`), writes the header and copies the patch's 16 quads, the manager's 4
//! and 2 quads, writes the trailing command, ends the block (`SprStream_EndBlockAligned`), records
//! it in the deferred draw ring when there is room, and advances `*handle` by 0x10.
//!
//! The patch record, Bezier manager, graphics manager, render-state entry, ring entry and
//! output block stay in guest RAM at their real layouts and are reached through the named
//! offsets below. Calls into code that is still register-level stay `gcall` calls by address
//! with their original arguments so the call logs match the generated body's.
//!
//! Floats: the box diagonal and sparkle count run on [`FpuF32`] (`sub.s`/`mul.s`/`add.s` in the
//! old operation order, and `cvt.w.s` truncation through [`FpuF32::to_i32`]). The two GP-relative
//! scales are read from guest memory where the old body reads them.
//!
//! The two `lq`/`sq` copy loops stay quadwise in the old read/write order; the ring entry's
//! 8-byte copies use the same unaligned byte layout as the old `ldl`/`ldr` and `sdl`/`sdr` pairs.
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the dead
//! stack stores of the diagonal components, FPU register leftovers, and stale argument lanes
//! for callees that ignore them. Kernel services: none.

use crate::abi::{arg, set_ret};
use crate::call::{gcall, Unwound};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::reg::{GP, RA};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `SprStream_BeginBlock(stream, buf, -1, 0)` (0x0038f460).
const SPR_STREAM_BEGIN_BLOCK: u32 = 0x0038_f460;
/// `SprStream_EndBlockAligned(stream, end, quads)` (0x0038f668).
const SPR_STREAM_END_BLOCK_ALIGNED: u32 = 0x0038_f668;

// --- Guest offsets and constants. --------------------------------------------------------------

/// GP-relative fields read by the old body (`sGfx_D690` at `gp+0x2a90`, stream at `gp+0x1384`).
const GP_GFX_MANAGER: u32 = 0x2a90;
const GP_STREAM: u32 = 0x1384;
/// GP-relative float scale read with `gp - 0x26b4` (`D_004A4348`).
const GP_SPARKLE_SCALE: u32 = 0x26b4;
/// GP-relative float unit read at `gp + 0x1258` (3.3333333e-7f).
const GP_SPARKLE_UNIT: u32 = 0x1258;

/// Patch record fields (`o`): flag word, box lower/upper corners, and the 16-quad payload.
const REC_FLAGS: u32 = 0x0c;
const REC_BOX_AX: u32 = 0x158;
const REC_BOX_AY: u32 = 0x15c;
const REC_BOX_AZ: u32 = 0x160;
const REC_BOX_BX: u32 = 0x164;
const REC_BOX_BY: u32 = 0x168;
const REC_BOX_BZ: u32 = 0x16c;
const REC_PAYLOAD: u32 = 0x40;
const REC_PAYLOAD_QUADS: u32 = 16;
/// Patch flag bit 23 (snow sparkle).
const REC_SPARKLE_FLAG: u64 = 0x0080_0000;

/// Lod word (`patch + 0x8`): values below 2 halve the sparkle count.
const PATCH_LOD: u32 = 0x08;

/// Graphics manager (`gfx`) fields.
const GFX_DETAIL_SCALE: u32 = 0xc4;
const GFX_RENDER_TOP: u32 = 0xe84;
const GFX_RING: u32 = 0x18f0;

/// Bezier manager (`man`) fields: sparkle count and the two source quad blocks.
const MAN_SPARKLE_COUNT: u32 = 0x43c;
const MAN_MATRIX_QUADS: u32 = 0x3e0;
const MAN_MATRIX_QUAD_COUNT: u32 = 4;
const MAN_SECOND_QUADS: u32 = 0x420;
const MAN_SECOND_QUAD_COUNT: u32 = 2;

/// Render-state entry (`top`): low-bit flags word at +0x8.
const TOP_F8: u32 = 0x08;
const TOP_FLAGS_MASK: u32 = !0x1f;

/// Output block (`p`) layout.
const FX_CMD_HEADER: u64 = 0x1000_0018;
const FX_CMD_BLOCK: u64 = 0xd82d_u64 << 47;
const FX_REC_OFFSET: u32 = 0x20;
const FX_MAN_OFFSET: u32 = 0x120;
const FX_MAT_OFFSET: u32 = 0x160;
const FX_TRAILER_OFFSET: u32 = 0x180;
const FX_END_OFFSET: u32 = 0x190;
const FX_END_QUADS: u32 = 4;
const FX_TRAILER_FIRST: u64 = ((0x1460_u64 >> 3) | 0x1400_0000) << 32;
const FX_TRAILER_SECOND: u64 = 0x8800_u64 << 45;

/// Deferred draw ring fields.
const RING_COUNT: u32 = 0x00;
const RING_ENTRIES: u32 = 0x80;
const RING_UNCACHED: u32 = 0x3000_0000;
const RING_CAPACITY: i64 = 2600;
const RING_KEY: u32 = 0x69cc0;
const RING_KEY_FLAGS: u32 = 0x69cc4;

/// Ring entry (`sEnt_D690`, 0x80 bytes): copied render state, buffer pointer, next block, key
/// halfword and flag halfword.
const ENTRY_BUF: u32 = 0x14;
const ENTRY_NEXT: u32 = 0x18;
const ENTRY_KEY: u32 = 0x1c;
const ENTRY_FLAG: u32 = 0x1e;
const ENTRY_SHIFT: u32 = 7;

// --- Helpers. ----------------------------------------------------------------------------------

/// Copy `quads` 0x10-byte blocks from `src` to `dst` one at a time (`lq`/`sq` order).
fn copy_quads(c: &mut Cpu, mut src: u32, mut dst: u32, quads: u32) {
    for _ in 0..quads {
        let q = c.bus.read128(src);
        c.bus.write128(dst, q);
        src = src.wrapping_add(0x10);
        dst = dst.wrapping_add(0x10);
    }
}

/// The 8-byte little-endian value the old `ldl`/`ldr` pair loads at an arbitrary byte address.
fn load64_bytes(c: &mut Cpu, a: u32) -> u64 {
    let mut v = 0u64;
    for i in 0..8u32 {
        v |= (c.bus.read8(a.wrapping_add(i)) as u64) << (8 * i);
    }
    v
}

/// The 8-byte little-endian store the old `sdl`/`sdr` pair performs at an arbitrary byte address.
fn store64_bytes(c: &mut Cpu, a: u32, v: u64) {
    for i in 0..8u32 {
        c.bus.write8(a.wrapping_add(i), (v >> (8 * i)) as u8);
    }
}

/// `void PS2BezierMan_DrawPatchFX(PS2BezierMan* man, PatchRecord* rec, Patch* patch, uint* handle)`
/// (0x0038d690). Returns the old body's live `v0` word (zero on the flag-off path, the shift
/// scratch on the count path, and the final `*handle` on the draw path).
pub fn ps2_bezier_man_draw_patch_fx(
    c: &mut Cpu,
    man: u32,
    rec: u32,
    patch: u32,
    handle: u32,
) -> R<u32> {
    if (c.lw(rec.wrapping_add(REC_FLAGS)) & REC_SPARKLE_FLAG) == 0 {
        return Ok(0);
    }

    let dx = FpuF32(c.bus.read32(rec.wrapping_add(REC_BOX_AX)))
        - FpuF32(c.bus.read32(rec.wrapping_add(REC_BOX_BX)));
    let dy = FpuF32(c.bus.read32(rec.wrapping_add(REC_BOX_AY)))
        - FpuF32(c.bus.read32(rec.wrapping_add(REC_BOX_BY)));
    let dz = FpuF32(c.bus.read32(rec.wrapping_add(REC_BOX_AZ)))
        - FpuF32(c.bus.read32(rec.wrapping_add(REC_BOX_BZ)));

    let gp = c.g[GP][0] as u32;
    let scale_a = FpuF32(c.bus.read32(gp.wrapping_sub(GP_SPARKLE_SCALE)));
    let scale_b = FpuF32(c.bus.read32(gp.wrapping_add(GP_SPARKLE_UNIT)));
    let gfx = c.lw(gp.wrapping_add(GP_GFX_MANAGER)) as u32;
    let detail = FpuF32(c.bus.read32(gfx.wrapping_add(GFX_DETAIL_SCALE)));
    let low_lod = (c.lw(patch.wrapping_add(PATCH_LOD)) as i64) < 2;

    let sum = (dx * dx + dy * dy) + dz * dz;
    let scale = scale_b * scale_a;
    let scaled = (sum * scale) * detail;
    let n_raw = scaled.to_i32();
    let sign = (n_raw as u32) >> 31;
    let (n, early_v0) = if low_lod {
        let adjusted = n_raw.wrapping_add(sign as i32);
        (adjusted >> 1, adjusted as u32)
    } else {
        (n_raw, sign)
    };
    if n <= 0 {
        return Ok(early_v0);
    }

    let buf = c.lw(handle) as u32;
    let stream = c.lw(gp.wrapping_add(GP_STREAM)) as u32;
    let p = gcall(c, SPR_STREAM_BEGIN_BLOCK, [stream, buf, 0xffff_ffff, 0])?;

    c.sd(p, FX_CMD_HEADER);
    c.sd(p.wrapping_add(0x08), 0);
    c.sd(p.wrapping_add(0x10), 0);
    c.sd(p.wrapping_add(0x18), FX_CMD_BLOCK);
    c.sw(man.wrapping_add(MAN_SPARKLE_COUNT), n as u32 as u64);

    copy_quads(
        c,
        rec.wrapping_add(REC_PAYLOAD),
        p.wrapping_add(FX_REC_OFFSET),
        REC_PAYLOAD_QUADS,
    );
    copy_quads(
        c,
        man.wrapping_add(MAN_MATRIX_QUADS),
        p.wrapping_add(FX_MAN_OFFSET),
        MAN_MATRIX_QUAD_COUNT,
    );
    copy_quads(
        c,
        man.wrapping_add(MAN_SECOND_QUADS),
        p.wrapping_add(FX_MAT_OFFSET),
        MAN_SECOND_QUAD_COUNT,
    );

    c.sd(p.wrapping_add(FX_TRAILER_OFFSET), FX_TRAILER_FIRST);
    c.sd(p.wrapping_add(FX_TRAILER_OFFSET + 8), FX_TRAILER_SECOND);

    let stream = c.lw(gp.wrapping_add(GP_STREAM)) as u32;
    let end = p.wrapping_add(FX_END_OFFSET);
    let next = gcall(c, SPR_STREAM_END_BLOCK_ALIGNED, [stream, end, FX_END_QUADS])?;
    c.sw(handle, next as u64);

    let ring = c.lw(gfx.wrapping_add(GFX_RING)) as u32;
    let count = c.lw(ring.wrapping_add(RING_COUNT)) as i64;
    let full = !(count < RING_CAPACITY);
    let top = c.lw(gfx.wrapping_add(GFX_RENDER_TOP)) as u32;
    if !full {
        let f8 = c.lw(top.wrapping_add(TOP_F8)) as u32;
        let low = (c.lw(ring.wrapping_add(RING_KEY_FLAGS)) as u32) & 0x1f;
        c.sw(
            top.wrapping_add(TOP_F8),
            ((f8 & TOP_FLAGS_MASK) | low) as u64,
        );

        let index = c.lw(ring.wrapping_add(RING_COUNT)) as u32;
        let key = c.lw(ring.wrapping_add(RING_KEY)) as u32;
        let entries = ring.wrapping_add(RING_ENTRIES) | RING_UNCACHED;
        let entry = entries.wrapping_add(index.wrapping_shl(ENTRY_SHIFT));
        c.sw(ring.wrapping_add(RING_COUNT), index.wrapping_add(1) as u64);

        let lo = load64_bytes(c, top);
        let hi = load64_bytes(c, top.wrapping_add(8));
        let word10 = c.lw(top.wrapping_add(0x10)) as u32;
        store64_bytes(c, entry, lo);
        store64_bytes(c, entry.wrapping_add(8), hi);
        c.sw(entry.wrapping_add(0x10), word10 as u64);
        c.sw(entry.wrapping_add(ENTRY_BUF), buf as u64);
        c.sw(entry.wrapping_add(ENTRY_NEXT), next as u64);
        c.sh(entry.wrapping_add(ENTRY_KEY), key as u64);
        c.sh(entry.wrapping_add(ENTRY_FLAG), 0);
    }

    let cursor = c.lw(handle) as u32;
    let v0 = cursor.wrapping_add(0x10);
    c.sw(handle, v0 as u64);
    Ok(v0)
}

// --- Adapter. ----------------------------------------------------------------------------------

fn a_ps2_bezier_man_draw_patch_fx(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_bezier_man_draw_patch_fx(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0038_d690,
    a_ps2_bezier_man_draw_patch_fx,
    "PS2BezierMan_DrawPatchFX",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `bezierman_5`).
    const GATE: u32 = DATA + 0x3740;
    const MAGIC: u32 = 0x5e25_0005;

    const ENTRY: u32 = 0x0038_d690;

    // Private fixture window starts at DATA + 0x80_0000; the ring's key words at +0x69cc0
    // extend past the nominal 0x40000-byte window because the ring layout is 0x69cc8 bytes.
    const F: u32 = DATA + 0x80_0000;
    const RESULT: u32 = F;
    const MAN: u32 = F + 0x0100;
    const GFX: u32 = F + 0x1000;
    const REC: u32 = F + 0x3000;
    const PATCH: u32 = F + 0x3400;
    const HANDLE: u32 = F + 0x3500;
    const TOP: u32 = F + 0x3600;
    const STREAM: u32 = F + 0x3e00;
    const RING: u32 = F + 0x8000;

    /// `SprStream_BeginBlock` gated fake: boundary mode answers a deterministic block pointer.
    fn fake_begin_block(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_begin_block),
                ssx3_ee::s12::f_0038f460__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, SPR_STREAM_BEGIN_BLOCK, ra);
    }

    /// `SprStream_EndBlockAligned` gated fake.
    fn fake_end_block_aligned(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_end_block_aligned),
                ssx3_ee::s12::f_0038f668__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, SPR_STREAM_END_BLOCK_ALIGNED, ra);
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038F460),
                fake_begin_block,
                prev_cell(fake_begin_block),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038F668),
                fake_end_block_aligned,
                prev_cell(fake_end_block_aligned),
            );
        });
    }

    /// Boundary pair: run the generated twin or the typed adapter, then publish `v0` so the RAM
    /// comparison includes the function's live return word.
    fn old_entry(c: &mut Cpu) {
        ssx3_ee::s12::f_0038d690__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_entry(c: &mut Cpu) {
        a_ps2_bezier_man_draw_patch_fx(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    /// Branches reached over the 96 seeds (12 classes, 8 seeds each):
    /// - flag bit 23 clear: early return with `v0 = 0` (class 0);
    /// - flag set, `n > 0`, lod < 2 (halved count) with a non-full ring (classes 1, 9, 10, 11,
    ///   including a negative lod word in class 11 and a fractional 61.0 * 0.5 count in class 9);
    /// - flag set, `n > 0`, lod >= 2 (unhalved count) with a non-full ring (class 2);
    /// - flag set, `n > 0`, ring full at 2600/2601 (classes 6, 7), with and without halving;
    /// - flag set, `n <= 0`: zero count with and without halving (classes 3, 8), negative
    ///   count without halving including edge-case box floats (class 4), and negative count
    ///   with halving (class 5, old `v0` shift scratch -60);
    /// - class 9 varies the non-full ring index 0..7 and aliases `*handle` to `ring` (seed class
    ///   where the post-EndBlock store changes the ring count) and to `top + 8` (store/reload
    ///   across the ring state update);
    /// - both stream calls are reached on every `n > 0` seed.
    #[test]
    fn ps2_bezier_man_draw_patch_fx_boundary() {
        install_fakes();
        fakes::boundary(old_entry, new_entry, 96, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
            c.pc = ENTRY;
            c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
            c.g[GP][0] = GAME_GP as u64;
            c.bus.write32(GATE, MAGIC);
            c.bus.write64(RESULT, 0);

            let cls = seed % 12;
            let within = seed / 12;

            // GP scales and graphics manager.
            c.bus
                .write32(GAME_GP.wrapping_sub(GP_SPARKLE_SCALE), 1.0f32.to_bits());
            c.bus.write32(GAME_GP + GP_SPARKLE_UNIT, 1.0f32.to_bits());
            c.bus.write32(GAME_GP + GP_GFX_MANAGER, GFX);
            c.bus.write32(GAME_GP + GP_STREAM, STREAM);

            fill(c, &mut r, MAN + 0x3e0, 0x60 / 4);
            fill(c, &mut r, REC + 0x40, 0x100 / 4);
            fill(c, &mut r, TOP, 0x40 / 4);

            let flags = if cls == 0 {
                r.next_u32() & !(REC_SPARKLE_FLAG as u32)
            } else {
                r.next_u32() | (REC_SPARKLE_FLAG as u32)
            };
            c.bus.write32(REC + 0x0c, flags);

            let edge = cls == 4;
            let standard = cls != 10;
            let (ax, ay, az, bx, by, bz) = if edge {
                (
                    r.edge_f32(),
                    r.edge_f32(),
                    r.edge_f32(),
                    r.edge_f32(),
                    r.edge_f32(),
                    r.edge_f32(),
                )
            } else if standard {
                (
                    10.0f32.to_bits(),
                    20.0f32.to_bits(),
                    30.0f32.to_bits(),
                    4.0f32.to_bits(),
                    16.0f32.to_bits(),
                    27.0f32.to_bits(),
                )
            } else {
                (
                    5.5f32.to_bits(),
                    (-2.25f32).to_bits(),
                    8.0f32.to_bits(),
                    0.5f32.to_bits(),
                    1.25f32.to_bits(),
                    6.0f32.to_bits(),
                )
            };
            c.bus.write32(REC + 0x158, ax);
            c.bus.write32(REC + 0x15c, ay);
            c.bus.write32(REC + 0x160, az);
            c.bus.write32(REC + 0x164, bx);
            c.bus.write32(REC + 0x168, by);
            c.bus.write32(REC + 0x16c, bz);

            let detail = match cls {
                3 | 8 => 0.0f32,
                4 | 5 => -1.0f32,
                9 => 0.5f32,
                _ => 1.0f32,
            };
            c.bus.write32(GFX + GFX_DETAIL_SCALE, detail.to_bits());
            c.bus.write32(GFX + GFX_RENDER_TOP, TOP);
            c.bus.write32(GFX + GFX_RING, RING);

            let lod: u32 = match cls {
                1 | 5 | 6 | 8 | 10 => 1,
                11 => 0x8000_0000,
                2 | 3 | 4 | 7 | 9 => 2,
                _ => 0,
            };
            c.bus.write32(PATCH + PATCH_LOD, lod);

            let count = match cls {
                6 => 2600,
                7 => 2601,
                _ => (within % 8) as u32,
            };
            c.bus.write32(RING + RING_COUNT, count);
            c.bus.write32(RING + RING_KEY, r.next_u32());
            c.bus.write32(RING + RING_KEY_FLAGS, r.next_u32());

            let handle_ptr = match (cls, within % 4) {
                (9, 2) => RING,
                (9, 3) => TOP + TOP_F8,
                _ => HANDLE,
            };
            if handle_ptr == HANDLE {
                c.bus.write32(HANDLE, r.next_u32());
            }

            c.g[A0][0] = ((r.next_u32() as u64) << 32) | MAN as u64;
            c.g[A1][0] = ((r.next_u32() as u64) << 32) | REC as u64;
            c.g[A2][0] = ((r.next_u32() as u64) << 32) | PATCH as u64;
            c.g[A3][0] = ((r.next_u32() as u64) << 32) | handle_ptr as u64;
        });
    }
}
