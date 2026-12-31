//! EA MicroTalk (UTK) as owned Rust state (`docs/porting/sound-native.md`, "Decoders"): the
//! decoder state [`Utk`] (the C++ `UTALKSTATE_CODA` followed by the `CMTBLKDecf` fields, 0xd68
//! bytes of the driver's guest heap before) and the voice decoder [`UtkVoice`] (the three
//! `SFILTER_unpackmt*` node kinds: a one-shot sample, a looped sample and a packet-fed stream).
//!
//! The decoder used to live in a block from the decoder library's allocator (`CODANew` /
//! `CODADelete`, `SND_UtkAlloc` / `SND_UtkFree`, routed through `SND_DecAllocThunk` /
//! `SND_DecFreeThunk` to `SND_MemAlloc`): it is a Rust value now, and the free functions
//! (`SND_DecUtk_Free`, `SND_DecUtk_FreeLoop`, `SND_DecUtk_FreeStream`) are its `Drop`.
//!
//! The sample input (the bank image in guest memory, or the stream block `SNDSTRM_PopBlock`
//! returns, in a stream file's ring the typed state may own) is read byte by byte by the bit
//! reader through a [`Source`] (one per decoder call: the owned ring's bytes from the ring, the
//! rest from guest memory). What stays guest memory: the bank images and the codec's tables in
//! the game image (the bit masks, the reflection-coefficient quantiser, the Huffman symbol and
//! code tables), read through the bus. The stream's packet player calls (`SNDSTRM_PopBlock`,
//! `SNDSTRM_ReleaseBytes`, `SNDSTRM_FindByChannel`) stay calls by address; `PopBlock` writes its
//! block length and "continued" flag through pointers, so those two words are lent below `sp`
//! for the call.
//!
//! Float arithmetic is the PS2 FPU's (`FpuF32`: truncating, no NaN/inf, flushed denormals), every
//! operation in the order of the old bodies: the samples must stay bit-identical.
//!
//! The coefficient, filter history, adaptive codebook and frame buffers are one float array
//! ([`Utk::f`]) as they were one stretch of the C++ struct: the pitch predictor reads up to 39
//! samples before `history` (into `output`, `coeff` and the end of `stepval`) for the largest
//! lags of the first subframe, and past its end into `data`.

use super::eaxa::{Input, Source};
use super::graph::{Graph, NodeId};
use super::{Buf, DecoderParams, FpuF32, R, Variant};
use ssx3_ee_rt::Cpu;

// --- Tables in the game image. -------------------------------------------------------------

/// The bit reader's `(1 << n) - 1` masks (`bitmask`).
const UTK_BIT_MASKS: u32 = 0x0044_e8c0;
/// The MicroTalk reflection-coefficient quantiser (`coeff_table`).
const RC_TABLE: u32 = 0x0044_e8e8;
/// The Huffman symbol table `u8[state][256]` and the code table `{next, bits, value}[sym]`.
const UTK_SYMBOLS: u32 = 0x0044_e9e8;
const UTK_CODES: u32 = 0x0044_ebe8;

// --- The decoder state. --------------------------------------------------------------------

/// Samples per decoded frame.
pub const FRAME: u32 = 432;
/// Samples per subframe.
pub const SUBFRAME: u32 = 108;
/// Taps of the synthesis filter (`coeff[12]`, `output[12]`, the LPC block).
const LPC_ORDER: usize = 12;

/// Indices into [`Utk::f`]: `float stepval[64]`, `float coeff[12]`, `float output[12]`,
/// `float history[324]`, `float data[432]` (byte offsets 0x14, 0x114, 0x144, 0x174, 0x684 of the
/// C++ struct).
const STEPVAL: usize = 0;
const COEFF: usize = STEPVAL + 64;
const OUTPUT: usize = COEFF + LPC_ORDER;
const HISTORY: usize = OUTPUT + LPC_ORDER;
const DATA: usize = HISTORY + 324;
const FLOATS: usize = DATA + FRAME as usize;
/// `data[108]`: the part of a frame kept as the next frame's history.
const DATA_KEEP: usize = DATA + SUBFRAME as usize;

/// `float exc[118]`: the excitation of one subframe (`exc[5..113]`, with five guard samples on
/// each side for the interpolation).
const EXC: usize = 118;
/// The first excitation sample of a subframe.
const EXC_START: usize = 5;

/// The resumable state `SND_UtkGetState` returns and `SND_UtkSetState` restores (the C++
/// `MTFSTATE`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UtkState {
    pub shiftreg: u32,
    pub bufframes: u32,
    pub do_whole_init: u32,
}

/// The MicroTalk decoder (`UTALKSTATE_CODA` + `CMTBLKDecf`).
#[derive(Clone)]
pub struct Utk {
    /// The bit reader: the next input byte (an address), the shift register, the bits
    /// left in it.
    dataptr: u32,
    shiftreg: u32,
    bitcount: u32,
    /// The reduced-bandwidth flag and the voiced threshold of the stream header.
    mode: u32,
    voicing_threshold: u32,
    /// `stepval`, `coeff`, `output`, `history`, `data` (see [`STEPVAL`] ..).
    f: [FpuF32; FLOATS],
    /// Samples left in `data`.
    bufframes: u32,
    /// The input (an address; after a codec-1 frame its header).
    src: u32,
    /// The raw-sample patch of a codec-1 frame: count and start.
    rawframes: i16,
    offset: i16,
    /// Samples left in the stream, the whole-init flag, the "next frame carries a PCM patch"
    /// flag, the codec version. (The C++ fed size, `sampledatasize`, was written and never
    /// read: not kept.)
    remaining: u32,
    do_whole_init: u32,
    has_pcm: u32,
    codec_version: u32,
}

impl Default for Utk {
    fn default() -> Self {
        Self::new()
    }
}

/// `cvt.s.w` of an unsigned word, as the compiled code does it: a word with the top bit set is
/// halved (keeping bit 0), converted and doubled.
fn utof(v: u32) -> FpuF32 {
    if (v as i32) >= 0 {
        FpuF32::from_i32(v as i32)
    } else {
        let h = (v & 1) | (v >> 1);
        let f = FpuF32::from_i32(h as i32);
        f + f
    }
}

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

/// A byte of the codec's tables in the game image.
#[inline]
fn rb(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read8(a) as u32
}

/// A word of the codec's tables in the game image.
#[inline]
fn rw(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

impl Utk {
    /// `CMTBLKDecf_operator_new(0xd68)` and `Utk *SND_UtkReset(Utk *self)` (0x3cd1a8, 0x3cddb8,
    /// `CMTBLKDecf_CMTBLKDecf`): a fresh decoder: nothing buffered, codec version 1, no input, no
    /// patch. The fields the C++ constructor leaves alone (the bit reader, the header values,
    /// the float arrays) start at zero instead of whatever the heap block held; every start path
    /// sets the whole-init flag before the first input, which clears or sets them.
    pub fn new() -> Self {
        let mut u = Utk {
            dataptr: 0,
            shiftreg: 0,
            bitcount: 0,
            mode: 0,
            voicing_threshold: 0,
            f: [FpuF32::ZERO; FLOATS],
            bufframes: 0,
            src: 0,
            rawframes: 0,
            offset: 0,
            remaining: 0,
            do_whole_init: 0,
            has_pcm: 0,
            codec_version: 0,
        };
        u.reset();
        u
    }

    /// `Utk *SND_UtkReset(Utk *self)` (0x3cddb8, `CMTBLKDecf_CMTBLKDecf`): nothing buffered,
    /// codec version 1, no input, no patch.
    pub fn reset(&mut self) {
        self.bufframes = 0;
        self.codec_version = 1;
        self.remaining = 0;
        self.rawframes = 0;
        self.offset = 0;
        self.do_whole_init = 0;
        self.has_pcm = 0;
    }

    /// `UtkState SND_UtkGetState(UtkState *out, Utk *self)` (0x3ce078, `CMTBLKDecf_GetState`):
    /// the resumable state `{shiftreg, bufframes, doWholeInit}`.
    pub fn get_state(&self) -> UtkState {
        UtkState {
            shiftreg: self.shiftreg,
            bufframes: self.bufframes,
            do_whole_init: self.do_whole_init,
        }
    }

    /// `void SND_UtkSetState(Utk *self, UtkState *s)` (0x3ce0b8, `CMTBLKDecf_SetState`):
    /// restore the state [`Utk::get_state`] returns.
    pub fn set_state(&mut self, s: UtkState) {
        self.shiftreg = s.shiftreg;
        self.do_whole_init = s.do_whole_init;
        self.bufframes = s.bufframes;
    }

    /// `void SND_UtkSetMode(Utk *self, int version)` (0x3ce0d8, `CMTBLKDecf_SetCodecVersion`):
    /// the codec version (0: plain frames, 1: a byte-aligned header after each frame).
    pub fn set_mode(&mut self, version: u32) {
        self.codec_version = version;
    }

    // --- The bit reader. -------------------------------------------------------------------

    /// `u32 SND_UtkReadBits(Utk *st, int n)` (0x3cd1f8, `getbits`): the low `n` bits of the shift
    /// register (masked with `UTK_BIT_MASKS[n]`), which then moves `n` bits on; below 8 bits left
    /// it takes the next input byte in above them.
    pub fn read_bits(&mut self, src: &mut Source<'_>, n: u32) -> u32 {
        let mask = rw(src.c, UTK_BIT_MASKS.wrapping_add(n << 2));
        let value = self.shiftreg & mask;
        self.skip_bits(src, n);
        value
    }

    /// `void SND_UtkSkipBits(Utk *st, int n)` (0x3cd260, `discardbits`): drop `n` bits; below 8
    /// bits left the next input byte goes in above the rest.
    pub fn skip_bits(&mut self, src: &mut Source<'_>, n: u32) {
        let rest = self.shiftreg >> (n & 31);
        let left = self.bitcount.wrapping_sub(n);
        self.shiftreg = rest;
        self.bitcount = left;
        if (left as i32) < 8 {
            let byte = src.byte(self.dataptr) as u32;
            self.bitcount = left.wrapping_add(8);
            self.dataptr = self.dataptr.wrapping_add(1);
            self.shiftreg = rest | (byte << (left & 31));
        }
    }

    /// Restart the bit reader on the input byte at `p` (first byte loaded).
    fn start_reader(&mut self, src: &mut Source<'_>, p: u32) {
        self.bitcount = 8;
        self.dataptr = p.wrapping_add(1);
        self.shiftreg = src.byte(p) as u32;
    }

    // --- Header and input. -----------------------------------------------------------------

    /// `void SND_UtkParseHeader(_, u8 *data, Utk *state, int whole_init)` (0x3cd6f0,
    /// `CMTBLKDecf_initmut`): start the bit reader on `data` (first byte loaded). With
    /// `whole_init` also read the stream header: the reduced-bandwidth flag (1 bit), the voiced
    /// threshold (32 minus 4 bits), the base fixed gain `(4 bits + 1) * 8` and the geometric
    /// growth of the 64 gains (`1.04 + 6 bits * 0.001`), and clear the reflection coefficients,
    /// the filter history and the adaptive codebook.
    pub fn parse_header(&mut self, src: &mut Source<'_>, data: u32, whole_init: u32) {
        self.start_reader(src, data);
        if whole_init == 0 {
            return;
        }
        self.mode = self.read_bits(src, 1);
        let threshold = self.read_bits(src, 4);
        self.voicing_threshold = 0x20u32.wrapping_sub(threshold);
        let n = self.read_bits(src, 4).wrapping_add(1);
        self.f[STEPVAL] = utof(n) * FpuF32(0x4100_0000);
        let step = self.read_bits(src, 6);
        let ratio = utof(step) * FpuF32(0x3a83_126f) + FpuF32(0x3f85_1eb8);
        for i in STEPVAL + 1..STEPVAL + 64 {
            self.f[i] = self.f[i - 1] * ratio;
        }
        self.f[COEFF..HISTORY].fill(FpuF32::ZERO);
        self.f[HISTORY..DATA].fill(FpuF32::ZERO);
    }

    /// `int SND_UtkSetInput(Utk *st, u8 *data, int size, int count)` (0x3cdde8,
    /// `CMTBLKDecf_Feed`): attach `count` frames of `size` bytes (the address `data`) to an
    /// idle decoder (-1 for no data or while it still has frames left), note whether a codec-1
    /// stream starts with the 0xee marker (skipped), and start the bit reader. Returns 0.
    pub fn set_input(&mut self, c: &mut Cpu, data: u32, size: u32, count: u32) -> u32 {
        if data == 0 {
            return u32::MAX;
        }
        if self.remaining != 0 {
            return u32::MAX;
        }
        let version = self.codec_version;
        self.remaining = count;
        let _ = size;
        self.bufframes = 0;
        self.src = data;
        let whole_init = self.do_whole_init;
        let src = &mut Source::new(c);
        if version == 1 {
            self.has_pcm = (src.byte(data) == 0xee) as u32;
            self.parse_header(src, data.wrapping_add(1), whole_init);
        } else {
            self.parse_header(src, data, whole_init);
        }
        0
    }

    // --- The frame decoder. ----------------------------------------------------------------

    /// `void SND_UtkDecodeExcitation(Utk *st, int voiced, float *out, int stride)` (0x3cd2b0,
    /// `readsamples`): decode the 108-sample excitation of a subframe into every `stride`-th
    /// sample of `exc` from `exc[at]` on.
    ///
    /// Voiced (`voiced`): peek a byte, `sym = SYMBOLS[state][byte]`, skip `CODES[sym].bits`,
    /// `state = CODES[sym].next`; symbols 4 and up are one sample (`CODES[sym].value`), 2 and 3
    /// a run of `6 bits + 7` zeros clipped to the frame, 0 and 1 an escape (magnitude 7 plus the
    /// count of 1 bits, then a sign bit: 1 is positive). Unvoiced: per sample the low two bits of
    /// the shift register: 1 is -2.0, 3 is +2.0 (2 bits skipped), anything else 0.0 (1 bit).
    pub fn decode_excitation(
        &mut self,
        src: &mut Source<'_>,
        voiced: bool,
        exc: &mut [FpuF32; EXC],
        at: usize,
        stride: u32,
    ) {
        let stride_i = stride as i32;
        let mut pos: i32 = 0;
        let slot = |pos: i32| (at as i32).wrapping_add(pos) as usize;
        if !voiced {
            loop {
                let (value, skip) = match self.shiftreg & 3 {
                    1 => (FpuF32(0xc000_0000), 2),
                    3 => (FpuF32(0x4000_0000), 2),
                    _ => (FpuF32::ZERO, 1),
                };
                exc[slot(pos)] = value;
                self.skip_bits(src, skip);
                pos = pos.wrapping_add(stride_i);
                if pos >= SUBFRAME as i32 {
                    return;
                }
            }
        }
        let mut state: u32 = 0;
        let mut peek = self.shiftreg & 0xff;
        loop {
            let sym = rb(
                src.c,
                UTK_SYMBOLS.wrapping_add(state << 8).wrapping_add(peek),
            );
            let entry = UTK_CODES.wrapping_add(sym.wrapping_mul(12));
            let bits = rw(src.c, entry.wrapping_add(4));
            state = rw(src.c, entry);
            self.skip_bits(src, bits);
            if sym >= 4 {
                exc[slot(pos)] = FpuF32(rw(src.c, entry.wrapping_add(8)));
                pos = pos.wrapping_add(stride_i);
            } else if sym >= 2 {
                let n = self.read_bits(src, 6).wrapping_add(7) as i32;
                let span = stride_i.wrapping_mul(n);
                let n = if span.wrapping_add(pos) >= 109 {
                    idiv(108 - pos, stride_i)
                } else {
                    n
                };
                for _ in 0..n.max(0) {
                    exc[slot(pos)] = FpuF32::ZERO;
                    pos = pos.wrapping_add(stride_i);
                }
            } else {
                let mut magnitude: u32 = 7;
                while self.read_bits(src, 1) == 1 {
                    magnitude = magnitude.wrapping_add(1);
                }
                let sign = self.read_bits(src, 1);
                exc[slot(pos)] = if sign != 1 {
                    FpuF32::from_i32((magnitude as i32).wrapping_neg())
                } else {
                    FpuF32::from_i32(magnitude as i32)
                };
                pos = pos.wrapping_add(stride_i);
            }
            if pos >= SUBFRAME as i32 {
                return;
            }
            peek = self.shiftreg & 0xff;
        }
    }

    /// `void SND_UtkSynthesize(Utk *u, int index, int blocks)` (0x3cd690, `filter`): the
    /// frame's reflection coefficients to LPC taps, then the synthesis filter over `blocks`
    /// blocks of `data[index..]` with the filter history `output`.
    pub fn synthesize(&mut self, index: usize, blocks: u32) {
        let rc: [FpuF32; LPC_ORDER] = std::array::from_fn(|k| self.f[COEFF + k]);
        let lpc = rc_to_lpc(&rc);
        let (head, tail) = self.f.split_at_mut(HISTORY);
        let hist: &mut [FpuF32; LPC_ORDER] = (&mut head[OUTPUT..HISTORY])
            .try_into()
            .expect("output is 12 floats");
        lpc_filter(blocks, &lpc, hist, &mut tail[DATA - HISTORY + index..]);
    }

    /// `void SND_UtkDecodeFrame(Utk *u)` (0x3cd878, `decodemut`): decode one 432-sample
    /// MicroTalk frame.
    ///
    /// The 12 reflection coefficients move to the frame's targets (`RC_TABLE[bits(6 or 5)]`) in
    /// four steps of `delta = (target - rc) / 4`; the first index decides whether the frame is
    /// voiced (`index < voicing_threshold`). Each of the 4 subframes has a pitch lag (8 bits), a
    /// pitch gain (4 bits / 15) and a fixed gain (`stepval[6 bits]`); its excitation (full, or
    /// every other sample with the rest zeroed or interpolated and the fixed gain halved) and
    /// the adaptive codebook give `data[i * 108 + j] = pitch * history[lag + j] + fixed *
    /// exc[j]`. The last 324 samples become the next history, then four steps of `rc += delta`
    /// each followed by the synthesis filter over 12, 12, 12 and 396 samples.
    ///
    /// The excitation scratch was lent stack memory; here it is a local array (every sample the
    /// frame reads is written first, see [`EXC`]).
    pub fn decode_frame(&mut self, src: &mut Source<'_>) {
        let quarter = FpuF32(0x3e80_0000);
        let target = |c: &mut Cpu, idx: u32| FpuF32(rw(c, RC_TABLE.wrapping_add(idx << 2)));
        let mut delta = [FpuF32::ZERO; LPC_ORDER];

        // The 12 deltas: 4 6-bit indices, then 8 5-bit ones (the table's second half).
        let first = self.read_bits(src, 6);
        let t0 = target(src.c, first);
        delta[0] = (t0 - self.f[COEFF]) * quarter;
        let voiced = (first as i32) < (self.voicing_threshold as i32);
        for j in 1..4 {
            let idx = self.read_bits(src, 6);
            let t = target(src.c, idx);
            delta[j] = (t - self.f[COEFF + j]) * quarter;
        }
        for j in 4..LPC_ORDER {
            let idx = self.read_bits(src, 5);
            let t = target(src.c, idx.wrapping_add(16));
            delta[j] = (t - self.f[COEFF + j]) * quarter;
        }

        // The four subframes.
        let mut exc = [FpuF32::ZERO; EXC];
        for i in 0..4u32 {
            let lag = self.read_bits(src, 8);
            // history[(i + 2) * 108 - lag ..]: up to 39 samples before `history`.
            let from = (HISTORY as i32)
                .wrapping_add((i + 2).wrapping_mul(SUBFRAME) as i32)
                .wrapping_sub(lag as i32) as usize;
            let gain_bits = self.read_bits(src, 4);
            let pitch = utof(gain_bits) * FpuF32(0x3d88_8889);
            let gain_idx = self.read_bits(src, 6);
            let mut fixed = self.f[STEPVAL + gain_idx as usize];
            if self.mode == 0 {
                self.decode_excitation(src, voiced, &mut exc, EXC_START, 1);
            } else {
                let align = self.read_bits(src, 1) as usize;
                let zero = self.read_bits(src, 1);
                self.decode_excitation(src, voiced, &mut exc, EXC_START + align, 2);
                // exc[6 - align + 2 m] are the samples that were not coded.
                let first_gap = EXC_START + 1 - align;
                if zero != 0 {
                    for m in 0..54 {
                        exc[first_gap + 2 * m] = FpuF32::ZERO;
                    }
                } else {
                    exc[..EXC_START].fill(FpuF32::ZERO);
                    exc[EXC_START + SUBFRAME as usize..].fill(FpuF32::ZERO);
                    interpolate(&mut exc, first_gap);
                    fixed = fixed * FpuF32(0x3f00_0000);
                }
            }
            let dst = DATA + (i * SUBFRAME) as usize;
            for j in 0..SUBFRAME as usize {
                let h = self.f[from + j];
                let e = exc[EXC_START + j];
                self.f[dst + j] = pitch * h + fixed * e;
            }
        }

        // The last 324 samples are the next frame's history.
        self.f.copy_within(DATA_KEEP..FLOATS, HISTORY);

        // Four steps: rc += delta, then synthesize from sample `index`.
        for (index, blocks) in [(0usize, 1u32), (12, 1), (24, 1), (36, 33)] {
            for (j, d) in delta.iter().enumerate() {
                self.f[COEFF + j] = self.f[COEFF + j] + *d;
            }
            self.synthesize(index, blocks);
        }
    }

    /// After a frame of a codec-1 stream: apply a pending raw-sample patch from the header at
    /// `dataptr - 1` (start and count big-endian `s16`s, then `count` big-endian `s16` samples
    /// replacing `data[start..]`), note an 0xee tag after it (the next frame has a patch), and
    /// restart the bit reader on the byte after the header. A patch sample that would land
    /// outside the float block (malformed data; the old body wrote whatever guest memory was
    /// there) is dropped.
    fn frame_header(&mut self, src: &mut Source<'_>) {
        let ptr = self.dataptr;
        let pending = self.has_pcm;
        self.src = ptr.wrapping_sub(1);
        if pending != 0 {
            self.offset = i16::from_le_bytes([src.byte(ptr), src.byte(ptr.wrapping_sub(1))]);
            self.rawframes =
                i16::from_le_bytes([src.byte(ptr.wrapping_add(2)), src.byte(ptr.wrapping_add(1))]);
            let count = self.rawframes as i32;
            let start = self.offset as i32;
            let tag = self.src.wrapping_add((count as u32) << 1);
            self.src = tag.wrapping_add(4);
            self.dataptr = tag.wrapping_add(5);
            let mut from = ptr.wrapping_add(3);
            for i in 0..count.max(0) {
                let hi = src.byte(from) as u32;
                let lo = src.byte(from.wrapping_add(1)) as u32;
                from = from.wrapping_add(2);
                let sample = ((hi << 8) | lo) as u16 as i16 as i32;
                let at = (DATA as i32).wrapping_add(start).wrapping_add(i);
                if (0..FLOATS as i32).contains(&at) {
                    self.f[at as usize] = FpuF32::from_i32(sample);
                }
            }
            self.has_pcm = 0;
        }
        if src.byte(self.src) == 0xee {
            self.has_pcm = 1;
        }
        let p = self.dataptr;
        self.start_reader(src, p);
    }

    /// `int SND_UtkDecode(Utk *u, float **dst, int n)` (0x3cde68, `CMTBLKDecf_Decode`): hand out
    /// up to `n` samples (no more than the stream has left) to `out`: what is left of the
    /// decoded frame first, further 432-sample frames as needed; a codec-1 stream has a
    /// byte-aligned header after each frame. Returns the number of samples (0 at the end of the
    /// stream). The output cursor (`*dst`, `CMTBLKDecf.dst`) is an index into `out`.
    pub fn decode(&mut self, c: &mut Cpu, out: &mut Buf, n: u32) -> u32 {
        let left = self.remaining as i32;
        if left == 0 {
            return 0;
        }
        let n = n as i32;
        let total = if n < left { n } else { left };
        let mut dst = 0usize;
        let mut todo = total;
        let src = &mut Source::new(c);
        if total > 0 {
            let mut take = self.bufframes as i32;
            loop {
                if todo < take {
                    take = todo;
                }
                let first = DATA + FRAME.wrapping_sub(self.bufframes) as usize;
                let len = take as usize;
                todo = todo.wrapping_sub(take);
                out[dst..dst + len].copy_from_slice(&self.f[first..first + len]);
                dst += len;
                self.bufframes = self.bufframes.wrapping_sub(take as u32);
                if todo <= 0 {
                    break;
                }
                take = FRAME as i32;
                self.decode_frame(src);
                self.bufframes = FRAME;
                if self.codec_version == 1 {
                    self.frame_header(src);
                }
            }
        }
        self.remaining = self.remaining.wrapping_sub(total as u32);
        total as u32
    }
}

/// `void SND_UtkInterpolate(float *p)` (0x3cd518): fill the 54 samples (every other one of a
/// subframe) a reduced-bandwidth subframe did not code, `p[2 i]` (`p = exc + at`) from its odd
/// neighbours: `(p[2i-1] + p[2i+1]) * 0.5974 + (p[2i-3] + p[2i+3]) * -0.1146 + (p[2i-5] +
/// p[2i+5]) * 0.0180`, in that order of operations.
fn interpolate(exc: &mut [FpuF32; EXC], at: usize) {
    let (c1, c3, c5) = (
        FpuF32(0x3f18_ee49),
        FpuF32(0xbdea_aefb),
        FpuF32(0x3c93_b945),
    );
    for i in 0..(SUBFRAME / 2) as usize {
        let p = at + 2 * i;
        let near = (exc[p - 1] + exc[p + 1]) * c1;
        let mid = (exc[p - 3] + exc[p + 3]) * c3;
        let far = (exc[p - 5] + exc[p + 5]) * c5;
        exc[p] = near + mid + far;
    }
}

/// `void SND_UtkRcToLpc(const float rc[12], float lpc[12])` (0x3cd590): the reflection
/// coefficients to the 12 LPC taps by the step-up recursion of the old body, in its order of
/// operations (each product and sum rounded as `mul.s`/`sub.s`/`add.s` do).
fn rc_to_lpc(rc: &[FpuF32; LPC_ORDER]) -> [FpuF32; LPC_ORDER] {
    const LAST: usize = LPC_ORDER - 1;
    // tmp[0] = 1, tmp[1..=LAST] = rc[0..LAST]; w[t] is the step's value before the correction.
    let mut tmp = [FpuF32::ZERO; LPC_ORDER];
    tmp[1..].copy_from_slice(&rc[..LAST]);
    tmp[0] = FpuF32::ONE;
    let mut w = [FpuF32::ZERO; LPC_ORDER];
    let mut a = [FpuF32::ZERO; LPC_ORDER];
    for t in 0..LPC_ORDER {
        let mut acc = -rc[LAST] * tmp[LAST];
        for k in (0..LAST).rev() {
            let r = rc[k];
            acc = acc - r * tmp[k];
            tmp[k + 1] = r * acc + tmp[k];
        }
        tmp[0] = acc;
        w[t] = acc;
        for j in 0..t {
            acc = acc - a[j] * w[t - 1 - j];
        }
        a[t] = acc;
    }
    a
}

/// `void SND_UtkLpcFilter(int blocks, float a[12], float hist[12], float *x)` (0x3ce410,
/// `lpcSynthesisFilter`): the 12-tap all-pole synthesis filter, in place over `blocks` (at least
/// one) blocks of 12 samples of `x`: `y[n] = x[n] + sum_k a[k] y[n - 1 - k]`. `hist` holds the
/// last outputs, newest first. Each sum is accumulated in the original order (tap 0 first in a
/// block's first sample, taps 1..11 then 0 in the others), every product rounded as `madd.s`
/// does; the `+ 0` and `madd(acc, 0, 0)` of the compiled code are kept (they flush denormals and
/// turn -0 into +0).
///
/// After the first sample of a block, tap 0 comes last. So two samples run side by side there:
/// only the last term of the second waits for the first.
///
/// The floating-point registers the old body left behind are not reproduced: every caller is
/// native.
fn lpc_filter(
    blocks: u32,
    a: &[FpuF32; LPC_ORDER],
    hist: &mut [FpuF32; LPC_ORDER],
    x: &mut [FpuF32],
) {
    const LAST: usize = LPC_ORDER - 1;
    const NEWEST: usize = 2 * LPC_ORDER - 1;
    let zero = FpuF32::ZERO;
    // The outputs before the block, then the block's, oldest first.
    let mut y = [zero; NEWEST + 1];
    for k in 0..LPC_ORDER {
        y[LAST - k] = hist[k];
    }
    let term = |acc: FpuF32, y: &[FpuF32; NEWEST + 1], n: usize, k: usize| {
        FpuF32::madd(acc, a[k], y[n - 1 - k])
    };
    let mut left = blocks as i32;
    let mut at = 0usize;
    loop {
        left = left.wrapping_sub(1);
        let xb: [FpuF32; LPC_ORDER] = std::array::from_fn(|j| x[at + j]);
        let acc = (0..LPC_ORDER).fold(xb[0] + zero, |acc, k| term(acc, &y, LPC_ORDER, k));
        y[LPC_ORDER] = FpuF32::madd(acc, zero, zero);
        for j in (1..LAST).step_by(2) {
            let n = LPC_ORDER + j;
            let (mut first, mut second) = (xb[j] + zero, xb[j + 1] + zero);
            for k in 1..LPC_ORDER {
                first = term(first, &y, n, k);
                second = term(second, &y, n + 1, k);
            }
            y[n] = FpuF32::madd(term(first, &y, n, 0), zero, zero);
            y[n + 1] = FpuF32::madd(term(second, &y, n + 1, 0), zero, zero);
        }
        let acc = (1..LPC_ORDER).fold(xb[LAST] + zero, |acc, k| term(acc, &y, NEWEST, k));
        let acc = term(acc, &y, NEWEST, 0);
        y[NEWEST] = FpuF32::madd(acc, zero, zero);
        y.copy_within(LPC_ORDER.., 0);
        x[at..at + LPC_ORDER].copy_from_slice(&y[..LPC_ORDER]);
        at += LPC_ORDER;
        if left <= 0 {
            break;
        }
    }
    for k in 0..LPC_ORDER {
        hist[k] = y[LAST - k];
    }
}

// --- The voice decoders. -------------------------------------------------------------------

/// A one-shot sample (`UNPACKMTFSTATE`): its length in samples, the samples handed out so far,
/// the platform version.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemState {
    pub total: u32,
    pub pos: u32,
    pub version: u32,
}

/// A looped sample (`UNPACKMTLFSTATE`): the sample position, the loop start and end samples,
/// the loop data (an address).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LoopState {
    pub pos: u32,
    pub loop_start: u32,
    pub loop_end: u32,
    pub data: u32,
}

/// A packet-fed stream (`UNPACKMTPFSTATE`): the current block (a ring address), its frame
/// count, the packet player instance, the samples not yet released to it, the position in the
/// block, the platform version and the instance's channel (sub-voice index).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StreamState {
    pub psample: u32,
    pub total: u32,
    pub handle: u32,
    pub prev: u32,
    pub current: u16,
    pub version: u32,
    pub channel: u8,
}

/// Which of the three MicroTalk node kinds, with its counters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UtkKind {
    Mem(MemState),
    Loop(LoopState),
    Stream(StreamState),
}

/// A voice's MicroTalk decoder: the decoder state and the node kind's counters.
#[derive(Clone)]
pub struct UtkVoice {
    pub utk: Utk,
    pub kind: UtkKind,
}

impl UtkVoice {
    /// Which of the three decoders this is.
    pub fn variant(&self) -> Variant {
        match self.kind {
            UtkKind::Mem(_) => Variant::Mem,
            UtkKind::Loop(_) => Variant::Loop,
            UtkKind::Stream(_) => Variant::Stream,
        }
    }

    /// The decoder's start function (`SND_DecUtk_InitMem` 0x3c9420, `SND_DecUtk_InitLoop`
    /// 0x3c9618, `SND_DecUtk_InitStream` 0x3c9960):
    ///
    /// - `Mem` (`SFILTER_unpackmtfinit`): the frame count (`w0c`) and the version; a fresh
    ///   decoder whose whole-init flag is set, codec 0 below version 3 and 1 from there, fed the
    ///   whole sample (`w00`, `count * 4` bytes, `count` frames).
    /// - `Loop` (`SFILTER_unpackmtlfinit`): the loop data (`w04`), the loop start (`w10`) and end
    ///   (`w14`); a fresh decoder whose whole-init flag is set (codec version 1: no `SetMode`),
    ///   fed the sample (`w00`) up to the loop start.
    /// - `Stream` (`SFILTER_unpackmtpfinit`): the packet player instance of the voice's master
    ///   channel (`SNDSTRM_FindByChannel`), the voice's sub-voice index, no block, no position,
    ///   the version, the frame count (`w0c`) and a fresh decoder with nothing to release.
    pub fn start(c: &mut Cpu, kind: Variant, p: &DecoderParams) -> R<Self> {
        let mut utk = Utk::new();
        let whole_init = |utk: &mut Utk| {
            let state = UtkState {
                do_whole_init: 1,
                ..utk.get_state()
            };
            utk.set_state(state);
        };
        let kind = match kind {
            Variant::Mem => {
                let total = p.w0c;
                let version = p.version;
                whole_init(&mut utk);
                utk.set_mode(((version as i32) >= 3) as u32);
                utk.set_input(c, p.w00, total << 2, total);
                UtkKind::Mem(MemState {
                    total,
                    pos: 0,
                    version,
                })
            }
            Variant::Loop => {
                let st = LoopState {
                    pos: 0,
                    loop_start: p.w10,
                    loop_end: p.w14,
                    data: p.w04,
                };
                whole_init(&mut utk);
                utk.set_input(c, p.w00, st.loop_start << 2, st.loop_start);
                UtkKind::Loop(st)
            }
            Variant::Stream => {
                let master = super::mixer::voice_get_master_channel(c, p.voice);
                let handle = super::stream::packets::find_by_channel(c, master)?;
                let channel = super::mixer::voice_get_sub_index(c, p.voice) as u8;
                UtkKind::Stream(StreamState {
                    psample: 0,
                    total: p.w0c,
                    handle,
                    prev: 0,
                    current: 0,
                    version: p.version,
                    channel,
                })
            }
        };
        Ok(UtkVoice { utk, kind })
    }

    /// The node's process function: `n` samples into `b` (the C++ fourth argument). A decoder
    /// has no upstream and ignores `a`.
    ///
    /// - `Mem` (`SND_DecUtk_DecodeMem` 0x3c9360, `SFILTER_unpackmtf`): decode up to `n` samples
    ///   and zero the rest of the request when the sound ends inside it. 1, or -1 once the whole
    ///   sound was handed out before the call.
    /// - `Loop` (`SND_DecUtk_DecodeLoop` 0x3c9520, `SFILTER_unpackmtlf`): whenever the decoder
    ///   runs out before the request is met the position goes back to the loop start, the
    ///   decoder state is reset (`{0, 0, 1}`) and the loop's `end - start + 1` samples are fed
    ///   again. 1.
    /// - `Stream` (`SND_DecUtk_DecodeStream` 0x3c96f0, `SFILTER_unpackmtpf`): release the
    ///   samples consumed by the last call to the stream (`SNDSTRM_ReleaseBytes`), then decode,
    ///   each time the decoder runs dry popping the next block (`SNDSTRM_PopBlock`) and
    ///   restarting the decoder on it; when the stream ends the rest of the output is cleared
    ///   (only if something was decoded since the last release). The number of samples decoded.
    pub fn process(
        &mut self,
        c: &mut Cpu,
        _g: &mut Graph,
        _inputs: [Option<NodeId>; 2],
        n: u32,
        _a: &mut Buf,
        b: &mut Buf,
    ) -> R<i32> {
        let utk = &mut self.utk;
        match &mut self.kind {
            UtkKind::Mem(st) => Ok(decode_mem(c, utk, st, n, b)),
            UtkKind::Loop(st) => Ok(decode_loop(c, utk, st, n, b)),
            UtkKind::Stream(st) => decode_stream(c, utk, st, n, b),
        }
    }

    /// The get-position function (`SFILTER_unpackgetframemtf` 0x3c9358,
    /// `SFILTER_unpackgetframemtlf` 0x3c9518): the samples handed out (`Mem`) or the sample
    /// position (`Loop`). The stream decoder registers none (the voice's get-frame slot stays 0
    /// and `SND_EeVoiceGetPosition` answers -1): -1.
    pub fn position(&self, _c: &mut Cpu) -> R<u32> {
        Ok(match self.kind {
            UtkKind::Mem(st) => st.pos,
            UtkKind::Loop(st) => st.pos,
            UtkKind::Stream(_) => u32::MAX,
        })
    }
}

/// `SND_DecUtk_DecodeMem` (see [`UtkVoice::process`]).
fn decode_mem(c: &mut Cpu, utk: &mut Utk, st: &mut MemState, n: u32, b: &mut Buf) -> i32 {
    if st.pos >= st.total {
        return -1;
    }
    let k = utk.decode(c, b, n);
    st.pos = st.pos.wrapping_add(k);
    if (k as i32) < (n as i32) {
        b[k as usize..n as usize].fill(FpuF32::ZERO);
    }
    1
}

/// `SND_DecUtk_DecodeLoop` (see [`UtkVoice::process`]).
fn decode_loop(c: &mut Cpu, utk: &mut Utk, st: &mut LoopState, n: u32, b: &mut Buf) -> i32 {
    let mut cursor = 0usize;
    let mut n = n as i32;
    if n > 0 {
        loop {
            let k = utk.decode(c, &mut b[cursor..], n as u32) as i32;
            cursor += k as usize;
            n = n.wrapping_sub(k);
            st.pos = st.pos.wrapping_add(k as u32);
            if k < n {
                st.pos = st.loop_start;
                utk.set_state(UtkState {
                    shiftreg: 0,
                    bufframes: 0,
                    do_whole_init: 1,
                });
                let count = st.loop_end.wrapping_sub(st.loop_start).wrapping_add(1);
                utk.set_input(c, st.data, count << 2, count);
            }
            if n <= 0 {
                break;
            }
        }
    }
    1
}

/// Restart the decoder on a freshly popped block: its state with the whole-init flag set when
/// `first` (the block starts a sound; from codec 3 up the buffered frames are dropped then too)
/// and cleared otherwise, then the codec mode (0 below version 3, 1 from it).
fn restart(utk: &mut Utk, first: bool, from_v3: bool) {
    let cur = utk.get_state();
    utk.set_state(UtkState {
        shiftreg: cur.shiftreg,
        bufframes: if first && from_v3 { 0 } else { cur.bufframes },
        do_whole_init: first as u32,
    });
    utk.set_mode(from_v3 as u32);
}

/// `SND_DecUtk_DecodeStream` (see [`UtkVoice::process`]).
fn decode_stream(c: &mut Cpu, utk: &mut Utk, st: &mut StreamState, n: u32, b: &mut Buf) -> R<i32> {
    if st.prev != 0 {
        super::stream::packets::release_bytes(c, st.handle, st.channel as u32, st.prev);
        st.prev = 0;
    }
    let mut n = n as i32;
    let mut total: u32 = 0;
    let mut cursor = 0usize;
    while n > 0 {
        let got = utk.decode(c, &mut b[cursor..], n as u32) as i32;
        cursor += got as usize;
        st.current = st.current.wrapping_add(got as u16);
        total = total.wrapping_add(got as u32);
        st.prev = st.prev.wrapping_add(got as u32);
        let dry = got < n;
        n = n.wrapping_sub(got);
        if !dry {
            continue;
        }
        // PopBlock's frame count and "continued" flag: the current count and 0 when there is
        // no block.
        let (block, frames, last) =
            match super::stream::packets::pop_block(c, st.handle, st.channel as u32) {
                Some(b) => (b.samples, b.frames as u32, b.flag_word()),
                None => (0, st.total, 0),
            };
        st.total = frames;
        st.psample = block;
        if block == 0 {
            if n > 0 && st.prev != 0 {
                b[cursor..cursor + n as usize].fill(FpuF32::ZERO);
            }
            st.total = 0;
            n = 0;
            continue;
        }
        st.current = 0;
        let from_v3 = (st.version as i32) >= 3;
        restart(utk, last == 0, from_v3);
        utk.set_input(c, block.wrapping_add(1), frames << 2, frames);
    }
    Ok(total as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: u32 = 0x0010_0000;

    fn f(x: f32) -> FpuF32 {
        FpuF32::from_f32(x)
    }

    fn with_masks(c: &mut Cpu) {
        for n in 0..10u32 {
            c.bus.write32(UTK_BIT_MASKS + 4 * n, (1u32 << n) - 1);
        }
    }

    #[test]
    fn bit_reader_takes_the_next_byte_below_eight_bits() {
        let mut c = Cpu::detached();
        with_masks(&mut c);
        for (i, b) in [0xacu8, 0xff, 0x0f].into_iter().enumerate() {
            c.bus.write8(AT + i as u32, b);
        }
        let mut u = Utk::new();
        let src = &mut Source::new(&mut c);
        u.parse_header(src, AT, 0);
        assert_eq!((u.shiftreg, u.bitcount, u.dataptr), (0xac, 8, AT + 1));
        assert_eq!(u.read_bits(src, 3), 0b100);
        assert_eq!((u.shiftreg, u.bitcount, u.dataptr), (0x1ff5, 13, AT + 2));
        assert_eq!(u.read_bits(src, 8), 0xf5);
        assert_eq!((u.shiftreg, u.bitcount, u.dataptr), (0x1ff, 13, AT + 3));
    }

    #[test]
    fn state_round_trips_and_reset_clears_the_input() {
        let mut u = Utk::new();
        assert_eq!(u.codec_version, 1);
        let s = UtkState {
            shiftreg: 0x55,
            bufframes: 17,
            do_whole_init: 1,
        };
        u.set_state(s);
        assert_eq!(u.get_state(), s);
        u.remaining = 3;
        u.set_mode(0);
        u.reset();
        assert_eq!((u.remaining, u.codec_version, u.bufframes), (0, 1, 0));
    }

    #[test]
    fn set_input_refuses_a_busy_decoder_and_skips_the_codec1_marker() {
        let mut c = Cpu::detached();
        c.bus.write8(AT, 0xee);
        c.bus.write8(AT + 1, 0x42);
        let mut u = Utk::new();
        assert_eq!(u.set_input(&mut c, 0, 4, 1), u32::MAX);
        assert_eq!(u.set_input(&mut c, AT, 8, 2), 0);
        assert_eq!(
            (u.has_pcm, u.shiftreg, u.dataptr, u.remaining),
            (1, 0x42, AT + 2, 2)
        );
        assert_eq!(u.set_input(&mut c, AT, 8, 2), u32::MAX);
    }

    #[test]
    fn impulse_through_the_synthesis_filter_decays_geometrically() {
        let mut a = [FpuF32::ZERO; LPC_ORDER];
        a[0] = f(0.5);
        let mut hist = [FpuF32::ZERO; LPC_ORDER];
        let mut x = [FpuF32::ZERO; 2 * LPC_ORDER];
        x[0] = FpuF32::ONE;
        lpc_filter(2, &a, &mut hist, &mut x);
        for (n, y) in x.iter().enumerate() {
            assert_eq!(*y, f(0.5f32.powi(n as i32)), "sample {n}");
        }
        assert_eq!(hist[0], f(0.5f32.powi(23)));
        assert_eq!(hist[11], f(0.5f32.powi(12)));
    }

    #[test]
    fn one_reflection_coefficient_is_one_tap() {
        let mut rc = [FpuF32::ZERO; LPC_ORDER];
        rc[0] = f(0.25);
        let lpc = rc_to_lpc(&rc);
        assert_eq!(lpc[0], f(-0.25));
    }

    #[test]
    fn unvoiced_excitation_reads_two_bit_codes() {
        let mut c = Cpu::detached();
        for i in 0..64 {
            c.bus.write8(AT + i, 0xff);
        }
        let mut u = Utk::new();
        let src = &mut Source::new(&mut c);
        u.start_reader(src, AT);
        let mut exc = [FpuF32::ZERO; EXC];
        u.decode_excitation(src, false, &mut exc, EXC_START, 1);
        assert!(exc[..EXC_START].iter().all(|v| *v == FpuF32::ZERO));
        assert!(
            exc[EXC_START..EXC_START + SUBFRAME as usize]
                .iter()
                .all(|v| *v == f(2.0))
        );
        // 108 two-bit codes: 27 bytes taken after the first.
        assert_eq!(u.dataptr, AT + 1 + 27);
    }

    #[test]
    fn interpolation_of_a_constant_uses_the_three_taps() {
        let mut exc = [FpuF32::ZERO; EXC];
        for i in (5..113).step_by(2) {
            exc[i] = FpuF32::ONE;
        }
        interpolate(&mut exc, 6);
        let two = FpuF32::ONE + FpuF32::ONE;
        let full =
            two * FpuF32(0x3f18_ee49) + two * FpuF32(0xbdea_aefb) + two * FpuF32(0x3c93_b945);
        assert_eq!(exc[16], full);
        // The first gap's left neighbours at -3 and -5 are zero guard samples.
        let one = FpuF32::ZERO + FpuF32::ONE;
        let edge =
            two * FpuF32(0x3f18_ee49) + one * FpuF32(0xbdea_aefb) + one * FpuF32(0x3c93_b945);
        assert_eq!(exc[6], edge);
    }

    #[test]
    fn codec1_header_applies_the_pcm_patch_and_restarts_the_reader() {
        let mut c = Cpu::detached();
        let ptr = AT + 1;
        // start 2, count 2 (big-endian), samples 0x0102 and -2, then the 0xee tag and a byte.
        let bytes = [0x00u8, 0x02, 0x00, 0x02, 0x01, 0x02, 0xff, 0xfe, 0xee, 0x5a];
        for (i, b) in bytes.into_iter().enumerate() {
            c.bus.write8(AT + i as u32, b);
        }
        let mut u = Utk::new();
        u.dataptr = ptr;
        u.has_pcm = 1;
        u.frame_header(&mut Source::new(&mut c));
        assert_eq!(u.f[DATA + 2], FpuF32::from_i32(258));
        assert_eq!(u.f[DATA + 3], FpuF32::from_i32(-2));
        assert_eq!((u.offset, u.rawframes), (2, 2));
        assert_eq!(u.src, AT + 8);
        assert_eq!(u.has_pcm, 1);
        assert_eq!((u.shiftreg, u.bitcount, u.dataptr), (0x5a, 8, AT + 10));
    }

    #[test]
    fn decode_hands_out_the_buffered_frame_first() {
        let mut c = Cpu::detached();
        let mut u = Utk::new();
        for i in 0..FRAME as usize {
            u.f[DATA + i] = FpuF32::from_i32(i as i32);
        }
        u.bufframes = 10;
        u.remaining = 5;
        let mut out = [FpuF32::ZERO; 8];
        assert_eq!(u.decode(&mut c, &mut out, 8), 5);
        assert_eq!(out[0], FpuF32::from_i32(422));
        assert_eq!(out[4], FpuF32::from_i32(426));
        assert_eq!(out[5], FpuF32::ZERO);
        assert_eq!((u.bufframes, u.remaining), (5, 0));
        assert_eq!(u.decode(&mut c, &mut out, 8), 0);
    }

    #[test]
    fn input_in_an_owned_ring_is_read_from_the_ring() {
        use crate::ea_stream::ring;
        use crate::ea_stream::state::{StreamFile, files};
        let mut c = Cpu::detached();
        with_masks(&mut c);
        let f = StreamFile::new(AT, 0x4000, 4, 1, 1);
        let start = f.actual_buffer_start;
        files(&mut c).insert(f);
        ring::own(&mut c, AT);
        let at = start + 0x23;
        let bytes: Vec<u8> = (0..300u32).map(|i| (i * 7 + 3) as u8).collect();
        ring::write_bytes(&mut c, at, &[0xee]);
        ring::write_bytes(&mut c, at + 1, &bytes);
        let mut u = Utk::new();
        assert_eq!(u.set_input(&mut c, at, 8, 2), 0);
        assert_eq!((u.has_pcm, u.shiftreg, u.dataptr), (1, 3, at + 2));
        // Byte after byte through the bit reader, across window refills.
        let src = &mut Source::new(&mut c);
        for (i, b) in bytes.iter().enumerate() {
            assert_eq!(u.read_bits(src, 8), *b as u32, "byte {i}");
        }
        assert_eq!(c.bus.read8(at), 0, "the guest bytes are not read");
    }
}
