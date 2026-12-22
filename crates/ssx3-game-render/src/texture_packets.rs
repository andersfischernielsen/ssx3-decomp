//! Render to a texture, then fill a texture-sized sprite with a flat colour.

use crate::abi::{self, arg};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::reg::{V0, V1};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

const TEXTURES: u32 = 8;
const TBP: u32 = 0x28;
const TEX0: u32 = 0x38;
const FRAME_1: u64 = 0x4c;
const SCISSOR_1: u64 = 0x40;
const XYOFFSET_1: u64 = 0x18;
const AD: u64 = 0xe;
const ORIGIN: i32 = 2048;

fn texture(c: &mut Cpu, manager: Addr, slot: u32) -> Addr {
    Addr(manager.off(TEXTURES).off(slot << 2).read_u32(c))
}

/// TEX0 stores log2 dimensions. TW itself survives the final calculation.
fn dimensions(tex0: u64) -> (i32, i32, u32) {
    let tw = ((tex0 >> 26) & 15) as u32;
    let th = (tex0 >> 30) & 15;
    (1 << tw, 1 << th, tw)
}

/// GS coordinates are in sixteenths of a pixel. Negative coordinates
/// extend through the higher fields when the game packs the two words.
fn fixed(pixels: i32) -> u64 {
    (pixels << 4) as u64
}

/// Point the frame buffer at the texture and centre the full drawing area.
/// Each register uses the TEX0 visible after writing the previous pair.
fn build_upload(c: &mut Cpu, manager: Addr, slot: u32, cursor: Addr) -> (u64, u32) {
    let tex = texture(c, manager, slot);
    let packet = Addr(cursor.read_u32(c));
    packet.sd(c, 0x1000_0005); // DMA CNT, five quadwords
    packet.off(0x20).sd(c, 0x1000_0000_0000_8003); // GIF A+D, three writes
    packet.off(0x10).sd(c, 0x1100_0000_0000_0000); // VIF FLUSH
    packet.off(0x18).sd(c, 0x5000_0004_0000_0000); // VIF DIRECT 4
    packet.off(0x28).sd(c, AD);
    packet.off(8).sd(c, 0);

    let tex0 = tex.off(TEX0).ld(c);
    let base = tex.off(TBP).read_u32(c) as i32;
    let (width, _, _) = dimensions(tex0);
    let format = (tex0 >> 20) & 0x3f;
    let frame = (base >> 5) as u64 | (((width >> 6) as u64) << 16) | (format << 24);
    packet.off(0x38).sd(c, FRAME_1);
    packet.off(0x30).sd(c, frame);

    let (width, height, _) = dimensions(tex.off(TEX0).ld(c));
    packet.off(0x48).sd(c, SCISSOR_1);
    packet.off(0x40).sd(
        c,
        (((width - 1) as u64) << 16) | (((height - 1) as u64) << 48),
    );

    let (width, height, tw) = dimensions(tex.off(TEX0).ld(c));
    let offset = fixed(ORIGIN - width / 2) | (fixed(ORIGIN - height / 2) << 32);
    packet.off(0x58).sd(c, XYOFFSET_1);
    packet.off(0x50).sd(c, offset);
    cursor.write_u32(c, packet.off(0x60).0);
    (offset, tw)
}

fn a_upload(c: &mut Cpu) {
    let (offset, tw) = build_upload(c, Addr(arg(c, 0)), arg(c, 1), Addr(arg(c, 2)));
    abi::set_reg(c, V0, offset);
    abi::set_word(c, V1, tw);
    abi::ret(c);
}

/// Scale ARGB with the EE FPU before truncating. Each converted word
/// contributes all its bits, even for negative or overbright channels.
fn sprite_colour(c: &mut Cpu, colour: Addr) -> (u64, i32) {
    const SCALE: FpuF32 = FpuF32(0x4300_0000); // 128
    let green = colour.off(8).read_fpu(c) * SCALE;
    let blue = colour.off(12).read_fpu(c) * SCALE;
    let alpha = (colour.read_fpu(c) * SCALE).to_i32();
    let red = colour.off(4).read_fpu(c) * SCALE;
    let rgbaq = red.to_i32() as u64
        | ((green.to_i32() as u64) << 8)
        | ((blue.to_i32() as u64) << 16)
        | ((alpha as u64) << 24)
        | (u64::from(FpuF32::ONE.0) << 32);
    (rgbaq, alpha)
}

/// Draw a sprite at Z=1, then inset the scissor by one pixel on each edge.
fn build_sprite(
    c: &mut Cpu,
    manager: Addr,
    slot: u32,
    colour: Addr,
    cursor: Addr,
) -> (u64, u32, i32) {
    const Z_ONE: u64 = 1 << 32;
    const SCISSOR_MIN: u64 = 0x0000_0001_0000_0001;
    let packet = Addr(cursor.read_u32(c));
    let tex = texture(c, manager, slot);
    packet.off(0x18).sd(c, 0x5000_0005_0000_0000); // VIF DIRECT 5
    packet.sd(c, 0x1000_0006); // DMA CNT, six quadwords
    packet.off(0x20).sd(c, 0x4400_0000_0000_0001); // GIF REGLIST
    packet.off(0x28).sd(c, 0x5510); // PRIM, RGBAQ, XYZ2, XYZ2
    packet.off(0x30).sd(c, 0x10e); // sprite
    packet.off(8).sd(c, 0);
    packet.off(0x10).sd(c, 0);

    let (rgbaq, alpha) = sprite_colour(c, colour);
    packet.off(0x38).sd(c, rgbaq);

    let (width, height, _) = dimensions(tex.off(TEX0).ld(c));
    let start = fixed(ORIGIN - width / 2) | (fixed(ORIGIN - height / 2) << 16) | Z_ONE;
    packet.off(0x40).sd(c, start);

    let (width, height, _) = dimensions(tex.off(TEX0).ld(c));
    packet.off(0x50).sd(c, 0x1000_0000_0000_8001); // GIF A+D, one write
    packet.off(0x58).sd(c, AD);
    let end = fixed(ORIGIN + 1 + width / 2) | (fixed(ORIGIN + 1 + height / 2) << 16) | Z_ONE;
    packet.off(0x48).sd(c, end);

    let (width, height, tw) = dimensions(tex.off(TEX0).ld(c));
    let partial = SCISSOR_MIN | (((height - 2) as u64) << 48);
    packet.off(0x68).sd(c, SCISSOR_1);
    packet
        .off(0x60)
        .sd(c, partial | (((width - 2) as u64) << 16));
    cursor.write_u32(c, packet.off(0x70).0);
    (partial, tw, alpha)
}

fn a_sprite(c: &mut Cpu) {
    let (partial, tw, alpha) = build_sprite(
        c,
        Addr(arg(c, 0)),
        arg(c, 1),
        Addr(arg(c, 2)),
        Addr(arg(c, 3)),
    );
    abi::set_reg(c, V0, partial);
    abi::set_word(c, V1, tw);
    // The last conversion leaves the integer alpha bits in f0.
    c.f[0] = alpha as u32;
    abi::ret(c);
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0036_7db8, a_upload, "TexMan_BuildUploadPacket"),
    (0x0036_7f18, a_sprite, "TexMan_BuildSpritePacket"),
];

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes, DATA};
    use crate::ssx3_ee::s12;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, SP};

    const BASE: u32 = DATA + 0x6f_1000;
    const OUTPUT: u32 = BASE + 0x200;
    const RESULT: u32 = BASE + 0x400;
    const SEEDS: u32 = 128;

    fn observe(c: &mut Cpu, entry: GuestFn, cursor_reg: usize) {
        let cursor = c.g[cursor_reg][0] as u32;
        entry(c);
        // Include the caller's cursor even when it lives on the stack.
        let next = c.bus.read32(cursor);
        c.bus.write32(RESULT, next);
        c.bus.write32(RESULT + 4, c.pc);
        c.sd(RESULT + 8, c.g[SP][0]);
        c.sd(RESULT + 16, c.g[V0][0]);
        c.sd(RESULT + 24, c.g[V1][0]);
        c.bus.write32(RESULT + 32, c.f[0]);
    }

    // Both builders are straight-line. Exercise both doubleword alignments,
    // the callers' uncached segment and stack cursor, and aliases between
    // every packet pair and TEX0. Non-alias cases cover TW/TH 0..15.
    fn setup(c: &mut Cpu, seed: u32, entry: u32, cursor_reg: usize) {
        let mut rng = fakes::machine(c, seed, entry.into(), 0);
        c.pc = entry;
        difftest::fill(c, &mut rng, BASE, 0x100);
        let packet = OUTPUT + 8 * (seed & 1);
        let case = seed / 2;
        let tex = match case {
            0..=13 => packet + 8 * case - 0x38,
            _ => BASE + 0x100,
        };
        let cursor = match case {
            14 => packet + 0x10,
            15 => packet + 0x48,
            16..=31 => difftest::SP,
            _ => BASE + 0xf4,
        };
        let slot = 1 + case % 9;
        let manager = if case == 32 {
            packet - 8 - 4 * slot
        } else {
            BASE
        };
        let tw = case & 15;
        let th = (case * 7 + 3) & 15;
        let format = (case * 13 + 5) & 63;
        let tex0 = (rng.next_u32() as u64) << 34
            | ((th as u64) << 30)
            | ((tw as u64) << 26)
            | ((format as u64) << 20)
            | 0x5_03ed;
        c.bus.write64(tex + 0x38, tex0);
        let base = if seed & 1 == 0 { 0x123f } else { 0x8000_0f81 };
        c.bus.write32(tex + 0x28, base);
        c.bus.write32(manager + 8 + 4 * slot, tex);
        let segment = if (16..=31).contains(&case) {
            0x3000_0000
        } else {
            0
        };
        c.bus.write32(cursor, packet | segment);
        c.g[A0][0] = 0x2040_8456_0000_0000 | manager as u64;
        c.g[A1][0] = 0x9ddd_6100_0000_0000 | slot as u64;
        c.g[cursor_reg][0] = 0xa1b2_f473_0000_0000 | cursor as u64;
    }

    #[test]
    fn tex_man_build_upload_packet_boundary() {
        fakes::boundary_mapped(
            |c| observe(c, s12::f_00367db8__generated, A2),
            |c| observe(c, a_upload, A2),
            SEEDS,
            &|c, seed| setup(c, seed, 0x0036_7db8, A2),
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn tex_man_build_sprite_packet_boundary() {
        fakes::boundary_mapped(
            |c| observe(c, s12::f_00367f18__generated, A3),
            |c| observe(c, a_sprite, A3),
            SEEDS,
            &|c, seed| {
                setup(c, seed, 0x0036_7f18, A3);
                let case = seed / 2;
                // Put the four input words across header writes, the colour
                // output itself, and later stores. Include 4-byte alignment.
                let colour = match case {
                    33..=49 => OUTPUT + 8 * (seed & 1) + 4 * (case - 33),
                    _ => BASE + 0x164,
                };
                let mut channels = [0.997f32, 0.125, 0.375, 0.75];
                match case {
                    50..=53 => channels[(case - 50) as usize] = -0.25,
                    54..=57 => channels[(case - 54) as usize] = 4.125,
                    58..=61 => channels[(case - 58) as usize] = f32::from_bits(0x7fc0_1234),
                    62 => channels = [f32::from_bits(1), -0.0, 1.0, -1.0],
                    _ => {}
                }
                for (i, channel) in channels.into_iter().enumerate() {
                    c.bus.write32(colour + i as u32 * 4, channel.to_bits());
                }
                c.g[A2][0] = 0x2768_13a0_0000_0000 | colour as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }
}
