//! `particle_26` (renderer), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-particle-26`): the render-target restore and fill slots.
//!
//! `RestoreRenderTarget` (0x0037d450) writes the 14-qword GIF A+D packet that restores FRAME_1,
//! the viewport scissor in both contexts and XYOFFSET_1, queues a continuation record in the
//! deferred-draw ring when there is room, and advances the VIF cursor by 0x10. `FillRenderTarget`
//! (0x0037d800, the reference's `cPS2GraphicsMan_ShadowClearLockTexture`) first calls
//! `TexMan_BuildSpritePacket` through the function table with a cursor word lent on the stack,
//! then queues the same kind of record and advances the cursor.
//!
//! The graphics manager (`PS2GraphicsMan`), its top render state, the deferred-draw ring and its
//! records stay in guest RAM at their real layouts and are reached through the named offsets
//! below. The old body's reads and stores are kept at their original points and in their original
//! order: the packet stores can alias the manager's scissor / frame fields (the second scissor is
//! computed from a fresh read), and the ring capacity check / count re-read can alias the top
//! state's flag word. `RestoreRenderTarget` is a leaf; `FillRenderTarget` calls
//! `TexMan_BuildSpritePacket` (0x00367f18) by address with whole 64-bit argument lanes so the
//! call log matches the generated twin.
//!
//! Rule 4 bridge: `FillRenderTarget` keeps the old 0x50-byte stack frame and hands its first
//! word (the `u64*` cursor) to `TexMan_BuildSpritePacket`, reading the advanced cursor back; the
//! rest of the frame is not needed (the stack window is not observable).
//!
//! Floats: none (all packet words are integer bit fields). Not reproduced on purpose: cycle
//! charges, guest stack frames and saved registers, GPR scratch leftovers (including the old
//! `ldl`/`ldr` scratch registers), stale argument lanes for callees that ignore them, and the
//! old `v0` of `RestoreRenderTarget`'s intermediate values (it returns 0). Kernel services: none.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, SP, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `TexMan_BuildSpritePacket(TexMan*, int, const float*, u64**)` (0x00367f18).
const TEX_MAN_BUILD_SPRITE_PACKET: u32 = 0x0036_7f18;

// --- Guest layouts and constants. --------------------------------------------------------------

/// `PS2GraphicsMan` fields read and written by the two slots.
const GM_DRAW_PSM: u32 = 0x5a3c;
const GM_DRAW_FBP: u32 = 0x5a84;
const GM_FB_WIDTH: u32 = 0x5a30;
const GM_FB_HEIGHT: u32 = 0x5a34;
const GM_FBW: u32 = 0x5a50;
const GM_VIF_CURSOR: u32 = 0x5a00;
const GM_TEX_MAN: u32 = 0x18f4;
const GM_DEFER_MAN: u32 = 0x18f0;
const GM_CUR_STATE: u32 = 0xe84;

/// Viewport scissor rectangle (`short[4]` at `+0x5900`).
const SCISSOR_X: u32 = 0x5900;
const SCISSOR_Y: u32 = 0x5902;
const SCISSOR_W: u32 = 0x5904;
const SCISSOR_H: u32 = 0x5906;

/// Top render-state record (`sPtRenderState_4E50`, 0x14 bytes): low-bit flags word at +0x08 and
/// the trailing word at +0x10. The old body copies the 0x14 bytes to the ring entry with
/// unaligned qword pairs plus one word.
const RS_FLAGS: u32 = 0x08;
const RS_WORD: u32 = 0x10;
const RS_SCISSOR_MASK: u32 = 0x1f;

/// Deferred-draw ring (`cPS2DeferManager`, layout `0x69cc8` bytes): record count at +0x00,
/// records at +0x80 (0x80 bytes each), capacity 2600, and the active matrix/scissor indices
/// recorded in every queued record.
#[cfg(all(test, feature = "ee-reference"))]
const RING_COUNT: u32 = 0x00;
const RING_ENTRIES: u32 = 0x80;
const RING_ENTRY_SHIFT: u32 = 7;
const RING_CAPACITY: i64 = 2600;
const RING_KEY: u32 = 0x69cc0;
const RING_SCISSOR: u32 = 0x69cc4;
const RING_UNCACHED: u32 = 0x3000_0000;

/// Queued record fields (`sPtRingEnt_4E50`, 0x80 bytes): copied render state at +0x00 (0x14),
/// packet start at +0x14, packet end at +0x18, matrix index halfword at +0x1c and continuation
/// flag halfword at +0x1e.
const ENTRY_BUF: u32 = 0x14;
const ENTRY_NEXT: u32 = 0x18;
const ENTRY_KEY: u32 = 0x1c;
const ENTRY_FLAG: u32 = 0x1e;

/// Packet cursor mask (`buf & 0x0fffffff`).
const PACKET_HANDLE_MASK: u32 = 0x0fff_ffff;

/// Old `FillRenderTarget` frame size (`addiu sp, sp, -0x50`); its first word is the cursor
/// lent to `TexMan_BuildSpritePacket`.
const FILL_FRAME: u32 = 0x50;

/// Restore packet constants (DMA CNT, VIF DIRECT 5, two GIF tags, register ids and values).
const PACKET_DMA_CNT: u64 = 0x1000_0006;
const PACKET_DIRECT5: u64 = 0x8800u64 << 45;
const PACKET_TAG_DIRECT: u64 = 0x5000_0005u64 << 32;
const PACKET_TAG_REGLIST: u64 = (0x1000_0000u64 << 32) | 0x8004;
const PACKET_REG_PRIM: u64 = 0x0e;
const PACKET_REG_FRAME: u64 = 0x4c;
const PACKET_REG_SCISSOR_1: u64 = 0x40;
const PACKET_REG_SCISSOR_2: u64 = 0x41;
const PACKET_REG_XYOFFSET_1: u64 = 0x18;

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
fn wr16(c: &mut Cpu, a: u32, v: u16) {
    c.sh(a, v as u64);
}

/// The 8-byte little-endian value an old `ldl`/`ldr` pair loads at an arbitrary byte address.
fn load64_bytes(c: &mut Cpu, a: u32) -> u64 {
    let mut v = 0u64;
    for i in 0..8u32 {
        v |= (c.bus.read8(a.wrapping_add(i)) as u64) << (8 * i);
    }
    v
}

/// The 8-byte little-endian store an old `sdl`/`sdr` pair performs at an arbitrary byte address.
fn store64_bytes(c: &mut Cpu, a: u32, v: u64) {
    for i in 0..8u32 {
        c.bus.write8(a.wrapping_add(i), (v >> (8 * i)) as u8);
    }
}

/// Call `target` with whole 64-bit `a0`..`a3` lanes and return its whole 64-bit `v0`. `t0`..`t3`
/// and the float arguments are left as the old body left them.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 4]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored on success and left
/// lowered when `f` unwinds (the old generated body returns before its epilogue on an unwind).
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let frame = (old as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(frame);
    let r = f(c, frame);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

/// Build the viewport scissor qword from the four halfwords at `gm + 0x5900` as the old body
/// does: x | ((x - 1 + w) << 16) | (y << 32) | ((y - 1 + h) << 48), with the upper two terms
/// sign-extended before the 64-bit shift.
fn build_scissor(c: &mut Cpu, gm: u32) -> u64 {
    let x = c.lhu(gm.wrapping_add(SCISSOR_X)) as u32;
    let w = c.lhu(gm.wrapping_add(SCISSOR_W)) as u32;
    let x1 = sx(x.wrapping_sub(1).wrapping_add(w));
    let y = c.lhu(gm.wrapping_add(SCISSOR_Y)) as u32;
    let h = c.lhu(gm.wrapping_add(SCISSOR_H)) as u32;
    let y1 = sx(y.wrapping_sub(1).wrapping_add(h));
    (x as u64) | (x1 << 16) | ((y as u64) << 32) | (y1 << 48)
}

/// Queue one deferred-draw record for `[buf, next)` and advance `gm->vifCursor` by 0x10,
/// returning the new cursor word. The old body re-reads the top state's flags and the ring count
/// at their original points so aliases (e.g. `top + 8` overlapping the ring count) behave the
/// same.
fn queue_record(c: &mut Cpu, gm: u32, buf: u32, next: u32) -> u32 {
    let ring = rd32(c, gm.wrapping_add(GM_DEFER_MAN));
    let top = rd32(c, gm.wrapping_add(GM_CUR_STATE));
    wr32(c, gm.wrapping_add(GM_VIF_CURSOR), next);
    if (c.lw(ring) as i64) < RING_CAPACITY {
        let flags = rd32(c, top.wrapping_add(RS_FLAGS)) & !RS_SCISSOR_MASK;
        let port = rd32(c, ring.wrapping_add(RING_SCISSOR)) & RS_SCISSOR_MASK;
        wr32(c, top.wrapping_add(RS_FLAGS), flags | port);
        let count = rd32(c, ring);
        let key = rd32(c, ring.wrapping_add(RING_KEY));
        let entries = ring.wrapping_add(RING_ENTRIES) | RING_UNCACHED;
        let entry = entries.wrapping_add(count.wrapping_shl(RING_ENTRY_SHIFT));
        wr32(c, ring, count.wrapping_add(1));
        let q0 = load64_bytes(c, top);
        let q1 = load64_bytes(c, top.wrapping_add(8));
        let word = rd32(c, top.wrapping_add(RS_WORD));
        store64_bytes(c, entry, q0);
        store64_bytes(c, entry.wrapping_add(8), q1);
        wr32(c, entry.wrapping_add(0x10), word);
        wr32(c, entry.wrapping_add(ENTRY_BUF), buf);
        wr16(c, entry.wrapping_add(ENTRY_FLAG), 1);
        wr32(c, entry.wrapping_add(ENTRY_NEXT), next);
        wr16(c, entry.wrapping_add(ENTRY_KEY), key as u16);
    }
    let cursor = rd32(c, gm.wrapping_add(GM_VIF_CURSOR));
    let new_cursor = cursor.wrapping_add(0x10);
    wr32(c, gm.wrapping_add(GM_VIF_CURSOR), new_cursor);
    new_cursor
}

// --- RestoreRenderTarget (0x0037d450). --------------------------------------------------------

/// `void PS2GraphicsMan_RestoreRenderTarget(PS2GraphicsMan* gm)` (0x0037d450, slot
/// `RestoreRenderTarget`): build the 14-qword packet restoring FRAME_1, SCISSOR_1/2 and
/// XYOFFSET_1 at the VIF cursor, queue the continuation record when the ring has room, and
/// advance the cursor by 0x10. Returns 0 (the old epilogue sets `v0 = 0`).
pub fn restore_render_target(c: &mut Cpu, gm: u32) {
    let buf = rd32(c, gm.wrapping_add(GM_VIF_CURSOR));
    let p = buf | RING_UNCACHED;

    c.sd(p, PACKET_DMA_CNT);
    c.sd(p.wrapping_add(0x10), PACKET_DIRECT5);
    c.sd(p.wrapping_add(0x18), PACKET_TAG_DIRECT);
    c.sd(p.wrapping_add(0x20), PACKET_TAG_REGLIST);
    c.sd(p.wrapping_add(0x28), PACKET_REG_PRIM);
    c.sd(p.wrapping_add(0x08), 0);

    let fbw = c.lwu(gm.wrapping_add(GM_FBW));
    let draw_fbp = c.lwu(gm.wrapping_add(GM_DRAW_FBP));
    let draw_psm = c.lwu(gm.wrapping_add(GM_DRAW_PSM));
    let frame = draw_fbp | (fbw << 16) | (draw_psm << 24);
    c.sd(p.wrapping_add(0x38), PACKET_REG_FRAME);
    c.sd(p.wrapping_add(0x30), frame);

    let scissor1 = build_scissor(c, gm);
    c.sd(p.wrapping_add(0x48), PACKET_REG_SCISSOR_1);
    c.sd(p.wrapping_add(0x40), scissor1);
    let scissor2 = build_scissor(c, gm);
    c.sd(p.wrapping_add(0x58), PACKET_REG_SCISSOR_2);
    c.sd(p.wrapping_add(0x50), scissor2);

    let fb_width = rd32(c, gm.wrapping_add(GM_FB_WIDTH));
    let fb_height = rd32(c, gm.wrapping_add(GM_FB_HEIGHT));
    c.sd(p.wrapping_add(0x68), PACKET_REG_XYOFFSET_1);
    let ox = 0x800u32.wrapping_sub(fb_width >> 1).wrapping_shl(4);
    let oy = 0x800u32.wrapping_sub(fb_height >> 1).wrapping_shl(4);
    let xyoffset = (ox as u64) | ((oy as u64) << 32);
    c.sd(p.wrapping_add(0x60), xyoffset);

    let next = p.wrapping_add(0x70) & PACKET_HANDLE_MASK;
    let _ = queue_record(c, gm, buf, next);
}

fn a_restore_render_target(c: &mut Cpu) {
    restore_render_target(c, arg(c, 0));
    set_ret(c, 0);
    ret(c);
}

// --- FillRenderTarget (0x0037d800). -----------------------------------------------------------

/// `void FillRenderTarget(PS2GraphicsMan* gm, int id, const float* argb)` (0x0037d800; the
/// reference names it `cPS2GraphicsMan_ShadowClearLockTexture`): build the sprite packet for the
/// texture through `TexMan_BuildSpritePacket`, masked advance the cursor, queue the continuation
/// record when the ring has room, and advance the cursor by 0x10. Returns the new cursor word.
/// The incoming `id` and `argb` lanes are forwarded whole to the callee.
pub fn ps2_graphics_man_fill_render_target(c: &mut Cpu, gm: u32, id: u64, argb: u64) -> R<u32> {
    with_frame(c, FILL_FRAME, |c, frame| {
        let buf = rd32(c, gm.wrapping_add(GM_VIF_CURSOR));
        let tex_man = c.lw(gm.wrapping_add(GM_TEX_MAN));
        let header = buf | RING_UNCACHED;
        c.sw(frame, header as u64);
        call_full(
            c,
            TEX_MAN_BUILD_SPRITE_PACKET,
            [tex_man, id, argb, sx(frame)],
        )?;
        let cursor = rd32(c, frame);
        let next = cursor & PACKET_HANDLE_MASK;
        Ok(queue_record(c, gm, buf, next))
    })
}

fn a_ps2_graphics_man_fill_render_target(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_fill_render_target(c, arg(c, 0), arg64(c, 1), arg64(c, 2));
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0037_d450, a_restore_render_target, "RestoreRenderTarget"),
    (
        0x0037_d800,
        a_ps2_graphics_man_fill_render_target,
        "FillRenderTarget",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `particle_26`).
    const GATE: u32 = DATA + 0x3a30;
    const MAGIC: u32 = 0x5e25_0034;

    const ENTRY_RESTORE: u32 = 0x0037_d450;
    const ENTRY_FILL: u32 = 0x0037_d800;

    /// Private fixture range: `DATA + 0x13c_0000 .. DATA + 0x140_0000`.
    const F: u32 = DATA + 0x13c_0000;
    const RESULT: u32 = F;
    const GM: u32 = F + 0x1000;
    const TOP: u32 = F + 0x8000;
    const PACKET: u32 = F + 0x1_0000;
    /// The live deferred-draw ring's documented allocation (its layout spans `0x69cc8` bytes,
    /// longer than the private fixture window; seeded as the other render units do).
    const DEFER_MAN: u32 = 0x0080_95f0;

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => (r.next_u32() as u64) << 32,
        }
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);
        c.bus.write64(RESULT, 0);
        fill(c, &mut r, GM, 0x5a90 / 4);
        fill(c, &mut r, TOP, 0x20 / 4);
        fill(c, &mut r, PACKET, 0x400 / 4);
        r
    }

    fn ring_count(seed: u32, r: &mut Rng) -> u32 {
        match seed % 10 {
            0 => 0,
            1 => 1,
            2 => 5,
            3 => 2599,
            4 => 2600,
            5 => 2601,
            6 => 0xffff_ffff,
            7 => 0x8000_0000,
            8 => 0x7fff_ffff,
            _ => r.next_u32() % 2600,
        }
    }

    /// Seed the live deferred ring: the record slot the body will write (when the signed count is
    /// below 2600) gets random background bytes, then the count, matrix index and scissor index
    /// are set.
    fn seed_ring(c: &mut Cpu, r: &mut Rng, count: u32) {
        if (count as i32 as i64) < RING_CAPACITY {
            let entry = DEFER_MAN
                .wrapping_add(RING_ENTRIES)
                .wrapping_add(count.wrapping_shl(RING_ENTRY_SHIFT));
            fill(c, r, entry, 0x60 / 4);
        }
        c.bus.write32(DEFER_MAN + RING_COUNT, count);
        c.bus.write32(DEFER_MAN + RING_KEY, r.next_u32());
        c.bus.write32(DEFER_MAN + RING_SCISSOR, r.next_u32());
    }

    fn seed_manager(c: &mut Cpu, r: &mut Rng, seed: u32, buf: u32, top: u32) {
        c.bus.write32(GM + GM_DEFER_MAN, DEFER_MAN);
        c.bus.write32(GM + GM_CUR_STATE, top);
        c.bus.write32(GM + GM_VIF_CURSOR, buf);
        let sc = match seed % 5 {
            0 => [0u16, 0, 512, 448],
            1 => [0xffff, 0, 1, 1],
            2 => [0, 0xffff, 0xffff, 0x8000],
            3 => [0x1234, 0x5678, 0x9abc, 0xdef0],
            _ => [
                r.next_u32() as u16,
                r.next_u32() as u16,
                r.next_u32() as u16,
                r.next_u32() as u16,
            ],
        };
        for (i, v) in sc.into_iter().enumerate() {
            c.bus.write16(GM + SCISSOR_X + 2 * i as u32, v);
        }
        let width = match seed % 7 {
            0 => 512,
            1 => 448,
            2 => 0,
            3 => 1,
            4 => 0xffff_ffff,
            5 => 0x8000_0000,
            _ => r.next_u32(),
        };
        let height = match seed % 6 {
            0 => 448,
            1 => 512,
            2 => 0,
            3 => 1,
            4 => 0xffff_ffff,
            _ => r.next_u32(),
        };
        c.bus.write32(GM + GM_FB_WIDTH, width);
        c.bus.write32(GM + GM_FB_HEIGHT, height);
        c.bus.write32(
            GM + GM_FBW,
            match seed % 4 {
                0 => 8,
                1 => 0x8000_0000,
                2 => 0xffff_ffff,
                _ => r.next_u32(),
            },
        );
        c.bus.write32(
            GM + GM_DRAW_FBP,
            match seed % 3 {
                0 => 0,
                1 => 0x8000_0000 | (r.next_u32() & 0xffff),
                _ => r.next_u32(),
            },
        );
        c.bus.write32(GM + GM_DRAW_PSM, r.next_u32());
    }

    /// `TexMan_BuildSpritePacket` gated fake: advances the cursor word at `a3` by the real
    /// packet size (0x70) and logs the call through `fakes::fake`.
    fn fake_build_sprite_packet(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_build_sprite_packet),
                ssx3_ee::s12::f_00367f18__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        let cursor_ptr = c.g[A3][0] as u32;
        let cursor = c.bus.read32(cursor_ptr);
        let next = cursor.wrapping_add(0x70);
        fakes::fake(c, TEX_MAN_BUILD_SPRITE_PACKET, ra);
        c.bus.write32(cursor_ptr, next);
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00367F18),
                fake_build_sprite_packet,
                prev_cell(fake_build_sprite_packet),
            );
        });
    }

    fn old_restore(c: &mut Cpu) {
        ssx3_ee::s12::f_0037d450__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_restore(c: &mut Cpu) {
        a_restore_render_target(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn old_fill(c: &mut Cpu) {
        ssx3_ee::s12::f_0037d800__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_fill(c: &mut Cpu) {
        a_ps2_graphics_man_fill_render_target(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    /// `RestoreRenderTarget` boundary. Branches reached over the 160 seeds (10 count classes):
    /// - ring count below 2600 (0, 1, 5, 2599, random 0..2599) -> record queued;
    /// - signed-negative counts 0xffffffff and 0x80000000 -> record queued with a wrapped
    ///   entry index (aliasing the ring base / entries base);
    /// - counts 2600, 2601 and 0x7fffffff -> ring full, only the cursor advance;
    /// - packet cursor aliases the manager scissor (`gm+0x58c0`) so the second scissor reads the
    ///   first scissor's stored value, and aliases the frame-width/height words (`gm+0x59c8`);
    /// - some seeds alias `top` to `ring - 8` so the flag-word store overwrites the ring count
    ///   before the count is re-read.
    /// No branch is unreached; there are no guest calls.
    #[test]
    fn restore_render_target_boundary() {
        fakes::boundary_mapped(
            old_restore,
            new_restore,
            160,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_RESTORE);
                let count = ring_count(seed, &mut r);
                seed_ring(c, &mut r, count);
                let top = if (seed / 5) % 6 == 5 {
                    DEFER_MAN.wrapping_sub(8)
                } else {
                    TOP
                };
                let buf = match (seed / 2) % 9 {
                    0 => PACKET,
                    1 => PACKET + 0x10,
                    2 => PACKET + 0x80,
                    3 => PACKET + 0x100,
                    4 => PACKET + 0x170,
                    5 => PACKET + 0x200,
                    6 => PACKET + 0x280,
                    7 => GM + 0x58c0,
                    _ => GM + 0x59c8,
                };
                seed_manager(c, &mut r, seed, buf, top);
                c.g[A0][0] = high_bits(&mut r, seed) | GM as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// `FillRenderTarget` boundary. Branches reached over the 160 seeds (10 count classes):
    /// - the `TexMan_BuildSpritePacket` call is reached once on every seed with whole `a0`..`a3`
    ///   lanes (sign-extended texMan pointer, noncanonical incoming `id`/`argb` high halves, and
    ///   the stack cursor pointer);
    /// - ring count below 2600 (0, 1, 5, 2599, random) and signed-negative 0xffffffff /
    ///   0x80000000 -> record queued; counts 2600, 2601, 0x7fffffff -> ring full;
    /// - cursor values exercise the `0x0fffffff` mask: `0x0fff_ffb0` -> next 0x20,
    ///   `0x8fff_fff0` -> header 0xbfff_fff0 -> next 0x60, and cursors aliasing `gm+0x5a00`;
    /// - some seeds alias `top` to `ring - 8` so the flag-word store overwrites the ring count.
    /// No branch is unreached.
    #[test]
    fn ps2_graphics_man_fill_render_target_boundary() {
        install_fakes();
        fakes::boundary(old_fill, new_fill, 160, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_FILL);
            let count = ring_count(seed, &mut r);
            seed_ring(c, &mut r, count);
            let top = if (seed / 5) % 6 == 5 {
                DEFER_MAN.wrapping_sub(8)
            } else {
                TOP
            };
            let buf = match (seed / 2) % 8 {
                0 => PACKET,
                1 => PACKET + 0x80,
                2 => PACKET + 0x200,
                3 => GM + 0x5a00,
                4 => 0x0fff_ffb0,
                5 => 0x8fff_fff0,
                6 => PACKET + 0x100,
                _ => PACKET + 0x170,
            };
            seed_manager(c, &mut r, seed, buf, top);
            let tex_man = match seed % 4 {
                0 => F + 0x2_0000,
                1 => 0x8000_0000 | (F + 0x2_0000),
                2 => 0,
                _ => r.next_u32(),
            };
            c.bus.write32(GM + GM_TEX_MAN, tex_man);
            c.g[A0][0] = high_bits(&mut r, seed) | GM as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | 0x1234_0000u64 | (seed as u64 & 0xffff);
            c.g[A2][0] = high_bits(&mut r, seed / 3) | 0x5678_0000u64 | (seed as u64 & 0xffff);
            c.g[A3][0] = full64(&mut r);
        });
    }
}
