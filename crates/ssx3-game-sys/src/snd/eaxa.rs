//! The EA-XA ADPCM decoder (`CEAXABLKDecf`, `SND_Eaxa*`) and its three voice decoders
//! (`SND_DecEaxa_*`: a one-shot sample, a looped sample and a stream) as owned Rust state.
//!
//! The 0xa8-byte `CEAXABLKDecf` the old bodies allocated with `SND_EaxaAlloc` (`CODANew`) and
//! freed with `SND_EaxaFree` (`CODADelete`) is an [`Eaxa`] value inside its voice; the voice
//! objects the start functions filled (decode and free callbacks at `+0`/`+4`, the fields from
//! `+0x1c`) are [`EaxaMem`], [`EaxaLoop`] and [`EaxaStream`], their free functions are `Drop`.
//! The decoders' output goes to the caller's [`Buf`] instead of a guest float buffer, and the
//! partial block waits in [`Eaxa`]'s own 28 samples.
//!
//! The input bytes are EE bank images (guest memory) and stream blocks (in a stream file's ring,
//! which the typed state may own: `crate::ea_stream::ring`): they are read through [`Input`]
//! ([`Source`] in the game, which reads an owned ring's bytes from the ring and every other byte
//! from guest memory). Stream blocks still come from `SNDSTRM_PopBlock` and go back with
//! `SNDSTRM_ReleaseBytes`, called as before.
//!
//! Float arithmetic is the PS2 FPU's (`FpuF32`), operation for operation as the old bodies did it.

use super::graph::{Graph, NodeId};
use super::{Buf, DecoderParams, FpuF32, R, Variant};
use crate::ea_stream::{ring, state::StreamFiles};
use ssx3_ee_rt::Cpu;

/// Where a decoder's input bytes come from: guest memory and the owned stream rings in the game
/// ([`Source`]), a byte vector in the unit tests.
pub trait Input {
    /// The byte at `at`.
    fn byte(&mut self, at: u32) -> u8;
    /// The little-endian halfword at `at & !1`.
    fn half(&mut self, at: u32) -> u16;
}

/// The most bytes a [`Source`] copies out of an owned ring at once.
const WINDOW: usize = 256;

/// A decoder's input bytes in the game: guest memory, except inside a stream file's ring the
/// typed state owns (`crate::ea_stream::ring::own`), whose bytes are the ring's. The stream
/// decoders' blocks (`SNDSTRM_PopBlock`) lie in those rings; the one-shot and looped decoders
/// read bank samples, which are guest memory.
///
/// The rings are looked up once per span, not per byte: a run of guest bytes up to the next
/// owned ring is read through the bus as before (`read8`/`read16`, the same accesses), and in an
/// owned ring up to `WINDOW` (256) bytes (never past the ring's end) are copied at once
/// (`ring::read_bytes`) and served from the copy. A `Source` lives for one decoder call, while
/// nothing writes the input (the ring moves and fills between the calls: `SNDSTRM_ReleaseBytes`,
/// the disc reads), so the copy is never stale.
pub struct Source<'a> {
    /// The machine, for the guest bytes (and the game image tables the UTK decoder reads).
    pub c: &'a mut Cpu,
    /// The span the last lookup found, `start .. end`: owned ring bytes copied to `buf` (`ring`)
    /// or guest bytes up to the next owned ring.
    start: u32,
    end: u64,
    ring: bool,
    buf: [u8; WINDOW],
}

impl<'a> Source<'a> {
    /// The input bytes of one decoder call on `c`.
    pub fn new(c: &'a mut Cpu) -> Self {
        Source {
            c,
            start: 0,
            end: 0,
            ring: false,
            buf: [0; WINDOW],
        }
    }

    /// Whether the `n` bytes at `at` lie in the current span.
    #[inline]
    fn hit(&self, at: u32, n: u64) -> bool {
        at >= self.start && at as u64 + n <= self.end
    }

    /// Make the span holding `at` the current one.
    fn lookup(&mut self, at: u32) {
        // The ring index itself, not `ea_stream::state::files`: that adopts the stream state on
        // its first use, which a decoder never does (no ring is owned before the adoption).
        let s = self.c.state::<StreamFiles>();
        let below = s.rings.range(..=at).next_back().map(|(_, &(end, _))| end);
        let above = s.rings.range(at..).next().map(|(&start, _)| start);
        match below {
            Some(end) if at < end => {
                let n = (end - at).min(WINDOW as u32);
                ring::read_bytes(self.c, at, &mut self.buf[..n as usize]);
                self.start = at;
                self.end = at as u64 + n as u64;
                self.ring = true;
            }
            _ => {
                self.start = below.unwrap_or(0);
                self.end = above.map_or(1 << 32, u64::from);
                self.ring = false;
            }
        }
    }
}

impl Input for Source<'_> {
    #[inline]
    fn byte(&mut self, at: u32) -> u8 {
        if !self.hit(at, 1) {
            self.lookup(at);
        }
        if self.ring {
            self.buf[(at - self.start) as usize]
        } else {
            self.c.bus.read8(at)
        }
    }

    #[inline]
    fn half(&mut self, at: u32) -> u16 {
        let at = at & !1;
        if !self.hit(at, 2) {
            self.lookup(at);
            if !self.hit(at, 2) {
                // Across an owned ring's edge: each byte from its own side.
                let lo = self.byte(at);
                let hi = self.byte(at.wrapping_add(1));
                return u16::from_le_bytes([lo, hi]);
            }
        }
        if self.ring {
            let o = (at - self.start) as usize;
            u16::from_le_bytes([self.buf[o], self.buf[o + 1]])
        } else {
            self.c.bus.read16(at)
        }
    }
}

/// Samples per block.
const BLOCK: i32 = 28;
/// The raw-block header byte.
const RAW_HEADER: u8 = 0xee;

/// The EA-XA predictor coefficients as the game image holds them (0x44e8a0): `c0[p]` is word
/// `p`, `c1[p]` word `p + 4`. The four real pairs are words 0..8; a malformed header's predictor
/// 4..15 reads on into the tables behind it (the UTK bit masks at 0x44e8c0 and the first words of
/// the reflection-coefficient table at 0x44e8e8), as the old body did.
const XA_TABLE: [u32; 20] = [
    0x0000_0000,
    0x3f70_0000,
    0x3fe6_0000,
    0x3fc4_0000,
    0x0000_0000,
    0x0000_0000,
    0xbf50_0000,
    0xbf5c_0000,
    0x0000_0000,
    0x0000_0001,
    0x0000_0003,
    0x0000_0007,
    0x0000_000f,
    0x0000_001f,
    0x0000_003f,
    0x0000_007f,
    0x0000_00ff,
    0x0000_0000,
    0x0000_0000,
    0xbf7f_2cb6,
];

/// `div n, d` (signed, quotient only), with the hardware's answers for a zero divisor.
fn idiv(n: i32, d: i32) -> i32 {
    if d == 0 {
        if n < 0 { 1 } else { -1 }
    } else if n == i32::MIN && d == -1 {
        i32::MIN
    } else {
        n / d
    }
}

/// The `decodexac` state (`CEAXABLKDecf::xap`, `+0x94..`): samples left to decode in this call,
/// the two history samples and the input read pointer (a guest address). The old output pointer
/// (`+0xa4`) is the position in the output slice of each call.
#[derive(Clone, Copy, Debug, Default)]
struct Xap {
    count: i32,
    hist1: FpuF32,
    hist2: FpuF32,
    input: u32,
}

impl Xap {
    /// `void SND_EaxaDecodeBlocks(EaxaState *st)` (0x3cca08, `decodexac`): decode 28-sample
    /// blocks of 15 bytes (a header byte `predictor << 4 | shift` and 14 bytes of two nibbles,
    /// high first) into `out` while the count is positive, 28 off the count per block.
    ///
    /// `y = (nibble << 28 >> (shift + 16)) + h1 * c0[p] + h2 * c1[p]` (the nibble plus 0, then
    /// the two products, each rounded). A 0xee header is a raw block
    /// ([`Xap::decode_raw_block`]).
    fn decode_blocks<I: Input + ?Sized>(&mut self, src: &mut I, out: &mut Buf) {
        let zero = FpuF32::ZERO;
        let mut o = 0usize;
        while self.count > 0 {
            let header = src.byte(self.input);
            self.count = self.count.wrapping_sub(BLOCK);
            if header == RAW_HEADER {
                o += self.decode_raw_block(src, &mut out[o..]);
                continue;
            }
            let predictor = (header >> 4) as usize;
            let shift = (header & 0xf) as u32;
            let c0 = FpuF32(XA_TABLE[predictor]);
            let c1 = FpuF32(XA_TABLE[predictor + 4]);
            let hi_shift = 12u32.wrapping_sub(shift) & 31;
            let lo_shift = shift.wrapping_add(16) & 31;
            let (mut h1, mut h2) = (self.hist1, self.hist2);
            for p in 0..14u32 {
                let b = src.byte(self.input.wrapping_add(1 + p)) as i8 as i32;
                let hi = (((b >> 4) as u32) << hi_shift) as i32;
                let lo = (((b as u32) << 28) as i32) >> lo_shift;
                let acc = FpuF32::madd(FpuF32::from_i32(hi) + zero, h1, c0);
                h2 = FpuF32::madd(acc, h2, c1);
                out[o + 2 * p as usize] = h2;
                let acc = FpuF32::madd(FpuF32::from_i32(lo) + zero, h2, c0);
                h1 = FpuF32::madd(acc, h1, c1);
                out[o + 2 * p as usize + 1] = h1;
            }
            self.hist1 = h1;
            self.hist2 = h2;
            self.input = self.input.wrapping_add(15);
            o += BLOCK as usize;
        }
    }

    /// `void SND_EaxaDecodeRawBlock(EaxaState *st)` (0x3cc938, `process_raw_block`): a block
    /// whose header byte is 0xee holds uncompressed samples, 30 big-endian halfwords after the
    /// header: the first two become the history (`sample1`, `sample2`), the other 28 go to `out`
    /// as floats; the input moves past them. Another header leaves the state alone. Returns the
    /// samples written (28 or 0).
    fn decode_raw_block<I: Input + ?Sized>(&mut self, src: &mut I, out: &mut Buf) -> usize {
        let at = self.input;
        if src.byte(at) != RAW_HEADER {
            return 0;
        }
        fn sample<I: Input + ?Sized>(src: &mut I, at: u32) -> FpuF32 {
            let high = src.byte(at);
            let low = src.byte(at.wrapping_add(1));
            FpuF32::from_i32(i16::from_be_bytes([high, low]) as i32)
        }
        self.hist1 = sample(src, at.wrapping_add(1));
        self.hist2 = sample(src, at.wrapping_add(3));
        let mut from = at.wrapping_add(5);
        for o in out[..BLOCK as usize].iter_mut() {
            *o = sample(src, from);
            from = from.wrapping_add(2);
        }
        self.input = from;
        BLOCK as usize
    }
}

/// The EA-XA decoder (`CEAXABLKDecf`, 0xa8 bytes in the old guest heap): decoded samples still
/// waiting in the block buffer, samples left in the input, the block buffer and its read index,
/// and the `decodexac` state. The input size the old `SND_EaxaSetInput` stored (`+0xc`) was
/// never read and is gone.
#[derive(Clone, Debug, Default)]
pub struct Eaxa {
    /// `+0x4`: samples of the last partial block not yet delivered.
    pub pending: i32,
    /// `+0x8`: samples left in the input.
    pub remaining: i32,
    /// `+0x10`: the next pending sample in `buf`.
    read: usize,
    /// `+0x24`: one decoded block.
    buf: [FpuF32; BLOCK as usize],
    xap: Xap,
}

impl Eaxa {
    /// `Eaxa *SND_EaxaReset(Eaxa *self)` (0x3ccf40, on a `SND_EaxaAlloc(0xa8)` block): no
    /// input, no samples left or pending, both predictor histories cleared.
    pub fn new() -> Eaxa {
        Eaxa::default()
    }

    /// `int SND_EaxaSetInput(Eaxa *self, u8 *data, int size, int count)` (0x3ccf60): attach
    /// `count` samples of blocks at the guest address `data` to an idle decoder; -1 for no data
    /// or while it still has samples left, 0 otherwise. (The size argument, always `4 * count`,
    /// was stored and never read.)
    pub fn set_input(&mut self, data: u32, count: u32) -> i32 {
        if data == 0 || self.remaining != 0 {
            return -1;
        }
        self.xap.input = data;
        self.remaining = count as i32;
        0
    }

    /// `EaxaHistory SND_EaxaGetHistory(Eaxa *self)` (0x3cd138): the two predictor history
    /// samples (`sample1`, `sample2`).
    pub fn history(&self) -> (FpuF32, FpuF32) {
        (self.xap.hist1, self.xap.hist2)
    }

    /// `void SND_EaxaSetHistory(Eaxa *self, float h[2])` (0x3cd190): the predictor history.
    pub fn set_history(&mut self, h1: FpuF32, h2: FpuF32) {
        self.xap.hist1 = h1;
        self.xap.hist2 = h2;
    }

    /// `int SND_EaxaDecode(Eaxa *s, float **pout, int n)` (0x3ccf90, `CEAXABLKDecf_Decode`):
    /// decode up to `n` samples to `out` (from its start); returns how many were written.
    ///
    /// First the samples left over from the last partial block are copied out, then whole
    /// 28-sample blocks are decoded straight to the output, and a remainder is decoded as one
    /// block into the decoder's own buffer, its first samples copied and the rest left pending.
    /// The remaining count goes down by every sample delivered; when it runs out nothing stays
    /// pending.
    pub fn decode<I: Input + ?Sized>(&mut self, src: &mut I, out: &mut Buf, n: i32) -> i32 {
        if self.remaining == 0 {
            return 0;
        }
        let mut m = n.min(self.remaining);
        let mut o = 0usize;
        let mut delivered: i32 = 0;
        if self.pending != 0 {
            let k = m.min(self.pending);
            for _ in 0..k.max(0) {
                out[o] = self.buf[self.read];
                o += 1;
                self.read += 1;
            }
            delivered = k;
            self.remaining = self.remaining.wrapping_sub(k);
            self.pending = self.pending.wrapping_sub(k);
            m = m.wrapping_sub(k);
        }
        // Whole blocks, then the remainder.
        let blocks = idiv(m, BLOCK).wrapping_mul(BLOCK);
        let rest = m.wrapping_sub(blocks);
        self.xap.count = blocks;
        if blocks > 0 {
            delivered = delivered.wrapping_add(blocks);
            self.xap.decode_blocks(src, &mut out[o..]);
            o += blocks as usize;
            self.remaining = self.remaining.wrapping_sub(blocks);
        }
        if rest > 0 {
            self.xap.count = rest;
            self.xap.decode_blocks(src, &mut self.buf);
            // One block went to the buffer; the count is now `rest - 28`.
            let decoded = self.xap.count;
            self.remaining = self.remaining.wrapping_sub(rest);
            self.read = BLOCK.wrapping_add(decoded) as usize;
            self.pending = decoded.wrapping_neg();
            delivered = delivered.wrapping_add(rest);
            let rest = rest as usize;
            out[o..o + rest].copy_from_slice(&self.buf[..rest]);
        }
        if self.remaining <= 0 {
            self.pending = 0;
        }
        delivered
    }
}

/// The stream and sub-voice index of a voice's master channel, as the stream decoders' start
/// functions look them up (`SND_EeVoiceGetMasterChannel`, `SNDSTRM_FindByChannel`,
/// `SND_EeVoiceGetSubIndex`, in this order). These read the channel table only, not the mixer.
pub(super) fn voice_stream(c: &mut Cpu, voice: u32) -> R<(u32, u8)> {
    let master = crate::snd_ee::call_voice_get_master_channel(c, voice)?;
    let stream = super::stream::packets::find_by_channel(c, master)?;
    let sub = crate::snd_ee::call_voice_get_sub_index(c, voice)?;
    Ok((stream, sub as u8))
}

/// `SNDSTRM_PopBlock(stream, channel, &len, &flag)`: the block (a guest address, 0 for none) and
/// the length, which stays `len` when there is no block.
pub(super) fn pop_block(c: &mut Cpu, stream: u32, channel: u8, len: u32) -> R<(u32, u32)> {
    Ok(
        match super::stream::packets::pop_block(c, stream, channel as u32) {
            Some(b) => (b.samples, b.frames as u32),
            None => (0, len),
        },
    )
}

/// `SNDSTRM_ReleaseBytes(stream, channel, n)`.
pub(super) fn release(c: &mut Cpu, stream: u32, channel: u8, n: u32) -> R<()> {
    super::stream::packets::release_bytes(c, stream, channel as u32, n);
    Ok(())
}

/// The one-shot EA-XA voice decoder (`DecEaxaMem`): the decoder, the sample (a guest address),
/// its frame count and the position.
#[derive(Clone, Debug)]
pub struct EaxaMem {
    pub decoder: Eaxa,
    pub samples: u32,
    pub total: i32,
    pub pos: i32,
}

impl EaxaMem {
    /// `int SND_DecEaxa_InitMem(DecEaxaMem *d, Cfg *cfg)` (0x3ca028, `SFILTER_unpackxafinit`):
    /// the cfg's samples (`+0`) and frame count (`+0xc`), position 0, a fresh decoder fed the
    /// samples. (The `SND_EaxaSetInput` result it returned went nowhere.)
    pub fn new(p: &DecoderParams) -> EaxaMem {
        let mut decoder = Eaxa::new();
        decoder.set_input(p.w00, p.w0c);
        EaxaMem {
            decoder,
            samples: p.w00,
            total: p.w0c as i32,
            pos: 0,
        }
    }

    /// `int SND_DecEaxa_DecodeMem(DecEaxaMem *d, int n, int, float *buf)` (0x3c9f58,
    /// `SFILTER_unpackxaf`): decode up to `n` samples into `out`, count them in the position and
    /// clear what the decoder did not fill. Returns `n` after a short decode (the cleared
    /// remainder counts as delivered), the decoded count otherwise, or -1 when the position is
    /// already at the end.
    pub fn decode<I: Input + ?Sized>(&mut self, src: &mut I, n: u32, out: &mut Buf) -> i32 {
        if self.pos >= self.total {
            return -1;
        }
        let n = n as i32;
        let got = self.decoder.decode(src, out, n);
        self.pos = self.pos.wrapping_add(got);
        if got < n {
            out[got as usize..n as usize].fill(FpuF32::ZERO);
            return n;
        }
        got
    }
}

/// The looping EA-XA voice decoder (`DecEaxaLoop`): the decoder, the position, the loop's first
/// and last sample, the loop data (version 3 and up) and the codec version; below version 3 the
/// whole sample, whether its lead-in was fed and whether the loop start was met, and the history
/// saved at the loop start. (The old object's copies of the loop range at `+0x44`/`+0x48` are the
/// loop range itself; its frame count at `+0x38` was never read.)
#[derive(Clone, Debug)]
pub struct EaxaLoop {
    pub decoder: Eaxa,
    pub pos: u32,
    pub loop_start: u32,
    pub loop_end: u32,
    pub data: u32,
    pub version: u32,
    pub sample: u32,
    pub fed: bool,
    pub start_met: bool,
    pub saved: (FpuF32, FpuF32),
}

impl EaxaLoop {
    /// `void SND_DecEaxa_InitLoop(DecEaxa *self, DecEaxaCfg *cfg)` (0x3ca388,
    /// `SFILTER_unpackxaplfinit`): the loop data (`+4`), the version (`+0x24`), the loop range
    /// (`+0x10`, `+0x14`), a fresh decoder. Version 3 and up feed it the loop start's worth of
    /// samples of the input (`+0`); older codecs keep the input as the sample for the decode
    /// loop's priming.
    pub fn new(p: &DecoderParams) -> EaxaLoop {
        let mut l = EaxaLoop {
            decoder: Eaxa::new(),
            pos: 0,
            loop_start: p.w10,
            loop_end: p.w14,
            data: p.w04,
            version: p.version,
            sample: 0,
            fed: false,
            start_met: false,
            saved: (FpuF32::ZERO, FpuF32::ZERO),
        };
        if (l.version as i32) >= 3 {
            l.decoder.set_input(p.w00, l.loop_start);
        } else {
            l.sample = p.w00;
        }
        l
    }

    /// `int SND_DecEaxa_DecodeLoop(DecEaxaLoop *d, int n, int, float *buf)` (0x3ca0b8,
    /// `SFILTER_unpackxalf`): decode `n` samples into `out`, refeeding the loop whenever the
    /// decoder runs dry. From codec version 3 the loop data is refed from the loop start to its
    /// end. Older codecs work in 28-sample blocks of 15 bytes: the first call feeds the sample up
    /// to the block before the loop start; when the decoder runs dry the position goes back to
    /// that block and the blocks up to the loop end are fed again, the first time saving the
    /// decoder's history and decoding on, later restoring it and decoding the blocks' lead-in
    /// into scratch. Returns the samples decoded.
    pub fn decode<I: Input + ?Sized>(&mut self, src: &mut I, n: u32, out: &mut Buf) -> i32 {
        let mut n = n as i32;
        let mut cur = 0usize;
        let mut used: i32 = 0;
        if (self.version as i32) < 3 {
            if !self.fed {
                let k = idiv(self.loop_start as i32, BLOCK).wrapping_mul(BLOCK);
                self.decoder.set_input(self.sample, k as u32);
                self.fed = true;
            }
            while n != 0 {
                let got = self.decoder.decode(src, &mut out[cur..], n);
                cur = cur.wrapping_add(got as usize);
                self.pos = self.pos.wrapping_add(got as u32);
                used = used.wrapping_add(got);
                let dry = got < n;
                n = n.wrapping_sub(got);
                if !dry {
                    continue;
                }
                let start = self.loop_start as i32;
                let end = self.loop_end;
                let lead = start.wrapping_rem(BLOCK);
                let block_start = start.wrapping_sub(lead);
                self.pos = block_start as u32;
                let blocks = idiv(block_start, BLOCK);
                let count = end.wrapping_sub(block_start as u32).wrapping_add(1);
                let from = self.sample.wrapping_add(blocks.wrapping_mul(15) as u32);
                self.decoder.set_input(from, count);
                if self.start_met {
                    self.decoder.set_history(self.saved.0, self.saved.1);
                    let mut scratch = [FpuF32::ZERO; BLOCK as usize];
                    let got = self.decoder.decode(src, &mut scratch, lead);
                    self.pos = self.pos.wrapping_add(got as u32);
                } else {
                    self.saved = self.decoder.history();
                    let got = self.decoder.decode(src, &mut out[cur..], n);
                    cur = cur.wrapping_add(got as usize);
                    self.pos = self.pos.wrapping_add(got as u32);
                    n = n.wrapping_sub(got);
                    self.start_met = true;
                    used = used.wrapping_add(got);
                }
            }
        } else if n > 0 {
            loop {
                let got = self.decoder.decode(src, &mut out[cur..], n);
                cur = cur.wrapping_add(got as usize);
                self.pos = self.pos.wrapping_add(got as u32);
                n = n.wrapping_sub(got);
                used = used.wrapping_add(got);
                // Against the request left after this decode, as the old body compared.
                if got < n {
                    let count = self.loop_end.wrapping_sub(self.loop_start).wrapping_add(1);
                    self.pos = self.loop_start;
                    self.decoder.set_input(self.data, count);
                }
                if n <= 0 {
                    break;
                }
            }
        }
        used
    }
}

/// The packet-fed EA-XA voice decoder (`DecEaxaStream`): the decoder, the stream and the
/// sub-voice index of the voice's master channel, the codec version (<= 2: blocks start with two
/// history samples), the current block (a guest address), its sample count, the samples decoded
/// from it, and the samples not yet released to the stream.
#[derive(Clone, Debug)]
pub struct EaxaStream {
    pub decoder: Eaxa,
    pub stream: u32,
    pub channel: u8,
    pub version: u32,
    pub block: u32,
    pub block_samples: u32,
    pub block_pos: u32,
    pub unreleased: u32,
}

impl EaxaStream {
    /// `void SND_DecEaxa_InitStream(DecEaxaStream *d, StreamDesc *desc)` (0x3ca610,
    /// `SFILTER_unpackxapfinit`): the stream of the voice's master channel and its sub-voice
    /// index, the codec version (`+0x24`), the frame count (`+0xc`), no block yet, nothing
    /// decoded or to release, and a fresh decoder.
    pub fn start(c: &mut Cpu, p: &DecoderParams) -> R<EaxaStream> {
        let (stream, channel) = voice_stream(c, p.voice)?;
        Ok(EaxaStream {
            decoder: Eaxa::new(),
            stream,
            channel,
            version: p.version,
            block: 0,
            block_samples: p.w0c,
            block_pos: 0,
            unreleased: 0,
        })
    }

    /// `int SND_DecEaxa_DecodeStream(DecEaxa *d, int n, int, short **out)` (0x3ca460,
    /// `SFILTER_unpackxapf`): release the samples consumed by the last call to the stream, then
    /// decode `n` samples into `out`: whatever the decoder still holds, then block after block
    /// popped from the stream (blocks of a version <= 2 stream seed the decoder's history from
    /// their first two samples, and once one did, every later block of this call does too). When
    /// the stream runs dry the rest of the output is cleared (only if something was decoded since
    /// the last release). Returns the number of samples decoded.
    pub fn decode(&mut self, c: &mut Cpu, n: u32, out: &mut Buf) -> R<i32> {
        if self.unreleased != 0 {
            release(c, self.stream, self.channel, self.unreleased)?;
            self.unreleased = 0;
        }
        let mut n = n as i32;
        let mut cur = 0usize;
        let mut seed = false;
        let mut decoded: i32 = 0;
        if n > 0 {
            loop {
                let k = self.decoder.decode(&mut Source::new(c), &mut out[cur..], n);
                cur = cur.wrapping_add(k as usize);
                self.block_pos = self.block_pos.wrapping_add(k as u32);
                self.unreleased = self.unreleased.wrapping_add(k as u32);
                decoded = decoded.wrapping_add(k);
                let dry = k < n;
                n = n.wrapping_sub(k);
                if dry {
                    let (block, samples) =
                        pop_block(c, self.stream, self.channel, self.block_samples)?;
                    self.block = block;
                    self.block_samples = samples;
                    if block != 0 {
                        if (self.version as i32) <= 2 {
                            seed = true;
                        }
                        if seed {
                            let mut src = Source::new(c);
                            let first = src.half(block) as i16 as i32;
                            let second = src.half(block.wrapping_add(2)) as i16 as i32;
                            self.decoder
                                .set_history(FpuF32::from_i32(first), FpuF32::from_i32(second));
                            self.block = block.wrapping_add(4);
                        }
                        self.block_pos = 0;
                        self.decoder.set_input(self.block, self.block_samples);
                    } else {
                        if n > 0 && self.unreleased != 0 {
                            out[cur..cur + n as usize].fill(FpuF32::ZERO);
                        }
                        n = 0;
                    }
                }
                if n <= 0 {
                    break;
                }
            }
        }
        Ok(decoded)
    }
}

/// A voice's EA-XA decoder: the format's three decoders (the C++ init/decode/free triples, the
/// free functions being `Drop`).
#[derive(Clone, Debug)]
pub enum EaxaVoice {
    Mem(EaxaMem),
    Loop(EaxaLoop),
    Stream(EaxaStream),
}

impl EaxaVoice {
    /// The format's start function (`SND_DecEaxa_InitMem`, `_InitLoop`, `_InitStream`).
    pub fn start(c: &mut Cpu, kind: Variant, p: &DecoderParams) -> R<EaxaVoice> {
        Ok(match kind {
            Variant::Mem => EaxaVoice::Mem(EaxaMem::new(p)),
            Variant::Loop => EaxaVoice::Loop(EaxaLoop::new(p)),
            Variant::Stream => EaxaVoice::Stream(EaxaStream::start(c, p)?),
        })
    }

    /// The decoder's get-frame function: `n` samples into `b` (the C++ fourth argument). A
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
            EaxaVoice::Mem(d) => Ok(d.decode(&mut Source::new(c), n, b)),
            EaxaVoice::Loop(d) => Ok(d.decode(&mut Source::new(c), n, b)),
            EaxaVoice::Stream(d) => d.decode(c, n, b),
        }
    }

    /// The get-position function the start function left in the parameter block's result slot:
    /// `SND_DecEaxa_GetPosMem` (0x3c9ff8) and `SND_DecEaxa_GetPosLoop` (0x3ca358) return the
    /// position; the stream decoder leaves none, which `SND_EeVoiceGetPosition` answers with -1.
    pub fn position(&self, _c: &mut Cpu) -> R<u32> {
        Ok(match self {
            EaxaVoice::Mem(d) => d.pos as u32,
            EaxaVoice::Loop(d) => d.pos,
            EaxaVoice::Stream(_) => u32::MAX,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Input bytes at `base`.
    struct Bytes {
        base: u32,
        bytes: Vec<u8>,
    }

    impl Input for Bytes {
        fn byte(&mut self, at: u32) -> u8 {
            self.bytes[(at - self.base) as usize]
        }
        fn half(&mut self, at: u32) -> u16 {
            let o = ((at & !1) - self.base) as usize;
            u16::from_le_bytes([self.bytes[o], self.bytes[o + 1]])
        }
    }

    const BASE: u32 = 0x0010_0000;

    fn f(v: i32) -> FpuF32 {
        FpuF32::from_i32(v)
    }

    /// A raw block: header, two history halfwords, 28 samples, all big-endian.
    fn raw_block(h1: i16, h2: i16, first: i16) -> Vec<u8> {
        let mut b = vec![RAW_HEADER];
        b.extend_from_slice(&h1.to_be_bytes());
        b.extend_from_slice(&h2.to_be_bytes());
        for i in 0..28 {
            b.extend_from_slice(&(first.wrapping_add(i)).to_be_bytes());
        }
        b
    }

    #[test]
    fn raw_block_sets_history_and_samples() {
        let mut src = Bytes {
            base: BASE,
            bytes: raw_block(-3, 7, -10),
        };
        let mut d = Eaxa::new();
        assert_eq!(d.set_input(BASE, 28), 0);
        let mut out = [FpuF32::ZERO; 28];
        assert_eq!(d.decode(&mut src, &mut out, 28), 28);
        assert_eq!(d.history(), (f(-3), f(7)));
        for (i, s) in out.iter().enumerate() {
            assert_eq!(*s, f(-10 + i as i32));
        }
        assert_eq!(d.xap.input, BASE + 61);
        assert_eq!(d.remaining, 0);
        // Busy no more: a new input is accepted, a null one is not.
        assert_eq!(d.set_input(0, 28), -1);
        assert_eq!(d.set_input(BASE, 28), 0);
        assert_eq!(d.set_input(BASE, 28), -1);
    }

    #[test]
    fn predictor_zero_block_is_the_nibbles() {
        // Predictor 0 (both coefficients 0), shift 12: each nibble is the sample itself.
        let mut bytes = vec![0x0c];
        bytes.extend((0..14).map(|i| ((i as u8 % 7 + 1) << 4) | 0xf));
        let mut src = Bytes { base: BASE, bytes };
        let mut d = Eaxa::new();
        d.set_input(BASE, 28);
        let mut out = [FpuF32::ZERO; 28];
        assert_eq!(d.decode(&mut src, &mut out, 28), 28);
        for i in 0..14 {
            assert_eq!(out[2 * i], f(i as i32 % 7 + 1), "high nibble {i}");
            assert_eq!(out[2 * i + 1], f(-1), "low nibble {i}");
        }
        assert_eq!(d.history(), (f(-1), f(13 % 7 + 1)));
    }

    #[test]
    fn predictor_one_follows_the_formula() {
        // Predictor 1 (c0 = 0.9375, c1 = 0), shift 12; history 16 and 0.
        let mut bytes = vec![0x1c, 0x10];
        bytes.extend([0u8; 13]);
        let mut src = Bytes { base: BASE, bytes };
        let mut d = Eaxa::new();
        d.set_input(BASE, 28);
        d.set_history(f(16), FpuF32::ZERO);
        let mut out = [FpuF32::ZERO; 28];
        d.decode(&mut src, &mut out, 28);
        let c0 = FpuF32(XA_TABLE[1]);
        let y0 = FpuF32::madd(FpuF32::madd(f(1), f(16), c0), FpuF32::ZERO, FpuF32::ZERO);
        assert_eq!(out[0], y0);
        assert_eq!(out[0].to_f32(), 16.0);
        let y1 = FpuF32::madd(FpuF32::madd(FpuF32::ZERO, y0, c0), f(16), FpuF32::ZERO);
        assert_eq!(out[1], y1);
    }

    #[test]
    fn partial_decodes_match_one_decode() {
        let mut bytes = raw_block(0, 0, 100);
        bytes.extend(raw_block(1, 2, -50));
        let mut whole = [FpuF32::ZERO; 56];
        let mut src = Bytes { base: BASE, bytes };
        let mut d = Eaxa::new();
        d.set_input(BASE, 56);
        assert_eq!(d.decode(&mut src, &mut whole, 56), 56);

        let mut d = Eaxa::new();
        d.set_input(BASE, 56);
        let mut parts = [FpuF32::ZERO; 56];
        let mut at = 0usize;
        for n in [10, 5, 30, 20] {
            let got = d.decode(&mut src, &mut parts[at..], n) as usize;
            at += got;
        }
        assert_eq!(at, 56);
        assert_eq!(parts, whole);
        assert_eq!(d.pending, 0);
        assert_eq!(d.decode(&mut src, &mut parts, 4), 0);
    }

    #[test]
    fn mem_decoder_clears_the_tail_and_ends() {
        let mut src = Bytes {
            base: BASE,
            bytes: raw_block(0, 0, 1),
        };
        let p = DecoderParams {
            w00: BASE,
            w0c: 20,
            ..DecoderParams::default()
        };
        let mut m = EaxaMem::new(&p);
        let mut out = [FpuF32::ONE; 32];
        assert_eq!(m.decode(&mut src, 16, &mut out), 16);
        assert_eq!(m.pos, 16);
        assert_eq!(m.decode(&mut src, 8, &mut out), 8);
        assert_eq!(&out[..4], &[f(17), f(18), f(19), f(20)]);
        assert!(out[4..8].iter().all(|s| *s == FpuF32::ZERO));
        // The clear stops at the 8 samples asked for: the first call's sample 9 is still there.
        assert_eq!(out[8], f(9));
        assert_eq!(m.pos, 20);
        assert_eq!(m.decode(&mut src, 8, &mut out), -1);
    }

    #[test]
    fn loop_decoder_v3_refeeds_the_loop() {
        // Two raw blocks: the intro (samples 0..28) and the loop data (samples 1000..1028).
        let mut bytes = raw_block(0, 0, 0);
        bytes.extend(raw_block(0, 0, 1000));
        let mut src = Bytes { base: BASE, bytes };
        let p = DecoderParams {
            w00: BASE,
            w04: BASE + 61,
            w10: 28,
            w14: 55,
            version: 3,
            ..DecoderParams::default()
        };
        let mut l = EaxaLoop::new(&p);
        let mut out = [FpuF32::ZERO; 70];
        assert_eq!(l.decode(&mut src, 70, &mut out), 70);
        assert_eq!(out[27], f(27));
        assert_eq!(out[28], f(1000));
        assert_eq!(out[55], f(1027));
        assert_eq!(out[56], f(1000));
        assert_eq!(out[69], f(1013));
        assert_eq!(l.pos, 28 + 14);
    }

    /// A stream file whose ring the typed state owns: the machine, the ring's start and end.
    fn owned_ring() -> (Box<Cpu>, u32, u32) {
        use crate::ea_stream::state::{StreamFile, files};
        let mut c = Cpu::detached();
        let f = StreamFile::new(BASE, 0x4000, 4, 1, 1);
        let (start, end) = (f.actual_buffer_start, f.buffer_end);
        files(&mut c).insert(f);
        ring::own(&mut c, BASE);
        (c, start, end)
    }

    #[test]
    fn source_reads_the_owned_ring_and_guest_memory_around_it() {
        let (mut c, start, end) = owned_ring();
        ring::write_bytes(&mut c, start, &[0x11, 0x22]);
        ring::write_bytes(&mut c, end - 2, &[0x33, 0x44]);
        c.bus.write8(start - 1, 0x55);
        c.bus.write8(end, 0x66);
        c.bus.write8(end + 1, 0x77);
        let mut src = Source::new(&mut c);
        assert_eq!(src.byte(start - 1), 0x55);
        assert_eq!(src.byte(start), 0x11);
        assert_eq!(src.half(start + 1), 0x2211, "the halfword at at & !1");
        assert_eq!(src.byte(end - 1), 0x44);
        assert_eq!(src.half(end - 2), 0x4433);
        assert_eq!(src.byte(end), 0x66);
        assert_eq!(src.half(end), 0x7766);
        // Back into the ring after a guest span.
        assert_eq!(src.byte(start + 1), 0x22);
        // The guest bytes under the ring are not read.
        assert_eq!(c.bus.read8(start), 0);
    }

    #[test]
    fn source_without_owned_rings_reads_guest_memory() {
        let mut c = Cpu::detached();
        c.bus.write_bytes(BASE, &raw_block(5, 6, -7));
        let mut d = Eaxa::new();
        d.set_input(BASE, 28);
        let mut out = [FpuF32::ZERO; 28];
        assert_eq!(d.decode(&mut Source::new(&mut c), &mut out, 28), 28);
        assert_eq!(d.history(), (f(5), f(6)));
        assert_eq!(out[27], f(20));
    }

    #[test]
    fn blocks_in_an_owned_ring_decode_across_window_refills() {
        let (mut c, start, _) = owned_ring();
        // Six raw blocks (366 bytes) from an odd offset: more than one window.
        let at = start + 0x101;
        let mut bytes = Vec::new();
        for k in 0..6i16 {
            bytes.extend(raw_block(k, -k, 100 * k));
        }
        ring::write_bytes(&mut c, at, &bytes);
        let mut d = Eaxa::new();
        d.set_input(at, 6 * 28);
        let mut out = [FpuF32::ZERO; 6 * 28];
        let mut parts = 0usize;
        // Two calls (two sources): the first reads all six blocks (the last one into the
        // decoder's buffer), the second takes the rest of it.
        for n in [150, 18] {
            parts += d.decode(&mut Source::new(&mut c), &mut out[parts..], n) as usize;
        }
        assert_eq!(parts, 6 * 28);
        for k in 0..6usize {
            for i in 0..28usize {
                assert_eq!(
                    out[28 * k + i],
                    f(100 * k as i32 + i as i32),
                    "block {k} sample {i}"
                );
            }
        }
        assert_eq!(d.history(), (f(5), f(-5)));
        assert_eq!(d.xap.input, at + 6 * 61);
    }
}
