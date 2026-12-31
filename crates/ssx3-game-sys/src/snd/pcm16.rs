//! The PCM16 voice decoders (`SND_DecPcm16_*`: a one-shot sample, a looped sample and a stream)
//! as owned Rust state.
//!
//! The voice objects the start functions filled in the old guest heap (decode callback at `+0`,
//! the fields from `+0x1c`) are [`Pcm16Mem`], [`Pcm16Loop`] and [`Pcm16Stream`]; the output goes
//! to the caller's [`Buf`]. The samples are EE bank images (guest memory) and stream blocks (in a
//! stream file's ring, which the typed state may own), read through [`Input`] ([`Source`] in the
//! game); stream blocks still come from `SNDSTRM_PopBlock` and go back with
//! `SNDSTRM_ReleaseBytes`, called as before.

use super::eaxa::{Input, Source, pop_block, release, voice_stream};
use super::graph::{Graph, NodeId};
use super::{Buf, DecoderParams, FpuF32, R, Variant};
use ssx3_ee_rt::Cpu;

/// `void SND_Pcm16ToFloat(int n, short *src, float *dst)` (0x3c9e50, `MIXI_convert16ToFloat`)
/// and `SND_Pcm16ToFloatScalar` (0x3c9da0): `out.len()` int16 samples from the address `src` (a
/// bank sample or a stream block, through `input`) to floats (`cvt.s.w` of a halfword: exact).
///
/// The old pair picked a scalar loop or VU0 blocks of sixteen by the alignment of `src` and the
/// guest output buffer; every path gives the same values. Not reproduced: the vector path's
/// quirks for counts no decoder passes (with an aligned buffer, `n == 0` converted one block of
/// sixteen and `n >= 0x8000` not a multiple of 16 dropped the samples past `n & 0x7ff0`), and the
/// vector registers the old body left behind.
pub fn pcm16_to_float<I: Input + ?Sized>(input: &mut I, src: u32, out: &mut Buf) {
    for (i, o) in out.iter_mut().enumerate() {
        let v = input.half(src.wrapping_add(2 * i as u32)) as i16 as i32;
        *o = FpuF32::from_i32(v);
    }
}

/// The one-shot PCM16 voice decoder (`DecPcm16`): the samples (a guest address), the frame
/// position, the frame count and the 16-bit flag.
#[derive(Clone, Copy, Debug)]
pub struct Pcm16Mem {
    pub samples: u32,
    pub pos: u32,
    pub total: u32,
    pub bits16: u32,
}

impl Pcm16Mem {
    /// `void SND_DecPcm16_InitMem(DecPcm16 *d, Cfg *cfg)` (0x3c9ac8, `SFILTER_unpackfinit`):
    /// frame 0 of the cfg's samples (`+0`) with its frame count (`+0xc`) and 16-bit flag
    /// (`+0x18`). No free callback.
    pub fn new(p: &DecoderParams) -> Pcm16Mem {
        Pcm16Mem {
            samples: p.w00,
            pos: 0,
            total: p.w0c,
            bits16: p.out16,
        }
    }

    /// `int SND_DecPcm16_DecodeMem(DecPcm16 *d, int n, int, float *buf)` (0x3c9a00,
    /// `SFILTER_unpackf`): convert `n` frames from the current position to floats in `out` (only
    /// when the 16-bit flag is set), clearing the frames past the frame count. Returns 1, or -1
    /// when the position is already at the end.
    ///
    /// The clear is the binary's `memset(buf + first, 0, 4 * rest)`: `rest` samples. (The old
    /// Rust body cleared `4 * rest` words, four times as many.)
    pub fn decode<I: Input + ?Sized>(&mut self, input: &mut I, n: u32, out: &mut Buf) -> i32 {
        let pos = self.pos;
        if pos >= self.total {
            return -1;
        }
        let next = pos.wrapping_add(n);
        self.pos = next;
        let from = self.samples.wrapping_add(pos << 1);
        if next < self.total {
            if self.bits16 != 0 {
                pcm16_to_float(input, from, &mut out[..n as usize]);
            }
            return 1;
        }
        let first = self.total.wrapping_sub(pos) as usize;
        if self.bits16 != 0 {
            pcm16_to_float(input, from, &mut out[..first]);
        }
        out[first..n as usize].fill(FpuF32::ZERO);
        1
    }
}

/// The looping PCM16 voice decoder (`DecPcm16Loop`): the samples, the frame position, the
/// loop's first and last frame and the 16-bit flag.
#[derive(Clone, Copy, Debug)]
pub struct Pcm16Loop {
    pub samples: u32,
    pub pos: u32,
    pub start: u32,
    pub end: u32,
    pub bits16: u32,
}

impl Pcm16Loop {
    /// `void SND_DecPcm16_InitLoop(DecPcm16 *d, Cfg *cfg)` (0x3c9bc8, `SFILTER_unpacklfinit`):
    /// frame 0 of the cfg's samples (`+0`), the loop's first and last frame (`+0x10`, `+0x14`)
    /// and the 16-bit flag (`+0x18`).
    pub fn new(p: &DecoderParams) -> Pcm16Loop {
        Pcm16Loop {
            samples: p.w00,
            pos: 0,
            start: p.w10,
            end: p.w14,
            bits16: p.out16,
        }
    }

    /// `int SND_DecPcm16_DecodeLoop(DecPcm16 *d, int n, int, float *buf)` (0x3c9b10,
    /// `SFILTER_unpacklf`): convert `n` frames to floats in `out` (only when the 16-bit flag is
    /// set), in runs up to the loop's last frame and wrapping to its first. Returns 1.
    pub fn decode<I: Input + ?Sized>(&mut self, input: &mut I, n: u32, out: &mut Buf) -> i32 {
        let mut n = n as i32;
        let mut cur = 0usize;
        while n > 0 {
            let mut run = self.end.wrapping_sub(self.pos).wrapping_add(1) as i32;
            if n < run {
                run = n;
            }
            if self.bits16 != 0 {
                let from = self.samples.wrapping_add(self.pos << 1);
                pcm16_to_float(input, from, &mut out[cur..cur + run as usize]);
            }
            self.pos = self.pos.wrapping_add(run as u32);
            cur = cur.wrapping_add(run as usize);
            n = n.wrapping_sub(run);
            if self.end < self.pos {
                self.pos = self.start;
            }
        }
        1
    }
}

/// The packet-fed PCM16 voice decoder (`DecPcm16Stream`): the stream and the sub-voice index of
/// the voice's master channel, the 16-bit flag, the current block (a guest address), its frame
/// count (-1 before the first block, so the first call pops one), the position in it, and the
/// frames handed out and not yet released.
#[derive(Clone, Copy, Debug)]
pub struct Pcm16Stream {
    pub stream: u32,
    pub channel: u8,
    pub bits16: u8,
    pub sample: u32,
    pub total: u32,
    pub current: u32,
    pub handed: u32,
}

impl Pcm16Stream {
    /// `void SND_DecPcm16_InitStream(DecPcm16Stream *d, StreamDesc *desc)` (0x3c9d28,
    /// `SFILTER_unpackpfinit`): the stream of the voice's master channel and its sub-voice index,
    /// the 16-bit flag (the low byte of `+0x18`), no block (frame count -1, position 0, no
    /// samples) and nothing handed out.
    pub fn start(c: &mut Cpu, p: &DecoderParams) -> R<Pcm16Stream> {
        let (stream, channel) = voice_stream(c, p.voice)?;
        Ok(Pcm16Stream {
            stream,
            channel,
            bits16: p.out16 as u8,
            sample: 0,
            total: u32::MAX,
            current: 0,
            handed: 0,
        })
    }

    /// `int SND_DecPcm16_DecodeStream(DecPcm16Stream *d, int n, int, float *buf)` (0x3c9c08,
    /// `SFILTER_unpackpf`): release the frames handed out by the last call to the stream, then
    /// convert `n` frames into `out`: the rest of the current block (only when the 16-bit flag
    /// is set), then block after block popped from the stream (`SNDSTRM_PopBlock`, which also
    /// gives the block's frame count). When the stream is dry the rest of the output is cleared
    /// (only if something was handed out since the last release; `n` samples, the binary's
    /// `memset(buf, 0, 4 * n)`, where the old Rust body cleared `4 * n` words). Returns the frames
    /// handed out.
    pub fn decode(&mut self, c: &mut Cpu, n: u32, out: &mut Buf) -> R<i32> {
        if self.handed != 0 {
            release(c, self.stream, self.channel, self.handed)?;
            self.handed = 0;
        }
        let mut n = n as i32;
        let mut cur = 0usize;
        if n > 0 {
            loop {
                if (self.current as i32) >= (self.total as i32) {
                    let (block, frames) = pop_block(c, self.stream, self.channel, 0)?;
                    self.sample = block;
                    if block == 0 {
                        if self.handed != 0 {
                            out[cur..cur + n as usize].fill(FpuF32::ZERO);
                        }
                        break;
                    }
                    self.current = 0;
                    self.total = frames;
                }
                let mut run = self.total.wrapping_sub(self.current) as i32;
                if n < run {
                    run = n;
                }
                if self.bits16 != 0 {
                    let from = self.sample.wrapping_add(self.current << 1);
                    pcm16_to_float(&mut Source::new(c), from, &mut out[cur..cur + run as usize]);
                }
                self.current = self.current.wrapping_add(run as u32);
                self.handed = self.handed.wrapping_add(run as u32);
                cur = cur.wrapping_add(run as usize);
                n = n.wrapping_sub(run);
                if n <= 0 {
                    break;
                }
            }
        }
        Ok(self.handed as i32)
    }
}

/// A voice's PCM16 decoder: the format's three decoders (none of them has a free function).
#[derive(Clone, Copy, Debug)]
pub enum Pcm16Voice {
    Mem(Pcm16Mem),
    Loop(Pcm16Loop),
    Stream(Pcm16Stream),
}

impl Pcm16Voice {
    /// The format's start function (`SND_DecPcm16_InitMem`, `_InitLoop`, `_InitStream`).
    pub fn start(c: &mut Cpu, kind: Variant, p: &DecoderParams) -> R<Pcm16Voice> {
        Ok(match kind {
            Variant::Mem => Pcm16Voice::Mem(Pcm16Mem::new(p)),
            Variant::Loop => Pcm16Voice::Loop(Pcm16Loop::new(p)),
            Variant::Stream => Pcm16Voice::Stream(Pcm16Stream::start(c, p)?),
        })
    }

    /// The decoder's get-frame function: `n` frames into `b` (the C++ fourth argument). A
    /// decoder is the head of its chain: it has no upstream and ignores `a`.
    pub fn process(
        &mut self,
        c: &mut Cpu,
        _g: &mut Graph,
        _inputs: [Option<NodeId>; 2],
        n: u32,
        _a: &mut Buf,
        b: &mut Buf,
    ) -> R<i32> {
        match self {
            Pcm16Voice::Mem(d) => Ok(d.decode(&mut Source::new(c), n, b)),
            Pcm16Voice::Loop(d) => Ok(d.decode(&mut Source::new(c), n, b)),
            Pcm16Voice::Stream(d) => d.decode(c, n, b),
        }
    }

    /// The get-position function the start function left in the parameter block's result slot:
    /// the one-shot (0x3c99f8) and looping (0x3c9b08) getters return the position (`+0x20`); the
    /// stream decoder leaves none, which `SND_EeVoiceGetPosition` answers with -1.
    pub fn position(&self, _c: &mut Cpu) -> R<u32> {
        Ok(match self {
            Pcm16Voice::Mem(d) => d.pos,
            Pcm16Voice::Loop(d) => d.pos,
            Pcm16Voice::Stream(_) => u32::MAX,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Little-endian halfwords at `base`.
    struct Halves {
        base: u32,
        samples: Vec<i16>,
    }

    impl Input for Halves {
        fn byte(&mut self, at: u32) -> u8 {
            let s = self.samples[((at - self.base) / 2) as usize].to_le_bytes();
            s[((at - self.base) & 1) as usize]
        }
        fn half(&mut self, at: u32) -> u16 {
            self.samples[(((at & !1) - self.base) / 2) as usize] as u16
        }
    }

    const BASE: u32 = 0x0020_0000;

    fn f(v: i32) -> FpuF32 {
        FpuF32::from_i32(v)
    }

    fn halves(n: i16) -> Halves {
        Halves {
            base: BASE,
            samples: (0..n).map(|i| i * 100 - 300).collect(),
        }
    }

    #[test]
    fn conversion_is_exact() {
        let mut src = Halves {
            base: BASE,
            samples: vec![i16::MIN, -1, 0, 1, i16::MAX],
        };
        let mut out = [FpuF32::ONE; 5];
        pcm16_to_float(&mut src, BASE, &mut out);
        let want = [-32768.0f32, -1.0, 0.0, 1.0, 32767.0];
        for (o, w) in out.iter().zip(want) {
            assert_eq!(o.to_f32(), w);
        }
    }

    #[test]
    fn mem_decoder_clears_past_the_end() {
        let mut src = halves(10);
        let p = DecoderParams {
            w00: BASE,
            w0c: 10,
            out16: 1,
            ..DecoderParams::default()
        };
        let mut m = Pcm16Mem::new(&p);
        let mut out = [FpuF32::ONE; 12];
        assert_eq!(m.decode(&mut src, 8, &mut out), 1);
        assert_eq!(out[7], f(400));
        assert_eq!(m.pos, 8);
        assert_eq!(m.decode(&mut src, 6, &mut out), 1);
        assert_eq!(&out[..2], &[f(500), f(600)]);
        assert!(out[2..6].iter().all(|s| *s == FpuF32::ZERO));
        assert_eq!(out[6], f(300), "past n untouched");
        assert_eq!(m.pos, 14);
        assert_eq!(m.decode(&mut src, 6, &mut out), -1);
    }

    #[test]
    fn mem_decoder_without_16_bit_flag_leaves_the_buffer() {
        let mut src = halves(4);
        let p = DecoderParams {
            w00: BASE,
            w0c: 4,
            out16: 0,
            ..DecoderParams::default()
        };
        let mut m = Pcm16Mem::new(&p);
        let mut out = [FpuF32::ONE; 6];
        assert_eq!(m.decode(&mut src, 6, &mut out), 1);
        assert!(out[..4].iter().all(|s| *s == FpuF32::ONE));
        assert!(out[4..].iter().all(|s| *s == FpuF32::ZERO));
    }

    #[test]
    fn loop_decoder_wraps() {
        let mut src = halves(8);
        let p = DecoderParams {
            w00: BASE,
            w10: 4,
            w14: 6,
            out16: 1,
            ..DecoderParams::default()
        };
        let mut l = Pcm16Loop::new(&p);
        let mut out = [FpuF32::ZERO; 12];
        assert_eq!(l.decode(&mut src, 12, &mut out), 1);
        let frames = [0, 1, 2, 3, 4, 5, 6, 4, 5, 6, 4, 5];
        for (o, i) in out.iter().zip(frames) {
            assert_eq!(*o, f(i * 100 - 300));
        }
        assert_eq!(l.pos, 6);
    }

    #[test]
    fn samples_in_an_owned_ring_are_read_from_the_ring() {
        use crate::ea_stream::ring;
        use crate::ea_stream::state::{StreamFile, files};
        let mut c = Cpu::detached();
        let file = StreamFile::new(BASE, 0x4000, 4, 1, 1);
        let start = file.actual_buffer_start;
        files(&mut c).insert(file);
        ring::own(&mut c, BASE);
        // 300 samples (more than one window) at an odd address: read from `src & !1`.
        let at = start + 0x41;
        let samples: Vec<i16> = (0..300).map(|i| (i * 211 - 30000) as i16).collect();
        let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        ring::write_bytes(&mut c, at - 1, &bytes);
        let mut out = vec![FpuF32::ZERO; 300];
        pcm16_to_float(&mut Source::new(&mut c), at, &mut out);
        for (i, (o, s)) in out.iter().zip(&samples).enumerate() {
            assert_eq!(*o, f(*s as i32), "sample {i}");
        }
        assert_eq!(c.bus.read16(at - 1), 0, "the guest bytes are not read");
    }
}
