//! `seg_1dcd10` (segment loader), native (`docs/plans/single-loop.md`, cluster n31, list
//! `list-n31-seg-seg_1dcd10-1`): the fog-particle key comparator and the fog-particle SPR draw
//! producer, in list order.
//!
//! `desc_key4_sort_compare` is the comparator of the descending key sort: it loads the
//! sign-extended 32-bit depth word at +4 of both key records and returns 1 when lhs < rhs, 0 when
//! equal and -1 otherwise.
//!
//! `FogParticleMan_DrawParticles` keeps the output list, the SPR stream object (`gp+0x1384`),
//! the graphics manager (`gp+0x2a90`), the current render-state record and the DeferMan record
//! ring in guest RAM at their real addresses and layouts, reached through the named offsets
//! below. Its two register-level SPR stream calls stay `gcall` calls by address with whole 64-bit
//! argument lanes (same call log as the old bodies): `SprStream_BeginBlock(spr, gm->buf, -1, 0)`
//! and `SprStream_EndBlockAligned(spr, packet_end, 4)`. The packet header and sprite records, the
//! render-state scissor field and the DeferMan record copy (the old unaligned
//! `ldl`/`ldr`/`sdl`/`sdr` grouping) are written in the old order; the record pointer uses the
//! uncached `0x30000000` alias of the ring.
//!
//! Floats: every sprite calculation is PS2 FPU `mul.s`/`cvt.w.s` on [`FpuF32`] in the old
//! operation order, including the sign-extended 64-bit packing the old `mfc1`/`lw` pairs leave in
//! the packet words. Not reproduced on purpose: cycle charges, the guest stack frame/saved
//! registers and the stack `st0`/`st1` copies, FPU register leftovers, event back-edge delivery
//! timing (native code charges no cycles, so the 60 Hz boundary fixtures never make an event
//! due), and the stale argument register the old body leaves for the two SPR stream callees that
//! ignore it. A `SprStream` size that leaves `max <= 0` while particles remain would spin in the
//! old body; the native body halts with a diagnostic there (unreached by the fixtures and the
//! game's initialized stream). Kernel services: none. No function is held out of `TYPED`.

use crate::abi::{arg, ret, set_ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{GP, RA};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::fog::{FogSprite, read_fog_keys, read_fog_man};
use std::ops::Mul;

type R<T> = Result<T, Unwound>;

// --- Guest entry points and data. --------------------------------------------------------------

const ENTRY_DESC_KEY4_SORT_COMPARE: u32 = 0x002d_c168;
const ENTRY_FOG_PARTICLE_MAN_DRAW_PARTICLES: u32 = 0x002d_c7b0;

/// `SprStream_BeginBlock(spr, dst, size, flags)` (0x38f460).
const SPR_STREAM_BEGIN_BLOCK: u32 = 0x0038_f460;
/// `SprStream_EndBlockAligned(spr, end, flags)` (0x38f668).
const SPR_STREAM_END_BLOCK_ALIGNED: u32 = 0x0038_f668;

/// `gp + 0x1384`: pointer to the `SprStream` (`0x004a4474` in the image).
const GP_SPR_STREAM: u32 = 0x1384;
/// `gp + 0x2a90`: pointer to the `PS2GraphicsMan` (`0x004a5b80` in the image).
const GP_GRAPHICS_MAN: u32 = 0x2a90;

/// The `SpriteStream` size field: an `int size : 28` bitfield at +0x10.
const SPR_STREAM_SIZE: u32 = 0x10;

/// `sOut_C190` (the fog particle output list): count at +0, sprites at +0x10.
#[cfg(test)]
const OUT_SPRITES: u32 = 0x10;
#[cfg(test)]
const SPRITE_STRIDE: u32 = 0x30;
#[cfg(test)]
const SPRITE_A_X: u32 = 0x00;
#[cfg(test)]
const SPRITE_A_Y: u32 = 0x04;
#[cfg(test)]
const SPRITE_A_Z: u32 = 0x08;
#[cfg(test)]
const SPRITE_A_W: u32 = 0x0c;
#[cfg(test)]
const SPRITE_B_X: u32 = 0x10;
#[cfg(test)]
const SPRITE_B_Y: u32 = 0x14;
#[cfg(test)]
const SPRITE_B_Z: u32 = 0x18;
#[cfg(test)]
const SPRITE_COL: u32 = 0x20;

/// `sKey_C190` index table `D_00537AC0` (`sKey { int idx; int depth; }`).
const FOG_KEY_TABLE: u32 = 0x0053_7ac0;
#[cfg(test)]
const FOG_KEY_STRIDE: u32 = 8;
const FOG_KEY_IDX: u32 = 0;

/// `PS2GraphicsMan` fields read and written by the fog draw.
const GFX_RENDER_STATE: u32 = 0x0e84;
const GFX_DEFER_MAN: u32 = 0x18f0;
const GFX_VIF_CURSOR: u32 = 0x5a00;

/// `sRS_C7B0` (current render-state record, 0x14 bytes): the scissor index sits in `f8` bits 0..4.
const RS_F8: u32 = 0x08;
const RS_SCISSOR_MASK: u32 = 0x1f;

/// `DeferMan` (`sRing_C7B0`): record count, embedded record array at +0x80 (0x80 bytes each),
/// record cap 2600, current matrix/scissor indices near the end.
const DEFER_COUNT: u32 = 0x00;
const DEFER_RECORDS: u32 = 0x80;
const DEFER_RECORD_STRIDE: u32 = 0x80;
const DEFER_RECORD_CAP: i64 = 0xA28;
const DEFER_MATRIX_INDEX: u32 = 0x69cc0;
const DEFER_SCISSOR_INDEX: u32 = 0x69cc4;
const DEFER_UNCACHED: u32 = 0x3000_0000;

/// `sEnt_C7B0` (DeferMan draw record, 0x80 bytes; the first 0x20 bytes are filled).
const RECORD_RS: u32 = 0x00;
const RECORD_RS_TEX: u32 = 0x10;
const RECORD_BUF: u32 = 0x14;
const RECORD_NEXT: u32 = 0x18;
const RECORD_KEY: u32 = 0x1c;
const RECORD_FLAG: u32 = 0x1e;

/// The fog SPR packet: a 10-qword header then 5 qwords per sprite and an optional pad qword.
const PACKET_HEADER_BYTES: u32 = 0x50;
const PACKET_SPRITE_BYTES: u32 = 0x28;
const PACKET_PAD_BYTES: u32 = 8;
const PACKET_CURSOR_GAP: u32 = 0x10;
const ST_ZERO_BITS: u32 = 0x0000_0000;
const ST_ONE_BITS: u32 = 0x3f80_0000;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

/// `cvt.w.s` result as the old `mfc1` leaves it: a sign-extended 32-bit integer in a GPR.
#[inline]
fn cvt_sx(bits: u32) -> u64 {
    sx(FpuF32(bits).to_i32() as u32)
}

/// `PackST_C7B0(uv, q)`: both `uv * q` products through `mul.s`, packed as raw float bits with
/// the old `lw`/`mfc1` sign extension of the low word.
fn pack_st(u_bits: u32, v_bits: u32, q_bits: u32) -> u64 {
    let s = FpuF32(u_bits).mul(FpuF32(q_bits)).0;
    let t = FpuF32(v_bits).mul(FpuF32(q_bits)).0;
    sx(s) | (sx(t) << 32)
}

/// `(int)x | (int)y << 16 | (int)(z * q) << 32`, with the old sign-extended 64-bit combining.
fn pack_xyz(x_bits: u32, y_bits: u32, z_bits: u32, q_bits: u32) -> u64 {
    let x = cvt_sx(x_bits);
    let y = cvt_sx(y_bits);
    let scaled_z = FpuF32(z_bits).mul(FpuF32(q_bits)).0;
    let z = cvt_sx(scaled_z);
    (y << 16) | x | (z << 32)
}

/// The `SprStream` size bitfield extraction and `NumFit_C7B0(size - 4, 5) - 1`.
fn fog_max_from_size(word: u32) -> i32 {
    let size = ((word.wrapping_shl(4)) as i32) >> 4;
    let scaled = (size.wrapping_sub(4) as u32).wrapping_shl(1) as i32;
    (scaled / 5).wrapping_sub(1)
}

/// `qwc` of a chunk: `((n * 5) >> 1) + (3 even, 4 odd)` with the old wrapping 32-bit ops.
fn fog_qwc(n: i32, odd: bool) -> u32 {
    let five = (n as u32).wrapping_shl(2).wrapping_add(n as u32);
    let half = ((five as i32) >> 1) as u32;
    half.wrapping_add(if odd { 4 } else { 3 })
}

/// The old `ldl rt, addr+7` + `ldr rt, addr` pair: an unaligned little-endian 64-bit load.
fn load_unaligned64(c: &mut Cpu, addr: u32) -> u64 {
    let shift = addr & 7;
    let base = addr & !7;
    if shift == 0 {
        return c.bus.read64(base);
    }
    let high = c.bus.read64(base.wrapping_add(8));
    let low = c.bus.read64(base);
    (low >> (shift * 8)) | (high << ((8 - shift) * 8))
}

/// `sdl rt, addr` (the high part of an unaligned little-endian 64-bit store).
fn sdl(c: &mut Cpu, addr: u32, v: u64) {
    let shift = addr & 7;
    let base = addr & !7;
    let mem = c.bus.read64(base);
    let mask = if shift == 7 {
        0
    } else {
        u64::MAX << ((shift + 1) * 8)
    };
    let out = (mem & mask) | (v >> (56 - shift * 8));
    c.bus.write64(base, out);
}

/// `sdr rt, addr` (the low part of an unaligned little-endian 64-bit store).
fn sdr(c: &mut Cpu, addr: u32, v: u64) {
    let shift = addr & 7;
    let base = addr & !7;
    let mem = c.bus.read64(base);
    let mask = if shift == 0 {
        0
    } else {
        u64::MAX >> ((8 - shift) * 8)
    };
    let out = (mem & mask) | (v << (shift * 8));
    c.bus.write64(base, out);
}

/// The old `sdl rt, addr+7` + `sdr rt, addr` pair.
fn store_unaligned64(c: &mut Cpu, addr: u32, v: u64) {
    sdl(c, addr.wrapping_add(7), v);
    sdr(c, addr, v);
}

/// Writes one 10-qword fog packet header in the old store order.
fn write_packet_header(c: &mut Cpu, p: u32, n: i32, qwc: u32) {
    let q0 = sx(qwc.wrapping_add(1)) | 0x1000_0000u64;
    let q3 = ((qwc | 0x5000_0000) as u64) << 32;
    let q8 = sx((n as u32) | 0x8000) | 0x5400_0000_0000_0000u64;
    c.sd(p, q0);
    c.sd(p.wrapping_add(0x18), q3);
    c.sd(p.wrapping_add(0x20), 0x1400_0000_0000_8001u64);
    c.sd(p.wrapping_add(0x30), 0x56);
    c.sd(p.wrapping_add(0x40), q8);
    c.sd(p.wrapping_add(0x48), 0x0005_2512);
    c.sd(p.wrapping_add(0x08), 0);
    c.sd(p.wrapping_add(0x10), 0);
    c.sd(p.wrapping_add(0x28), 0);
    c.sd(p.wrapping_add(0x38), 0);
}

/// The 5 qwords of one sprite record (ST, RGBAQ, XYZ2, ST, XYZ2) the packet holds for `s`.
pub fn packet_sprite_words(s: &FogSprite) -> [u64; 5] {
    let q = s.top_left[3].to_bits();
    let st0 = pack_st(ST_ZERO_BITS, ST_ZERO_BITS, q);

    let col2 = cvt_sx(s.colour[2].to_bits());
    let col1 = cvt_sx(s.colour[1].to_bits());
    let col3 = cvt_sx(s.colour[3].to_bits());
    let col0 = cvt_sx(s.colour[0].to_bits());
    let rgba = (col2 << 8) | col1 | (col3 << 16) | (col0 << 24) | (sx(q) << 32);

    let [ax, ay, az, _] = s.top_left.map(f32::to_bits);
    let [bx, by, bz, _] = s.bottom_right.map(f32::to_bits);
    [
        st0,
        rgba,
        pack_xyz(ax, ay, az, q),
        pack_st(ST_ONE_BITS, ST_ONE_BITS, q),
        pack_xyz(bx, by, bz, q),
    ]
}

/// Writes one 5-qword sprite record at `p` from the typed sprite.
fn write_packet_sprite(c: &mut Cpu, p: u32, s: &FogSprite) {
    for (i, w) in packet_sprite_words(s).into_iter().enumerate() {
        c.sd(p.wrapping_add(8 * i as u32), w);
    }
}

// --- desc_key4_sort_compare (0x002dc168). -----------------------------------------------------

/// `int cFogParticleMan__FogSortFuc(tFogSortKey* lhs, tFogSortKey* rhs)` (0x2dc168): compares
/// the sign-extended words at +4 (`miZ`); 1 when lhs < rhs, 0 when equal, -1 otherwise.
pub fn desc_key4_sort_compare(c: &mut Cpu, lhs: u32, rhs: u32) -> i32 {
    let lhs_z = c.lw(lhs.wrapping_add(4)) as i32;
    let rhs_z = c.lw(rhs.wrapping_add(4)) as i32;
    if lhs_z < rhs_z {
        1
    } else if rhs_z < lhs_z {
        -1
    } else {
        0
    }
}

// --- FogParticleMan_DrawParticles (0x002dc7b0). -----------------------------------------------

/// `void cPS2FogParticleMan_DrawParticles(sOut_C190* out)` (0x2dc7b0): splits `out->count`
/// sprites into chunks that fit the SPR stream, builds each fog packet in scratchpad, ends the
/// block with `SprStream_EndBlockAligned`, records the packet in the DeferMan ring when its
/// count is below 2600, and advances the graphics manager's cursor by 0x10 past each packet.
pub fn fog_particle_man_draw_particles(c: &mut Cpu, out: u32) -> R<()> {
    let gp_word = gp(c);
    let spr = rd32(c, gp_word.wrapping_add(GP_SPR_STREAM));
    // One read of the manager: the count, and the sprites when there is something to draw (the
    // callees below never write them).
    let (mut left, sprites) = read_fog_man(c, out, |m| {
        (
            m.num_sphere,
            (m.num_sphere > 0).then(|| Box::new(m.sprites)),
        )
    });
    let size_word = rd32(c, spr.wrapping_add(SPR_STREAM_SIZE));
    let gfx = rd32(c, gp_word.wrapping_add(GP_GRAPHICS_MAN));
    let max = fog_max_from_size(size_word);
    if left <= 0 {
        return Ok(());
    }
    if max <= 0 {
        (c.hooks.fatal)(
            c,
            ENTRY_FOG_PARTICLE_MAN_DRAW_PARTICLES,
            "fog particle stream size leaves no room",
        );
        return Ok(());
    }

    let mut start: i32 = 0;
    while left > 0 {
        let n = if left < max { left } else { max };
        let buf = rd32(c, gfx.wrapping_add(GFX_VIF_CURSOR));
        let spr = rd32(c, gp_word.wrapping_add(GP_SPR_STREAM));
        let packet = gcall(c, SPR_STREAM_BEGIN_BLOCK, [spr, buf, 0xffff_ffff, 0])?;

        let odd = (n & 1) != 0;
        let qwc = fog_qwc(n, odd);
        let end = start.wrapping_add(n);
        let new_left = left.wrapping_sub(n);
        write_packet_header(c, packet, n, qwc);
        let mut p = packet.wrapping_add(PACKET_HEADER_BYTES);

        // The chunk's keys in one read (the packet writes below never touch them); an index past
        // the 256 keys, which the game never reaches, still reads the guest word.
        let key_idx: Vec<Option<i32>> = read_fog_keys(c, |k| {
            (0..n)
                .map(|j| {
                    k.keys
                        .get(start.wrapping_add(j) as u32 as usize)
                        .map(|e| e.idx)
                })
                .collect()
        });
        for j in 0..n {
            let idx = match key_idx[j as usize] {
                Some(idx) => idx,
                None => {
                    let key =
                        FOG_KEY_TABLE.wrapping_add((start.wrapping_add(j) as u32).wrapping_shl(3));
                    c.lw(key.wrapping_add(FOG_KEY_IDX)) as i32
                }
            };
            let Some(sprite) = sprites.as_ref().and_then(|s| s.get(idx as u32 as usize)) else {
                (c.hooks.fatal)(
                    c,
                    ENTRY_FOG_PARTICLE_MAN_DRAW_PARTICLES,
                    "fog sort key index outside the sprites",
                );
                return Ok(());
            };
            write_packet_sprite(c, p, sprite);
            p = p.wrapping_add(PACKET_SPRITE_BYTES);
        }

        let spr_for_end = if odd {
            c.sd(p, 0);
            p = p.wrapping_add(PACKET_PAD_BYTES);
            rd32(c, gp_word.wrapping_add(GP_SPR_STREAM))
        } else {
            rd32(c, gp_word.wrapping_add(GP_SPR_STREAM))
        };
        let next = gcall(c, SPR_STREAM_END_BLOCK_ALIGNED, [spr_for_end, p, 4])?;

        let defer = rd32(c, gfx.wrapping_add(GFX_DEFER_MAN));
        let first_count = c.lw(defer.wrapping_add(DEFER_COUNT)) as i64;
        let render_state = rd32(c, gfx.wrapping_add(GFX_RENDER_STATE));
        if first_count < DEFER_RECORD_CAP {
            let f8 = c.lw(render_state.wrapping_add(RS_F8));
            let scissor_addr = defer.wrapping_add(DEFER_SCISSOR_INDEX);
            let scissor = (c.lw(scissor_addr) as u32) & RS_SCISSOR_MASK;
            let f8_new = (f8 & !(RS_SCISSOR_MASK as u64)) | scissor as u64;
            c.sw(render_state.wrapping_add(RS_F8), f8_new);

            let count = c.lw(defer.wrapping_add(DEFER_COUNT)) as u32;
            let key = c.lw(defer.wrapping_add(DEFER_MATRIX_INDEX));
            let record_offset = count.wrapping_mul(DEFER_RECORD_STRIDE);
            let records_addr = defer.wrapping_add(DEFER_RECORDS) | DEFER_UNCACHED;
            let record = record_offset.wrapping_add(records_addr);
            c.sw(
                defer.wrapping_add(DEFER_COUNT),
                count.wrapping_add(1) as u64,
            );

            let rs_lo = load_unaligned64(c, render_state.wrapping_add(RECORD_RS));
            let rs_mid = load_unaligned64(c, render_state.wrapping_add(0x08));
            let rs_tex = c.lw(render_state.wrapping_add(RECORD_RS_TEX));
            store_unaligned64(c, record, rs_lo);
            store_unaligned64(c, record.wrapping_add(0x08), rs_mid);
            c.sw(record.wrapping_add(RECORD_RS_TEX), rs_tex);
            c.sw(record.wrapping_add(RECORD_BUF), buf as u64);
            c.sh(record.wrapping_add(RECORD_KEY), key);
            c.sh(record.wrapping_add(RECORD_FLAG), 0);
            c.sw(record.wrapping_add(RECORD_NEXT), next as u64);
        }

        let new_buf = sx(next.wrapping_add(PACKET_CURSOR_GAP));
        left = new_left;
        c.sw(gfx.wrapping_add(GFX_VIF_CURSOR), new_buf);
        let more = left > 0;
        start = end;
        if !more {
            break;
        }
    }
    Ok(())
}

// --- Register adapters. ------------------------------------------------------------------------

fn a_desc_key4_sort_compare(c: &mut Cpu) {
    let v = desc_key4_sort_compare(c, arg(c, 0), arg(c, 1));
    set_ret(c, v as u32);
    ret(c);
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_fog_particle_man_draw_particles(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = fog_particle_man_draw_particles(c, arg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        ENTRY_DESC_KEY4_SORT_COMPARE,
        a_desc_key4_sort_compare,
        "desc_key4_sort_compare",
    ),
    (
        ENTRY_FOG_PARTICLE_MAN_DRAW_PARTICLES,
        a_fog_particle_man_draw_particles,
        "FogParticleMan_DrawParticles",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, maybe_stale};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::fog::FogParticleMan;

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row `seg_1dcd10`).
    const GATE: u32 = DATA + 0x4460;
    const MAGIC: u32 = 0x5e31_0004;

    // Fixture words: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIXTURE: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIXTURE;
    const RESULT_PC: u32 = FIXTURE + 8;
    const BEGIN_COUNT: u32 = FIXTURE + 0x10;
    const END_COUNT: u32 = FIXTURE + 0x14;
    const UNWIND_CFG: u32 = FIXTURE + 0x18;
    const UNWIND_PC: u32 = 0xdead_0000;

    const DESC_LHS: u32 = FIXTURE + 0x100;
    const DESC_RHS: u32 = FIXTURE + 0x140;

    /// Outside the 0x3010-byte `FogParticleMan` extent of anything else in the fixture.
    const OUT: u32 = FIXTURE + 0x14000;
    const SPRITE_SLOTS: u32 = 32;
    const SPR_STREAM: u32 = FIXTURE + 0x2000;
    const CUR_STATE: u32 = FIXTURE + 0x2800;
    const GFX: u32 = FIXTURE + 0x3000;
    const PACKET_BASE: u32 = FIXTURE + 0x4000;
    const PACKET_STRIDE: u32 = 0x1000;
    const NEXT_BASE: u32 = FIXTURE + 0x10000;
    const RING: u32 = FIXTURE + 0x20000;

    const ENTRY_DESC: u32 = ENTRY_DESC_KEY4_SORT_COMPARE;
    const ENTRY_FOG: u32 = ENTRY_FOG_PARTICLE_MAN_DRAW_PARTICLES;

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let pc = c.pc;
                c.bus.write64(RESULT, c.g[V0][0]);
                c.bus.write64(RESULT_PC, pc as u64);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let pc = c.pc;
                c.bus.write64(RESULT, c.g[V0][0]);
                c.bus.write64(RESULT_PC, pc as u64);
            }
        };
    }

    pair!(
        old_desc_key4_sort_compare,
        new_desc_key4_sort_compare,
        ssx3_ee::s09::f_002dc168__generated,
        a_desc_key4_sort_compare
    );

    fn desc_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY_DESC as u64, 0);
        c.pc = ENTRY_DESC;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT_PC, 0);
        fill(c, &mut r, DESC_LHS, 8);
        fill(c, &mut r, DESC_RHS, 8);
        let edges = [0i32, -1, 1, i32::MIN, i32::MAX, 0x1234_5678, -0x1234_5678];
        let a = if seed % 3 == 0 {
            edges[(seed as usize / 3) % edges.len()]
        } else {
            r.next_u32() as i32
        };
        let b = match seed % 5 {
            0 => a,
            1 => a.wrapping_sub(1),
            2 => a.wrapping_add(1),
            _ => {
                if seed % 3 == 0 {
                    edges[(seed as usize / 3 + 3) % edges.len()]
                } else {
                    r.next_u32() as i32
                }
            }
        };
        c.bus.write32(DESC_LHS + 4, a as u32);
        c.bus.write32(DESC_RHS + 4, b as u32);
        let high = |r: &mut Rng| -> u64 {
            if r.next_u32() & 1 == 0 {
                (r.next_u32() as u64) << 32
            } else {
                0
            }
        };
        let lhs_hi = high(&mut r);
        let rhs_hi = high(&mut r);
        c.g[A0][0] = lhs_hi | DESC_LHS as u64;
        c.g[A1][0] = rhs_hi | DESC_RHS as u64;
        c.g[A2][0] = r.next_u32() as u64;
        c.g[A3][0] = r.next_u32() as u64;
    }

    #[test]
    fn desc_key4_sort_compare_boundary() {
        // Leaf (no guest calls; boundary_mapped, kernel map, no skipped ranges). Branches:
        // lhsZ < rhsZ (1), lhsZ > rhsZ (-1), equal (0), with signed edge words (min/max, +-1)
        // and random words; pointers carry high word garbage and neighbours at +0/+8.
        fakes::boundary_mapped(
            old_desc_key4_sort_compare,
            new_desc_key4_sort_compare,
            64,
            &|c, seed| desc_setup(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    // --- FogParticleMan_DrawParticles fakes and fixture. ----------------------------------------

    fn fake_begin_block(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_begin_block),
                ssx3_ee::s12::f_0038f460__generated,
            );
        }
        let n = c.bus.read32(BEGIN_COUNT);
        c.bus.write32(BEGIN_COUNT, n.wrapping_add(1));
        fakes::fake_call(c, SPR_STREAM_BEGIN_BLOCK);
        c.g[V0][0] = PACKET_BASE.wrapping_add(n.wrapping_mul(PACKET_STRIDE)) as u64;
        if c.bus.read32(UNWIND_CFG) == 1 && n == 0 {
            c.pc = UNWIND_PC;
        }
    }

    fn fake_end_block_aligned(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_end_block_aligned),
                ssx3_ee::s12::f_0038f668__generated,
            );
        }
        let n = c.bus.read32(END_COUNT);
        c.bus.write32(END_COUNT, n.wrapping_add(1));
        fakes::fake_call(c, SPR_STREAM_END_BLOCK_ALIGNED);
        c.g[V0][0] = NEXT_BASE.wrapping_add(n.wrapping_mul(0x40)) as u64;
        if c.bus.read32(UNWIND_CFG) == 2 && n == 0 {
            c.pc = UNWIND_PC;
        }
    }

    fn arm(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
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
        c.bus.write32(GATE, MAGIC);
    }

    /// Size word (low 28 signed bits) whose `NumFit(size - 4, 5) - 1` is `m`.
    fn spr_size_for_max(m: i32) -> u32 {
        let q = m + 1;
        let mut x = 5 * q;
        if x % 2 != 0 {
            x += 1;
        }
        (x / 2 + 4) as u32
    }

    fn fog_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY_FOG as u64, 0);
        arm(c);
        c.pc = ENTRY_FOG;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT_PC, 0);
        c.g[GP][0] = if seed % 5 == 0 {
            0xdead_beef_0000_0000u64 | GAME_GP as u64
        } else {
            GAME_GP as u64
        };
        c.bus.write32(BEGIN_COUNT, 0);
        c.bus.write32(END_COUNT, 0);
        c.bus.write32(
            UNWIND_CFG,
            match seed % 12 {
                0 => 1,
                1 => 2,
                _ => 0,
            },
        );

        let m = [1i32, 2, 3, 5, 6, 8][((seed / 12) as usize + (seed as usize % 5)) % 6];
        let count = match seed % 9 {
            0 => 0,
            1 => -5,
            2 => m,
            3 => m + 1,
            4 => 2 * m + 1,
            5 => 3 * m,
            6 => m + 2,
            7 => 1 + (seed as i32 % 5),
            _ => 1 + (r.next_u32() % (4 * m as u32)) as i32,
        };

        let size_word = spr_size_for_max(m) | ((r.next_u32() & 0xf) << 28);
        c.bus
            .write32(SPR_STREAM.wrapping_add(SPR_STREAM_SIZE), size_word);
        c.bus.write32(GAME_GP + GP_SPR_STREAM, SPR_STREAM);
        c.bus.write32(GAME_GP + GP_GRAPHICS_MAN, GFX);

        let cur_state = CUR_STATE + if seed % 2 == 0 { 0 } else { 4 };
        c.bus.write32(GFX + GFX_RENDER_STATE, cur_state);
        c.bus.write32(GFX + GFX_DEFER_MAN, RING);
        fill(c, &mut r, cur_state, 8);
        let buf = r.next_u32();
        c.bus.write32(GFX + GFX_VIF_CURSOR, buf);

        let ring_count = match seed % 8 {
            0 => 0,
            1 => 1,
            2 => 7,
            3 => 40,
            4 => 200,
            5 => 500,
            6 => 2600,
            _ => 5000,
        };
        c.bus.write32(RING, ring_count);
        c.bus.write32(RING + DEFER_MATRIX_INDEX, r.next_u32());
        c.bus.write32(RING + DEFER_SCISSOR_INDEX, r.next_u32());

        c.bus.write32(OUT, count as u32);
        let offsets = [
            SPRITE_A_X,
            SPRITE_A_Y,
            SPRITE_A_Z,
            SPRITE_A_W,
            SPRITE_B_X,
            SPRITE_B_Y,
            SPRITE_B_Z,
            0x1c,
            SPRITE_COL,
            SPRITE_COL + 4,
            SPRITE_COL + 8,
            SPRITE_COL + 12,
        ];
        for i in 0..SPRITE_SLOTS {
            let base = OUT
                .wrapping_add(OUT_SPRITES)
                .wrapping_add(i * SPRITE_STRIDE);
            for (k, &off) in offsets.iter().enumerate() {
                let value = if (i as usize + k + seed as usize) % 3 == 0 {
                    r.edge_f32()
                } else {
                    r.next_u32()
                };
                c.bus.write32(base.wrapping_add(off), value);
            }
        }
        for j in 0..48u32 {
            let idx = r.next_u32() % SPRITE_SLOTS;
            c.bus.write32(FOG_KEY_TABLE + FOG_KEY_STRIDE * j, idx);
            c.bus
                .write32(FOG_KEY_TABLE + FOG_KEY_STRIDE * j + 4, r.next_u32());
        }
        let hi = if seed % 3 == 0 {
            (r.next_u32() as u64) << 32
        } else {
            0
        };
        maybe_stale::<FogParticleMan>(c, &mut r, OUT);
        maybe_stale::<ssx3_game_base::fog::FogSortKeys>(c, &mut r, FOG_KEY_TABLE);
        c.g[A0][0] = hi | OUT as u64;
        c.g[A1][0] = r.next_u32() as u64;
        c.g[A2][0] = r.next_u32() as u64;
        c.g[A3][0] = r.next_u32() as u64;
    }

    fn old_fog_particle_man_draw_particles(c: &mut Cpu) {
        ssx3_ee::s09::f_002dc7b0__generated(c);
        c.bus.write64(RESULT_PC, c.pc as u64);
    }

    fn new_fog_particle_man_draw_particles(c: &mut Cpu) {
        a_fog_particle_man_draw_particles(c);
        c.bus.write64(RESULT_PC, c.pc as u64);
    }

    #[test]
    fn fog_particle_man_draw_particles_boundary() {
        // Gated fakes for SprStream_BeginBlock 0x38f460 / EndBlockAligned 0x38f668 answer a
        // private packet pointer and next cursor per call index. Branches reached: out->count
        // zero/negative (no chunks); one and several chunks; chunk n smaller than max (last
        // chunk) and equal to max; even n (no pad) and odd n (zero pad qword); sprite loop
        // counts 1 and >1; DeferMan count <2600 with record copy and >=2600 skip; both calls
        // unwinding (UNWIND_CFG 1/2) and normal return; curState record aligned mod 8 = 0 and 4;
        // all 32 sprite slots with edge/random FPU bits, col sign extensions and high pointer
        // bits. The event-due back edges (cycles) and max <= 0 halt are not reached at 60 Hz.
        fakes::boundary(
            old_fog_particle_man_draw_particles,
            new_fog_particle_man_draw_particles,
            120,
            &|c, seed| fog_setup(c, seed),
        );
    }
}
