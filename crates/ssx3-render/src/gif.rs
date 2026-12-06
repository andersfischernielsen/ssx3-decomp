//! A small GIF packet reader for the streams the VIF1 chain sends through
//! DIRECT/DIRECTHL (PATH2): it follows GIF tags across PACKED, REGLIST and
//! IMAGE data and reports the register writes that matter for draw state.
//!
//! Only PACKED A+D (register descriptor 0xe) writes are reported as
//! `(register, value)`; the other PACKED descriptors (PRIM, RGBAQ, ST, UV,
//! XYZ..) and REGLIST data are vertex data and are skipped. A tag's data may
//! continue in the next DIRECT block, so the reader keeps its position.

/// GS register ids used by the draw state.
pub mod reg {
    pub const PRIM: u8 = 0x00;
    pub const TEX0_1: u8 = 0x06;
    pub const TEX0_2: u8 = 0x07;
    pub const CLAMP_1: u8 = 0x08;
    pub const CLAMP_2: u8 = 0x09;
    pub const TEX1_1: u8 = 0x14;
    pub const TEX1_2: u8 = 0x15;
    pub const TEX2_1: u8 = 0x16;
    pub const TEX2_2: u8 = 0x17;
    pub const MIPTBP1_1: u8 = 0x34;
    pub const MIPTBP1_2: u8 = 0x35;
    pub const MIPTBP2_1: u8 = 0x36;
    pub const MIPTBP2_2: u8 = 0x37;
    pub const SCISSOR_1: u8 = 0x40;
    pub const SCISSOR_2: u8 = 0x41;
    pub const ALPHA_1: u8 = 0x42;
    pub const ALPHA_2: u8 = 0x43;
    pub const TEST_1: u8 = 0x47;
    pub const TEST_2: u8 = 0x48;
    pub const FRAME_1: u8 = 0x4c;
    pub const FRAME_2: u8 = 0x4d;
    pub const ZBUF_1: u8 = 0x4e;
    pub const ZBUF_2: u8 = 0x4f;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Mode {
    /// Expecting a GIF tag.
    #[default]
    Tag,
    /// PACKED: `left` qwords to go; `k` = current register index.
    Packed { left: u32, k: u32 },
    /// REGLIST or IMAGE: `left` qwords of data to skip.
    Skip { left: u32 },
}

/// Streaming GIF reader.
#[derive(Clone, Debug, Default)]
pub struct GifReader {
    mode: Mode,
    nreg: u32,
    regs: u64,
}

impl GifReader {
    /// Feed qwords; `out` gets every A+D write `(register, value)` in order.
    pub fn feed(&mut self, data: &[u128], out: &mut dyn FnMut(u8, u64)) {
        for &q in data {
            match self.mode {
                Mode::Tag => {
                    let nloop = (q & 0x7fff) as u32;
                    let flg = ((q >> 58) & 3) as u32;
                    let nreg = match ((q >> 60) & 0xf) as u32 {
                        0 => 16,
                        n => n,
                    };
                    self.nreg = nreg;
                    self.regs = (q >> 64) as u64;
                    let qwords = match flg {
                        0 => nloop * nreg,
                        1 => (nloop * nreg).div_ceil(2),
                        _ => nloop,
                    };
                    if qwords > 0 {
                        self.mode = if flg == 0 {
                            Mode::Packed { left: qwords, k: 0 }
                        } else {
                            Mode::Skip { left: qwords }
                        };
                    }
                }
                Mode::Packed { left, k } => {
                    let desc = ((self.regs >> (4 * k)) & 0xf) as u8;
                    if desc == 0xe {
                        out(((q >> 64) & 0xff) as u8, q as u64);
                    }
                    let k = if k + 1 == self.nreg { 0 } else { k + 1 };
                    self.mode = if left > 1 {
                        Mode::Packed { left: left - 1, k }
                    } else {
                        Mode::Tag
                    };
                }
                Mode::Skip { left } => {
                    self.mode = if left > 1 {
                        Mode::Skip { left: left - 1 }
                    } else {
                        Mode::Tag
                    };
                }
            }
        }
    }

    /// True between packets (no tag data pending).
    pub fn at_tag(&self) -> bool {
        self.mode == Mode::Tag
    }
}

/// Whether a register (a PACKED descriptor, or the register an A+D or
/// REGLIST write names) is a vertex kick: XYZF2, XYZ2, XYZF3, XYZ3.
fn is_vertex(reg: u8) -> bool {
    matches!(reg, 0x04 | 0x05 | 0x0c | 0x0d)
}

/// Replace the X of every vertex in whole GIF packets (`data` starts at a
/// tag) by `f(X)`. X is the low 16 bits of a vertex register in every
/// format (PACKED, A+D, REGLIST): 12.4 fixed point with the window offset
/// in it. Y, Z and every other register stay.
pub fn map_vertex_x(data: &mut [u128], mut f: impl FnMut(u16) -> u16) {
    let mut put = |q: &mut u128, shift: u32| {
        let x = f((*q >> shift) as u16);
        *q = *q & !(0xffff << shift) | (x as u128) << shift;
    };
    let mut at = 0;
    while at < data.len() {
        let tag = data[at];
        at += 1;
        let nloop = (tag & 0x7fff) as usize;
        let nreg = match ((tag >> 60) & 0xf) as usize {
            0 => 16,
            n => n,
        };
        let regs = (tag >> 64) as u64;
        let desc = |k: usize| ((regs >> (4 * (k % nreg))) & 0xf) as u8;
        match (tag >> 58) & 3 {
            // PACKED: one qword per register.
            0 => {
                let n = (nloop * nreg).min(data.len() - at);
                for (k, q) in data[at..at + n].iter_mut().enumerate() {
                    let d = desc(k);
                    if is_vertex(d) || d == 0xe && is_vertex((*q >> 64) as u8) {
                        put(q, 0);
                    }
                }
                at += n;
            }
            // REGLIST: two 64-bit registers per qword.
            1 => {
                let n = (nloop * nreg).min(2 * (data.len() - at));
                for k in (0..n).filter(|&k| is_vertex(desc(k))) {
                    put(&mut data[at + k / 2], 64 * (k as u32 % 2));
                }
                at += n.div_ceil(2);
            }
            // IMAGE.
            _ => at += nloop,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vertex_x_is_mapped_in_every_format() {
        let xyz = |x: u64, y: u64, z: u64| x | y << 16 | z << 32;
        let mut data = vec![
            // REGLIST {PRIM, RGBAQ}, then REGLIST {ST, XYZ2, ST, XYZ2} x 2
            // (a glyph run of two sprites).
            tag(1, 1, 2, 0x10),
            0x56 | 0x1234u128 << 64,
            tag(2, 1, 4, 0x5252),
            0x1111 | (xyz(100, 200, 7) as u128) << 64,
            0x2222 | (xyz(132, 232, 7) as u128) << 64,
            0x3333 | (xyz(140, 200, 7) as u128) << 64,
            0x4444 | (xyz(172, 232, 7) as u128) << 64,
            // PACKED {RGBAQ, XYZ2} x 2, then A+D {XYZ2, ALPHA_1}.
            tag(2, 0, 2, 0x51),
            0x80,
            0x300 | 0x400u128 << 32 | 0x9u128 << 64,
            0x80,
            0x340 | 0x440u128 << 32 | 0x9u128 << 64,
            tag(2, 0, 1, 0xe),
            (0x05u128 << 64) | xyz(0x500, 0x600, 0x70) as u128,
            (0x42u128 << 64) | 0x44,
            // IMAGE data that looks like vertices stays.
            tag(1, 2, 0, 0),
            0x05u128 << 64 | 0x777,
        ];
        let before = data.clone();
        map_vertex_x(&mut data, |x| x + 16);
        let mut want = before.clone();
        for (i, shift) in [(3, 64), (4, 64), (5, 64), (6, 64), (9, 0), (11, 0), (13, 0)] {
            want[i] += 16u128 << shift;
        }
        assert_eq!(data, want);
        // The identity map changes nothing, short data does not panic.
        map_vertex_x(&mut data, |x| x);
        assert_eq!(data, want);
        map_vertex_x(&mut data[..4], |x| x);
        map_vertex_x(&mut [tag(4, 1, 2, 0x55)], |x| x);
    }

    fn tag(nloop: u32, flg: u32, nreg: u32, regs: u64) -> u128 {
        nloop as u128
            | (1u128 << 15)
            | (flg as u128) << 58
            | (nreg as u128) << 60
            | (regs as u128) << 64
    }

    #[test]
    fn packed_ad_across_blocks_and_skips_reglist() {
        let mut g = GifReader::default();
        let mut seen = Vec::new();
        // REGLIST 3 x 1 reg = 2 qwords to skip, then A+D x2 split over two feeds.
        g.feed(
            &[tag(3, 1, 1, 0x5), 0x47 << 64 | 0xdead, 0x1234],
            &mut |r, v| seen.push((r, v)),
        );
        g.feed(
            &[tag(2, 0, 1, 0xe), (0x47u128 << 64) | 0x5_0001],
            &mut |r, v| seen.push((r, v)),
        );
        assert!(!g.at_tag());
        g.feed(&[(0x06u128 << 64) | 0x99], &mut |r, v| seen.push((r, v)));
        assert!(g.at_tag());
        assert_eq!(seen, vec![(0x47, 0x5_0001), (0x06, 0x99)]);
    }

    #[test]
    fn packed_mixed_registers_only_reports_ad() {
        let mut g = GifReader::default();
        let mut seen = Vec::new();
        // NLOOP 2, NREG 2: {PRIM, A+D}.
        g.feed(
            &[
                tag(2, 0, 2, 0xe0),
                1,
                (0x42u128 << 64) | 0x44,
                2,
                (0x43u128 << 64) | 0x48,
            ],
            &mut |r, v| seen.push((r, v)),
        );
        assert_eq!(seen, vec![(0x42, 0x44), (0x43, 0x48)]);
        // IMAGE: NLOOP qwords of data.
        g.feed(&[tag(2, 2, 0, 0), 5, 6], &mut |r, v| seen.push((r, v)));
        assert!(g.at_tag());
        assert_eq!(seen.len(), 2);
    }
}
