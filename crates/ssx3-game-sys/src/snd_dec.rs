//! The SND library's sample decoders as typed Rust: EA MicroTalk (UTK), EA-XA ADPCM and the two
//! stream decoders that drive them (`SND_DecUtk_*`, `SND_DecEaxa_*`), plus the allocator
//! thunks the decoders use.
//!
//! Codec state keeps its guest address and layout. MicroTalk uses a bit reader, gains,
//! filter coefficients, 324 history samples and a 432-sample frame followed by the
//! `CMTBLKDecf` fields at 0xd44. EA-XA has a 28-sample tail and an embedded predictor
//! at 0x94. Arena allocations keep their typed decoder between calls. Other callers
//! use the same code on a temporary view of the guest block.
//!
//! Helpers called through guest ports see the current state and the original guest
//! addresses. Buffers passed by address (excitation scratch, saved state and output
//! cursor) are lent below `sp` for the duration of the call. Private temporaries such
//! as the frame's coefficient deltas stay in Rust. Copies and clears are local because
//! the callers only use the decoder's return value.
//!
//! Float arithmetic is the PS2 FPU's (`FpuF32`: truncating, no NaN/inf, flushed denormals): the
//! samples reach guest memory. The LPC filter uses these operations independently of the
//! renderer's `SSX3_FAST_MATH` option.
//!
//! Not reproduced on purpose: cycle charges, event delivery at the loops' back edges, the stack
//! frames and the scratch registers of the old bodies. The callee-saved `f20`/`f21` that
//! `SND_UtkDecodeFrame` saved and restored are saved and restored (its callees clobber them); the
//! floating-point registers `SND_UtkLpcFilter` leaves behind (`f0`..`f23`, `f30`, `f31`, the
//! accumulator) are left as the old body leaves them.

use crate::abi::{arg, ret, set_ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use crate::snd_ee::{Scratch, Words, native_port, scratch_base};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::{Bus, Cpu, guest_struct::GuestField};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. ----------------------------------------------------

/// The decoder library's allocator and deallocator function pointers (`CODANew`, `CODADelete`).
const CODA_NEW: u32 = 0x0051_7604;
const CODA_DELETE: u32 = 0x0051_7608;

const UTK_SET_INPUT: u32 = 0x003c_dde8;
#[cfg(test)]
const UTK_PARSE_HEADER: u32 = 0x003c_d6f0;
const UTK_LPC_FILTER: u32 = 0x003c_e410;
const EAXA_SET_INPUT: u32 = 0x003c_cf60;
const PCM16_TO_FLOAT: u32 = 0x003c_9e50;
const UTK_READ_BITS: u32 = 0x003c_d1f8;
const UTK_SKIP_BITS: u32 = 0x003c_d260;
const UTK_DECODE_EXCITATION: u32 = 0x003c_d2b0;
const UTK_INTERPOLATE: u32 = 0x003c_d518;
const UTK_SYNTHESIZE: u32 = 0x003c_d690;
const UTK_RC_TO_LPC: u32 = 0x003c_d590;
const UTK_DECODE: u32 = 0x003c_de68;
const UTK_DECODE_FRAME: u32 = 0x003c_d878;
const UTK_SET_STATE: u32 = 0x003c_e0b8;
const UTK_GET_STATE: u32 = 0x003c_e078;
const UTK_SET_MODE: u32 = 0x003c_e0d8;
const UTK_MEM_DECODE: u32 = 0x003c_9360;
const UTK_LOOP_DECODE: u32 = 0x003c_9520;
const UTK_STREAM_DECODE: u32 = 0x003c_96f0;
const EAXA_DECODE: u32 = 0x003c_cf90;
const EAXA_DECODE_BLOCKS: u32 = 0x003c_ca08;
const EAXA_DECODE_RAW: u32 = 0x003c_c938;
const EAXA_GET_HISTORY: u32 = 0x003c_d138;
const EAXA_SET_HISTORY: u32 = 0x003c_d190;
const EAXA_LOOP_DECODE: u32 = 0x003c_a0b8;
const EAXA_STREAM_DECODE: u32 = 0x003c_a460;
#[cfg(test)]
const PCM16_SCALAR: u32 = 0x003c_9da0;

// --- Tables in the game image. -------------------------------------------------------------

/// The bit reader's `(1 << n) - 1` masks.
const UTK_BIT_MASKS: u32 = 0x0044_e8c0;
/// The MicroTalk reflection-coefficient quantiser (`coeff_table`).
const RC_TABLE: u32 = 0x0044_e8e8;
/// The EA-XA predictor coefficients (`c0[p]` at `+4 p`, `c1[p]` at `+0x10 + 4 p`).
const EAXA_COEFS: u32 = 0x0044_e8a0;
/// The Huffman symbol table `u8[state][256]` and the code table `{next, bits, value}[sym]`.
const UTK_SYMBOLS: u32 = 0x0044_e9e8;
const UTK_CODES: u32 = 0x0044_ebe8;

mod utk {
    pub const COEFF: u32 = 0x114;
    pub const OUTPUT: u32 = 0x144;
    pub const DATA: u32 = 0x684;
    pub const FRAME: u32 = 432;
    pub const SUBFRAME: u32 = 108;
}

// Utk gives the embedded UtkDecoder record a guest object identity.
// The arena owns the whole record. Unadopted blocks use the same layout
// for a short-lived view, retaining the original bytes for write-back.
ssx3_ee_rt::guest_struct! {
    struct Utk: 0xd68 {
        0 => decoder: UtkDecoder,
    }
}

ssx3_ee_rt::guest_record! {
    /// The private MicroTalk decoder. Input and output are guest cursors.
    struct UtkDecoder: 0xd68 {
        0 => ptr: u32,
        4 => shift: u32,
        8 => bits: u32,
        0xc => mode: u32,
        0x10 => threshold: u32,
        0x14 => gains: [u32; 64],
        0x114 => coeff: [u32; 12],
        0x144 => output: [u32; 12],
        0x174 => /// The adaptive codebook (324 words) followed by the decoded frame (432).
        samples: [u32; 756],
        0xd44 => buffered: u32,
        0xd48 => src: u32,
        0xd4c => dst: u32,
        0xd50 => raw_frames: u16,
        0xd52 => offset: u16,
        0xd54 => remaining: u32,
        0xd58 => size: u32,
        0xd5c => whole: u32,
        0xd60 => patch: u32,
        0xd64 => version: u32,
    }
}

fn feed_utk(c: &mut Cpu, decoder: u32, data: u32, count: u32) -> R<u32> {
    call_utk_set_input(c, decoder, data, count << 2, count)
}

fn release_utk(c: &mut Cpu, decoder: u32) {
    if c.live_object::<Utk>(decoder).is_some() {
        c.release_object(decoder);
    }
}

fn native_utk_helpers() -> bool {
    native_port!(UTK_READ_BITS, a_utk_read_bits)
        && native_port!(UTK_SKIP_BITS, a_utk_skip_bits)
        && native_port!(UTK_DECODE_EXCITATION, a_utk_decode_excitation)
        && native_port!(UTK_INTERPOLATE, a_utk_interpolate)
        && native_port!(UTK_SYNTHESIZE, a_utk_synthesize)
        && native_port!(UTK_RC_TO_LPC, a_utk_rc_to_lpc)
        && native_port!(UTK_LPC_FILTER, a_utk_lpc_filter)
}

// Live decoders borrow the bus for the entire kernel. At guest entry
// points the helper calls themselves are observable, even when none is
// replaced. Use the same kernel with the real ports and guest scratch.
trait DecoderIo {
    fn bus(&mut self) -> &mut Bus;
    fn ports(&mut self) -> Option<Ports<'_>>;
}

impl DecoderIo for Bus {
    fn bus(&mut self) -> &mut Bus {
        self
    }
    fn ports(&mut self) -> Option<Ports<'_>> {
        None
    }
}

struct Ports<'a> {
    c: &'a mut Cpu,
    at: u32,
    exc: u32,
}

impl DecoderIo for Ports<'_> {
    fn bus(&mut self) -> &mut Bus {
        &mut self.c.bus
    }
    fn ports(&mut self) -> Option<Ports<'_>> {
        Some(Ports {
            c: self.c,
            at: self.at,
            exc: self.exc,
        })
    }
}

impl Ports<'_> {
    // Only called inside lend_whole. Publish the view for the replacement
    // and pick up its changes even if it unwound. Doing this at each bit
    // read is slow, but only happens when a MicroTalk helper is replaced.
    fn call<T, S: DecoderView>(
        &mut self,
        state: &mut S,
        f: impl FnOnce(&mut Cpu, u32) -> R<T>,
    ) -> R<T> {
        state.save(&mut self.c.bus, self.at);
        let r = f(self.c, self.at);
        *state = S::load(&mut self.c.bus, self.at);
        r
    }
}

fn with_utk<T>(c: &mut Cpu, at: u32, f: impl FnOnce(&mut Bus, &mut UtkDecoder) -> T) -> T {
    c.with_live::<Utk, _>(at, |bus, live| {
        UtkDecoder::view(bus, at, live.map(|u| &mut u.decoder), f)
    })
}

fn with_utk_ports<T>(
    c: &mut Cpu,
    at: u32,
    exc: u32,
    f: impl FnOnce(&mut Ports<'_>, &mut UtkDecoder) -> T,
) -> T {
    crate::snd_ee::lend_mix_buffers(c, &[at], |c| {
        UtkDecoder::view(&mut Ports { c, at, exc }, at, None, f)
    })
}

// Guest-only entries can be handed just the inner reader or predictor.
// Keep their helper calls observable, writing only changed bytes before
// each call. Adopted records skip the temporary and the byte comparison.
trait DecoderView: GuestField {
    fn original(&self) -> &[u8];

    fn load(bus: &mut Bus, at: u32) -> Self {
        Self::from_le(&bus.read_bytes(at, Self::SIZE))
    }

    // A decoder view can cover more than the reader passed to a leaf
    // entry. Do not write untouched bytes over a neighbouring buffer.
    fn save(&self, bus: &mut Bus, at: u32) {
        let mut bytes = self.original().to_vec();
        self.to_le(&mut bytes);
        for (i, byte) in bytes.into_iter().enumerate() {
            if self.original()[i] != byte {
                bus.write8(at.wrapping_add(i as u32), byte);
            }
        }
    }

    #[inline]
    fn view<I: DecoderIo, T>(
        io: &mut I,
        at: u32,
        live: Option<&mut Self>,
        f: impl FnOnce(&mut I, &mut Self) -> T,
    ) -> T {
        if let Some(u) = live {
            return f(io, u);
        }
        let mut state = Self::load(io.bus(), at);
        let r = f(io, &mut state);
        state.save(io.bus(), at);
        r
    }
}
impl DecoderView for UtkDecoder {
    fn original(&self) -> &[u8] {
        &self.raw
    }
}

impl UtkDecoder {
    #[inline]
    fn bits(&mut self, io: &mut impl DecoderIo, n: u32) -> R<u32> {
        if let Some(mut p) = io.ports() {
            return p.call(self, |c, u| call_utk_read_bits(c, u, n));
        }
        Ok(self.read(io.bus(), n))
    }

    #[inline]
    fn discard(&mut self, io: &mut impl DecoderIo, n: u32) -> R<()> {
        if let Some(mut p) = io.ports() {
            p.call(self, |c, u| call_utk_skip_bits(c, u, n))?;
        } else {
            self.skip(io.bus(), n);
        }
        Ok(())
    }

    #[inline]
    fn skip(&mut self, bus: &mut Bus, n: u32) {
        self.shift >>= n & 31;
        self.bits = self.bits.wrapping_sub(n);
        if (self.bits as i32) < 8 {
            self.shift |= (bus.read8(self.ptr) as u32) << (self.bits & 31);
            self.ptr = self.ptr.wrapping_add(1);
            self.bits = self.bits.wrapping_add(8);
        }
    }

    #[inline]
    fn read(&mut self, bus: &mut Bus, n: u32) -> u32 {
        let value = self.shift & bus.read32(UTK_BIT_MASKS.wrapping_add(n << 2));
        self.skip(bus, n);
        value
    }

    fn start(&mut self, io: &mut impl DecoderIo, data: u32, whole: u32) -> R<()> {
        self.ptr = data.wrapping_add(1);
        self.shift = io.bus().read8(data) as u32;
        self.bits = 8;
        if whole != 0 {
            self.mode = self.bits(io, 1)?;
            self.threshold = 32u32.wrapping_sub(self.bits(io, 4)?);
            let mut gain = utof(self.bits(io, 4)?.wrapping_add(1)) * FpuF32(0x4100_0000);
            self.gains[0] = gain.0;
            let ratio = utof(self.bits(io, 6)?) * FpuF32(0x3a83_126f) + FpuF32(0x3f85_1eb8);

            for g in &mut self.gains[1..] {
                gain = gain * ratio;
                *g = gain.0;
            }
            self.coeff.fill(0);
            self.output.fill(0);
            self.samples[..324].fill(0);
        }
        Ok(())
    }

    fn feed(&mut self, bus: &mut Bus, data: u32, size: u32, count: u32) -> Option<u32> {
        if self.remaining != 0 {
            return None;
        }
        self.remaining = count;
        self.size = size;
        self.buffered = 0;
        self.src = data;
        let marked = self.version == 1;
        if marked {
            self.patch = u32::from(bus.read8(data) == 0xee);
        }
        Some(data.wrapping_add(u32::from(marked)))
    }

    fn excitation(
        &mut self,
        io: &mut impl DecoderIo,
        voiced: bool,
        dst: &mut [u32],
        stride: usize,
    ) -> R<()> {
        if !voiced {
            for v in dst.iter_mut().step_by(stride) {
                let (sample, skip) = match self.shift & 3 {
                    1 => (0xc000_0000, 2),
                    3 => (0x4000_0000, 2),
                    _ => (0, 1),
                };
                *v = sample;
                self.discard(io, skip)?;
            }
            return Ok(());
        }
        let mut state = 0;
        let mut pos = 0;
        while pos < dst.len() {
            let sym = io.bus().read8(
                UTK_SYMBOLS
                    .wrapping_add(state << 8)
                    .wrapping_add(self.shift & 255),
            );
            let entry = UTK_CODES + u32::from(sym) * 12;
            let bits = io.bus().read32(entry + 4);
            state = io.bus().read32(entry);
            self.discard(io, bits)?;
            dst[pos] = match sym {
                0 | 1 => {
                    let mut magnitude = 7i32;
                    while self.bits(io, 1)? == 1 {
                        magnitude = magnitude.wrapping_add(1);
                    }
                    let signed = if self.bits(io, 1)? == 1 {
                        magnitude
                    } else {
                        magnitude.wrapping_neg()
                    };
                    FpuF32::from_i32(signed).0
                }
                2 | 3 => {
                    // The excitation starts cleared. Clip the run at the subframe boundary.
                    pos += (self.bits(io, 6)? as usize + 7) * stride;
                    continue;
                }
                _ => io.bus().read32(entry + 8),
            };
            pos += stride;
        }
        Ok(())
    }

    fn subframe(&mut self, io: &mut impl DecoderIo, voiced: bool, i: usize) -> R<()> {
        let lag = self.bits(io, 8)? as usize;
        let pitch = utof(self.bits(io, 4)?) * FpuF32(0x3d88_8889);
        let gain = self.bits(io, 6)? as usize;
        let mut fixed = FpuF32(self.gains[gain]);
        let mut exc = [0u32; 118];
        let (align, stride, interpolate) = if self.mode == 0 {
            (0, 1, false)
        } else {
            (self.bits(io, 1)? as usize, 2, self.bits(io, 1)? == 0)
        };
        if let Some(mut p) = io.ports() {
            let base = p.exc;
            p.call(self, |c, u| {
                call_utk_decode_excitation(
                    c,
                    u,
                    voiced as u32,
                    base + 4 * (5 + align as u32),
                    stride,
                )?;
                if interpolate {
                    for i in 0..5 {
                        ww(c, base + 4 * i, 0);
                        ww(c, base + 4 * (113 + i), 0);
                    }
                    call_utk_interpolate(c, base + 4 * (6 - align as u32))?;
                }
                for j in 5..113 {
                    if stride == 1 || interpolate || (j - 5) % 2 == align {
                        exc[j] = rw(c, base + 4 * j as u32);
                    }
                }
                Ok(())
            })?;
        } else {
            self.excitation(io, voiced, &mut exc[5 + align..113], stride as usize)?;
            if interpolate {
                for j in (6usize - align..113).step_by(2) {
                    exc[j] = interpolated(|k| FpuF32(exc[j.wrapping_add_signed(k as isize)])).0;
                }
            }
        }
        if interpolate {
            fixed = fixed * FpuF32(0x3f00_0000);
        }

        // The pitch source can straddle history and this frame's earlier subframes.
        // Even lag 0 ends immediately before the first sample we are producing.
        let (past, rest) = self.samples.split_at_mut(324 + i * 108);
        let mut edge: [u32; 147];
        let src = if let Some(start) = past.len().checked_sub(108 + lag) {
            &past[start..start + 108]
        } else {
            // First subframe, lag 217..255. The guest reads up to 39
            // words before history, reaching the end of the gain table.
            edge = [0; 147];
            edge[..15].copy_from_slice(&self.gains[49..]);
            edge[15..27].copy_from_slice(&self.coeff);
            edge[27..39].copy_from_slice(&self.output);
            edge[39..].copy_from_slice(&past[..108]);
            &edge[255 - lag..363 - lag]
        };
        for ((v, &h), &e) in rest[..108].iter_mut().zip(src).zip(&exc[5..113]) {
            *v = (pitch * FpuF32(h) + fixed * FpuF32(e)).0;
        }
        Ok(())
    }

    fn frame(&mut self, io: &mut impl DecoderIo) -> R<()> {
        let mut delta = [FpuF32::ZERO; 12];
        let mut voiced = false;
        for (j, d) in delta.iter_mut().enumerate() {
            let idx = if j < 4 {
                self.bits(io, 6)?
            } else {
                self.bits(io, 5)? + 16
            };
            if j == 0 {
                voiced = (idx as i32) < self.threshold as i32;
            }
            let target = FpuF32(io.bus().read32(RC_TABLE + 4 * idx));
            *d = (target - FpuF32(self.coeff[j])) * FpuF32(0x3e80_0000);
        }
        for i in 0..4 {
            self.subframe(io, voiced, i)?;
        }
        // Carry the excitation before filtering the current frame.
        self.samples.copy_within(432..756, 0);
        let mut y = [FpuF32::ZERO; 24];
        for (slot, &v) in y[..12].iter_mut().rev().zip(&self.output) {
            *slot = FpuF32(v);
        }
        for (start, stop) in [(324, 336), (336, 348), (348, 360), (360, 756)] {
            for (r, d) in self.coeff.iter_mut().zip(delta) {
                *r = (FpuF32(*r) + d).0;
            }
            if let Some(mut p) = io.ports() {
                p.call(self, |c, u| {
                    call_utk_synthesize(c, u, (start - 324) as u32, ((stop - start) / 12) as u32)
                })?;
                continue;
            }
            let a = lpc_taps(&mut self.coeff, |rc, k| FpuF32(rc[k]), |_, _, _| {});
            for chunk in self.samples[start..stop].as_chunks_mut::<12>().0 {
                let x = chunk.map(FpuF32);
                filter_block(&a, &mut y, x);
                for (out, v) in chunk.iter_mut().zip(y.iter()) {
                    *out = v.0;
                }
            }
        }
        if io.ports().is_none() {
            self.output = std::array::from_fn(|k| y[11 - k].0);
        }
        Ok(())
    }

    // A patch is normally entirely inside data. A corrupt extent needs
    // guest addressing, including stores beyond the end of this object.
    fn header(&mut self, bus: &mut Bus, u: u32) -> Option<Resume> {
        let header = self.ptr.wrapping_sub(1);
        self.src = header;
        if self.patch != 0 {
            self.offset = be(bus, header);
            self.raw_frames = be(bus, header.wrapping_add(2));
            let start = self.offset as i16 as usize;
            let count = self.raw_frames as i16 as i32;
            self.src = header.wrapping_add((count as u32) << 1).wrapping_add(4);
            self.ptr = self.src.wrapping_add(1);
            if count > 0 {
                let mut p = header.wrapping_add(4);
                let Some(dst) =
                    self.samples[324..].get_mut(start..start.saturating_add(count as usize))
                else {
                    return Some(Resume::Patch {
                        src: p,
                        dst: u.wrapping_add(utk::DATA).wrapping_add((start as u32) << 2),
                        count: count as u32,
                    });
                };
                for sample in dst {
                    *sample = FpuF32::from_i32(be(bus, p) as i16 as i32).0;
                    p = p.wrapping_add(2);
                }
            }
        }
        self.restart(bus);
        None
    }

    fn restart(&mut self, bus: &mut Bus) {
        self.patch = 0;
        if bus.read8(self.src) == 0xee {
            self.patch = 1;
        }
        self.bits = 8;
        self.shift = bus.read8(self.ptr) as u32;
        self.ptr = self.ptr.wrapping_add(1);
    }
}

mod eaxa {
    pub const BUF: u32 = 0x24;
    pub const COUNT: u32 = 0x94;
    pub const BLOCK: i32 = 28;
    pub const RAW_HEADER: u32 = 0xee;
}

ssx3_ee_rt::guest_record! {
    /// The predictor can also be passed on its own to either block entry.
    struct XaBlock: 0x14 {
        0 => count: u32,
        4 => h1: u32,
        8 => h2: u32,
        0xc => input: u32,
        0x10 => output: u32,
    }
}

ssx3_ee_rt::guest_record! {
    /// The read cursor usually points into samples. A caller can also
    /// supply an external tail, so it remains a guest address.
    struct XaDecoder: 0xa8 {
        4 => pending: u32,
        8 => remaining: u32,
        0xc => size: u32,
        0x10 => read: u32,
        0x24 => samples: [u32;28],
        0x94 => block: XaBlock,
    }
}

ssx3_ee_rt::guest_struct! {
    struct Eaxa: 0xa8 {
        0 => decoder: XaDecoder,
    }
}

impl DecoderView for XaDecoder {
    fn original(&self) -> &[u8] {
        &self.raw
    }
}
impl DecoderView for XaBlock {
    fn original(&self) -> &[u8] {
        &self.raw
    }
}

fn with_xa<T>(c: &mut Cpu, at: u32, f: impl FnOnce(&mut Bus, &mut XaDecoder) -> T) -> T {
    c.with_live::<Eaxa, _>(at, |bus, live| {
        XaDecoder::view(bus, at, live.map(|v| &mut v.decoder), f)
    })
}

// At either standalone block entry the operand is the 20-byte
// predictor. It need not have an enclosing decoder at all.
fn with_xa_block<T>(c: &mut Cpu, at: u32, f: impl FnOnce(&mut Ports<'_>, &mut XaBlock) -> T) -> T {
    crate::snd_ee::lend_mix_buffers(c, &[at], |c| {
        XaBlock::view(&mut Ports { c, at, exc: 0 }, at, None, f)
    })
}

fn release_xa(c: &mut Cpu, decoder: u32) {
    if c.live_object::<Eaxa>(decoder).is_some() {
        c.release_object(decoder);
    }
}

fn feed_xa(c: &mut Cpu, decoder: u32, data: u32, count: u32) -> R<u32> {
    call_eaxa_set_input(c, decoder, data, count << 2, count)
}

fn free_xa_node(c: &mut Cpu, d: u32) -> R<Option<u32>> {
    let decoder = rw(c, d.wrapping_add(DX_DECODER));
    if decoder == 0 {
        return Ok(None);
    }
    release_xa(c, decoder);
    Ok(Some(call_eaxa_free(c, decoder, 0, 0, 0)?))
}

// --- Helpers. ------------------------------------------------------------------------------

#[inline]
fn rw(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

#[inline]
fn ww(c: &mut Cpu, a: u32, v: u32) {
    c.bus.write32(a, v)
}

#[inline]
fn rb(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read8(a) as u32
}

#[inline]
fn rf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

#[inline]
fn wf(c: &mut Cpu, a: u32, v: FpuF32) {
    c.bus.write32(a, v.0)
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

// --- Small accessors. ----------------------------------------------------------------------

/// `void SND_UtkSetState(Utk *self, UtkState *s)` (0x3ce0b8): restore the resumable state
/// `{shiftreg, bufframes, doWholeInit}` that `SND_UtkGetState` returns.
pub fn utk_set_state(c: &mut Cpu, this: u32, state: u32) {
    let shift = rw(c, state);
    let whole = rw(c, state.wrapping_add(8));
    let buffered = rw(c, state.wrapping_add(4));
    with_utk(c, this, |_, u| {
        u.shift = shift;
        u.whole = whole;
        u.buffered = buffered;
    });
}

/// `void SND_UtkSetMode(Utk *self, int version)` (0x3ce0d8): the codec version.
pub fn utk_set_mode(c: &mut Cpu, this: u32, version: u32) {
    with_utk(c, this, |_, u| u.version = version);
}

/// `void SND_EaxaSetHistory(Eaxa *self, float h[2])` (0x3cd190): the predictor history
/// (`xap.sample1`, `xap.sample2`).
pub fn eaxa_set_history(c: &mut Cpu, this: u32, h: u32) {
    with_xa(c, this, |bus, x| {
        x.block.h1 = bus.read32(h);
        x.block.h2 = bus.read32(h.wrapping_add(4));
    });
}

/// `int SND_EaxaSetInput(Eaxa *self, u8 *data, int size, int count)` (0x3ccf60): attach a block
/// to an idle decoder; -1 for no data or while it still has samples left.
pub fn eaxa_set_input(c: &mut Cpu, this: u32, data: u32, size: u32, count: u32) -> u32 {
    if data == 0 {
        return u32::MAX;
    }
    with_xa(c, this, |_, x| {
        if x.remaining != 0 {
            return u32::MAX;
        }
        x.block.input = data;
        x.remaining = count;
        x.size = size;
        0
    })
}

// --- Allocator thunks. ---------------------------------------------------------------------

/// `void *SND_DecAllocThunk(...)` (0x3c7cc0, `SNDI_New`): `SND_MemAlloc` with the arguments as
/// they came.
pub fn dec_alloc_thunk(c: &mut Cpu, a0: u32, _a1: u32, _a2: u32, _a3: u32) -> R<u32> {
    crate::snd_memory::call_mem_alloc(c, a0)
}

/// `void SND_DecFreeThunk(...)` (0x3c7ce0, `SNDI_Delete`): `SND_MemFree` with the arguments as
/// they came.
pub fn dec_free_thunk(c: &mut Cpu, a0: u32, _a1: u32, _a2: u32, _a3: u32) -> R<u32> {
    crate::snd_memory::call_mem_free(c, a0)
}

/// `void *SND_UtkAlloc(...)` (0x3cd1a8, `CMTBLKDecf_operator_new`): the decoder library's
/// allocator (`CODANew`), called with the arguments as they came.
pub fn utk_alloc(c: &mut Cpu, a0: u32, a1: u32, a2: u32, a3: u32) -> R<u32> {
    let f = rw(c, CODA_NEW);
    gcall(c, f, [a0, a1, a2, a3])
}

/// `void SND_UtkFree(...)` (0x3cd1d0, `CMTBLKDecf_operator_delete`): the decoder library's
/// deallocator (`CODADelete`), called with the arguments as they came.
pub fn utk_free(c: &mut Cpu, a0: u32, a1: u32, a2: u32, a3: u32) -> R<u32> {
    release_utk(c, a0);
    let f = rw(c, CODA_DELETE);
    gcall(c, f, [a0, a1, a2, a3])
}

/// `void SND_DecUtk_Free(DecUtk *self)` (0x3c93f8, `SFILTER_unpackmtfrestore`): destroy the
/// decoder at `+0x28` when there is one. The result is the deallocator's (`None`: not called).
pub fn dec_utk_free(c: &mut Cpu, this: u32) -> R<Option<u32>> {
    let decoder = rw(c, this.wrapping_add(0x28));
    if decoder == 0 {
        return Ok(None);
    }
    release_utk(c, decoder);
    Ok(Some(call_utk_free(c, decoder, 0, 0, 0)?))
}

// --- UTK: header and input. ------------------------------------------------------------------

/// `void SND_UtkParseHeader(_, u8 *data, Utk *state, int whole_init)` (0x3cd6f0,
/// `CMTBLKDecf_initmut`): start the bit reader on `data` (first byte loaded). With `whole_init`
/// also read the stream header: the reduced-bandwidth flag (1 bit), the voiced threshold
/// (32 minus 4 bits), the base fixed gain `(4 bits + 1) * 8` and the geometric growth of the 64
/// gains (`1.04 + 6 bits * 0.001`), and clear the reflection coefficients, the filter history
/// and the adaptive codebook.
pub fn utk_parse_header(c: &mut Cpu, data: u32, st: u32, whole_init: u32) -> R<()> {
    if c.live_object::<Utk>(st).is_some() && native_port!(UTK_READ_BITS, a_utk_read_bits) {
        return with_utk(c, st, |bus, u| u.start(bus, data, whole_init));
    }
    with_utk_ports(c, st, 0, |p, u| u.start(p, data, whole_init))
}

/// `int SND_UtkSetInput(Utk *st, u8 *data, int size, int count)` (0x3cdde8,
/// `CMTBLKDecf_Feed`): attach `count` frames of `size` bytes to an idle decoder (-1 for no data
/// or while it still has frames left), note whether a codec-1 stream starts with the 0xee marker
/// (skipped), and start the bit reader. Returns 0.
pub fn utk_set_input(c: &mut Cpu, st: u32, data: u32, size: u32, count: u32) -> R<u32> {
    if data == 0 {
        return Ok(u32::MAX);
    }
    let Some((at, whole)) = with_utk(c, st, |bus, u| {
        u.feed(bus, data, size, count).map(|at| (at, u.whole))
    }) else {
        return Ok(u32::MAX);
    };
    call_utk_parse_header(c, at, st, whole)?;
    Ok(0)
}

// --- UTK: the frame decoder. ---------------------------------------------------------------

/// `float exc[118]` (the excitation of one subframe, `exc[5..113]`): lent guest memory, the
/// excitation decoder and the interpolation write it.
const EXC_BYTES: u32 = 118 * 4;

#[inline]
fn filter_block(a: &[FpuF32; 12], y: &mut [FpuF32; 24], x: [FpuF32; 12]) -> FpuF32 {
    const LAST: usize = LPC_ORDER - 1;
    const NEWEST: usize = 2 * LPC_ORDER - 1;
    let zero = FpuF32::ZERO;
    let term =
        |acc, y: &[FpuF32; NEWEST + 1], n: usize, k: usize| FpuF32::madd(acc, a[k], y[n - 1 - k]);
    let acc = (0..LPC_ORDER).fold(x[0] + zero, |acc, k| term(acc, y, LPC_ORDER, k));
    y[LPC_ORDER] = FpuF32::madd(acc, zero, zero);
    for j in (1..LAST).step_by(2) {
        let n = LPC_ORDER + j;
        let (mut first, mut second) = (x[j] + zero, x[j + 1] + zero);
        for k in 1..LPC_ORDER {
            first = term(first, y, n, k);
            second = term(second, y, n + 1, k);
        }
        y[n] = FpuF32::madd(term(first, y, n, 0), zero, zero);
        y[n + 1] = FpuF32::madd(term(second, y, n + 1, 0), zero, zero);
    }
    let acc = (1..LPC_ORDER).fold(x[LAST] + zero, |acc, k| term(acc, y, NEWEST, k));
    let acc = term(acc, y, NEWEST, 0);
    y[NEWEST] = FpuF32::madd(acc, zero, zero);
    y.copy_within(LPC_ORDER.., 0);
    acc
}

/// `void SND_UtkLpcFilter(int blocks, float a[12], float hist[12], float *x)` (0x3ce410,
/// `lpcSynthesisFilter`): the 12-tap all-pole synthesis filter, in place over `blocks` (at least
/// one) blocks of 12 samples: `y[n] = x[n] + sum_k a[k] y[n - 1 - k]`. `hist` holds the last
/// outputs, newest first. Each sum is accumulated in the original order (tap 0 first in a block's
/// first sample, taps 1..11 then 0 in the others), every product rounded as `madd.s` does.
///
/// After the first sample of a block, tap 0 comes last. So two samples run side by side there: only
/// the last term of the second waits for the first.
pub fn utk_lpc_filter(c: &mut Cpu, blocks: u32, coefs: u32, hist: u32, x: u32) {
    if c.live_object::<Utk>(hist.wrapping_sub(utk::OUTPUT))
        .is_some()
    {
        return c.lend_whole(&[hist.wrapping_sub(utk::OUTPUT)], |c| {
            utk_lpc_filter(c, blocks, coefs, hist, x)
        });
    }
    const LAST: usize = LPC_ORDER - 1;
    const NEWEST: usize = 2 * LPC_ORDER - 1;
    let zero = FpuF32::ZERO;
    let a: [FpuF32; LPC_ORDER] = std::array::from_fn(|k| rf(c, coefs.wrapping_add(4 * k as u32)));
    // The outputs before the block, then the block's, oldest first.
    let mut y = [zero; NEWEST + 1];
    for k in 0..LPC_ORDER {
        y[LAST - k] = rf(c, hist.wrapping_add(4 * k as u32));
    }
    let mut left = blocks as i32;
    let mut x_at = x;
    let (last, acc) = loop {
        left = left.wrapping_sub(1);
        let x: [FpuF32; LPC_ORDER] =
            std::array::from_fn(|j| rf(c, x_at.wrapping_add(4 * j as u32)));
        let acc = filter_block(&a, &mut y, x);
        for (j, y) in y[..LPC_ORDER].iter().enumerate() {
            wf(c, x_at.wrapping_add(4 * j as u32), *y);
        }
        x_at = x_at.wrapping_add(4 * LPC_ORDER as u32);
        if left <= 0 {
            break (x[LAST], acc);
        }
    };
    for k in 0..LPC_ORDER {
        c.f[k] = a[k].0;
        c.f[12 + k] = y[LAST - k].0;
        wf(c, hist.wrapping_add(4 * k as u32), y[LAST - k]);
    }
    c.f[30] = last.0;
    c.f[31] = zero.0;
    c.facc = acc.0;
}

// --- The bit reader and the synthesis helpers. -----------------------------------------------

/// Taps of the UTK synthesis filter (`coeff[12]`, `output[12]`, the LPC block).
const LPC_ORDER: usize = 12;

/// `u32 SND_UtkReadBits(Utk *st, int n)` (0x3cd1f8, `getbits`): the low `n` bits of the shift
/// register (masked with `UTK_BIT_MASKS[n]`), which then moves `n` bits on; below 8 bits left it
/// takes the next input byte in above them.
pub fn utk_read_bits(c: &mut Cpu, st: u32, n: u32) -> u32 {
    with_utk(c, st, |bus, u| u.read(bus, n))
}

/// `void SND_UtkSkipBits(Utk *st, int n)` (0x3cd260, `discardbits`): drop `n` bits; below 8 bits
/// left the next input byte goes in above the rest.
pub fn utk_skip_bits(c: &mut Cpu, st: u32, n: u32) {
    with_utk(c, st, |bus, u| u.skip(bus, n));
}

#[inline]
fn interpolated(mut x: impl FnMut(i32) -> FpuF32) -> FpuF32 {
    let (c1, c3, c5) = (
        FpuF32(0x3f18_ee49),
        FpuF32(0xbdea_aefb),
        FpuF32(0x3c93_b945),
    );
    let near = (x(-1) + x(1)) * c1;
    let mid = (x(-3) + x(3)) * c3;
    let far = (x(-5) + x(5)) * c5;
    near + mid + far
}

/// `void SND_UtkInterpolate(float *p)` (0x3cd518): fill the 54 samples (every other one of a
/// subframe) a reduced-bandwidth subframe did not code, `p[2 i]` from its odd neighbours:
/// `(p[2i-1] + p[2i+1]) * 0.5974 + (p[2i-3] + p[2i+3]) * -0.1146 + (p[2i-5] + p[2i+5]) * 0.0180`,
/// in that order of operations.
pub fn utk_interpolate(c: &mut Cpu, p: u32) {
    for i in 0..utk::SUBFRAME / 2 {
        let at = p.wrapping_add(8 * i);
        let value = interpolated(|k| rf(c, at.wrapping_add((4 * k) as u32)));
        wf(c, at, value);
    }
}

/// `void SND_UtkRcToLpc(const float rc[12], float lpc[12])` (0x3cd590): the reflection
/// coefficients to the 12 LPC taps by the step-up recursion the old body runs, in its order of
/// operations (each product and sum rounded as `mul.s`/`sub.s`/`add.s` do). Its two 12-float
/// working arrays were in its stack frame; here they are locals. The old body reads the taps it
/// already stored back from `lpc`; each is written once and nothing else writes there, so the
/// taps are kept in a local copy as well.
pub fn utk_rc_to_lpc(c: &mut Cpu, rc: u32, lpc: u32) {
    if c.live_object::<Utk>(rc.wrapping_sub(utk::COEFF)).is_some() {
        return c.lend_whole(&[rc.wrapping_sub(utk::COEFF)], |c| {
            utk_rc_to_lpc(c, rc, lpc)
        });
    }
    lpc_taps(
        c,
        |c, k| rf(c, rc.wrapping_add(4 * k as u32)),
        |c, t, v| wf(c, lpc.wrapping_add(4 * t as u32), v),
    );
}

fn lpc_taps<T>(
    c: &mut T,
    rc_at: impl Fn(&mut T, usize) -> FpuF32,
    store: impl Fn(&mut T, usize, FpuF32),
) -> [FpuF32; LPC_ORDER] {
    const LAST: usize = LPC_ORDER - 1;
    // tmp[0] = 1, tmp[1..=LAST] = rc[0..LAST]; w[t] is the step's value before the correction.
    let mut tmp = [FpuF32::ZERO; LPC_ORDER];
    for k in (0..LAST).rev() {
        tmp[k + 1] = rc_at(c, k);
    }
    tmp[0] = FpuF32::ONE;
    let mut w = [FpuF32::ZERO; LPC_ORDER];
    let mut a = [FpuF32::ZERO; LPC_ORDER];
    for t in 0..LPC_ORDER {
        let mut acc = -rc_at(c, LAST) * tmp[LAST];
        for k in (0..LAST).rev() {
            let r = rc_at(c, k);
            acc = acc - r * tmp[k];
            tmp[k + 1] = r * acc + tmp[k];
        }
        tmp[0] = acc;
        w[t] = acc;
        for j in 0..t {
            acc = acc - a[j] * w[t - 1 - j];
        }
        a[t] = acc;
        store(c, t, acc);
    }
    a
}

/// `void SND_UtkSynthesize(Utk *u, int index, int blocks)` (0x3cd690, `filter`): the frame's
/// reflection coefficients to LPC taps (in a lent 12-float block, where the old body kept
/// them in its frame), then the synthesis filter over `blocks` blocks of `data[index..]` with the
/// filter history.
pub fn utk_synthesize(c: &mut Cpu, u: u32, index: u32, blocks: u32) -> R<()> {
    if c.live_object::<Utk>(u).is_some() {
        return crate::snd_ee::lend_mix_buffers(c, &[u], |c| utk_synthesize(c, u, index, blocks));
    }
    lend(c, 4 * LPC_ORDER as u32, |c, lpc| {
        call_utk_rc_to_lpc(c, u.wrapping_add(utk::COEFF), lpc)?;
        let x = u.wrapping_add(index << 2).wrapping_add(utk::DATA);
        call_utk_lpc_filter(c, blocks, lpc, u.wrapping_add(utk::OUTPUT), x)?;
        Ok(())
    })
}

/// The one-shot `DecUtk` (`SND_DecUtk_DecodeMem`'s object, not the `DU_*` stream layout): the
/// sound's length in samples, the samples handed out so far, the MicroTalk decoder.
const DM_END: u32 = 0x1c;
const DM_POS: u32 = 0x20;
const DM_DECODER: u32 = 0x28;

/// `int SND_DecUtk_DecodeMem(DecUtk *d, int n, int, float *out)` (0x3c9360,
/// `SFILTER_unpackmtf`): decode up to `n` samples of a one-shot MicroTalk sound to `out` and zero
/// the rest of the request when the sound ends inside it. Returns 1, or -1 once the whole sound
/// was handed out before the call.
pub fn dec_utk_decode_mem(c: &mut Cpu, d: u32, n: u32, out: u32) -> R<u32> {
    if rw(c, d.wrapping_add(DM_POS)) >= rw(c, d.wrapping_add(DM_END)) {
        return Ok(u32::MAX);
    }
    lend(c, 0x10, |c, cursor| {
        ww(c, cursor, out);
        let decoder = rw(c, d.wrapping_add(DM_DECODER));
        let k = call_utk_decode(c, decoder, cursor, n)?;
        let at = rw(c, cursor).wrapping_add(k << 2);
        let pos = rw(c, d.wrapping_add(DM_POS)).wrapping_add(k);
        ww(c, d.wrapping_add(DM_POS), pos);
        ww(c, cursor, at);
        if (k as i32) < (n as i32) {
            mem_zero(c, at, n.wrapping_sub(k));
        }
        Ok(1)
    })
}

fn with_output<T>(
    c: &mut Cpu,
    dst: u32,
    words: u32,
    f: impl FnOnce(&mut Bus, Words<'_>) -> T,
) -> T {
    let base = scratch_base(c);
    let offset = dst.wrapping_sub(base);
    let raw = Words::guest();
    if base == 0 || offset >= Scratch::SIZE {
        f(&mut c.bus, raw)
    } else if offset & 3 != 0 || words > (Scratch::SIZE - offset) / 4 {
        // Preserve even a clear that runs beyond the temporary.
        c.lend_span(dst, words << 2, |c| f(&mut c.bus, raw))
    } else {
        c.with_live::<Scratch, _>(base, |bus, scratch| {
            f(
                bus,
                Words {
                    base,
                    samples: scratch.map(|s| &mut s.samples[..]),
                },
            )
        })
    }
}

/// The decoders' `memcpy`: `words` sample words forward from `src` to `dst` (the old bodies
/// called newlib's `memcpy` with `4 * words` bytes between float buffers; they never overlap
/// here: a decoder's own state to the caller's output).
fn mem_copy(c: &mut Cpu, dst: u32, src: u32, words: u32) {
    with_output(c, dst, words, |bus, mut out| {
        for i in 0..words {
            let w = bus.read32(src.wrapping_add(4 * i));
            out.write(bus, dst.wrapping_add(4 * i), w);
        }
    });
}

/// The decoders' `memset(dst, 0, 4 * words)` over a float buffer.
fn mem_zero(c: &mut Cpu, dst: u32, words: u32) {
    with_output(c, dst, words, |bus, mut out| {
        for i in 0..words {
            out.write(bus, dst.wrapping_add(4 * i), 0);
        }
    });
}

/// `void SND_UtkDecodeExcitation(Utk *st, int voiced, float *out, int stride)` (0x3cd2b0,
/// `readsamples`): decode the 108-sample excitation of a subframe into every `stride`-th sample
/// of `out`.
///
/// Voiced (`voiced != 0`): peek a byte, `sym = SYMBOLS[state][byte]`, skip `CODES[sym].bits`,
/// `state = CODES[sym].next`; symbols 4 and up are one sample (`CODES[sym].value`), 2 and 3 a
/// run of `6 bits + 7` zeros clipped to the frame, 0 and 1 an escape (magnitude 7 plus the count
/// of 1 bits, then a sign bit: 1 is positive). Unvoiced: per sample the low two bits of the
/// shift register: 1 is -2.0, 3 is +2.0 (2 bits skipped), anything else 0.0 (1 bit).
pub fn utk_decode_excitation(
    c: &mut Cpu,
    reader: u32,
    voiced: u32,
    out: u32,
    stride: u32,
) -> R<()> {
    let mut samples = [0; utk::SUBFRAME as usize];
    let stride = stride as usize;
    with_utk_ports(c, reader, 0, |p, u| {
        u.excitation(p, voiced != 0, &mut samples, stride)
    })?;
    for i in (0..samples.len()).step_by(stride) {
        ww(c, out.wrapping_add(4 * i as u32), samples[i]);
    }
    Ok(())
}

/// `void SND_UtkDecodeFrame(Utk *u)` (0x3cd878, `decodemut`): decode one 432-sample MicroTalk
/// frame.
///
/// The 12 reflection coefficients move to the frame's targets (`RC_TABLE[bits(6 or 5)]`) in four
/// steps of `delta = (target - rc) / 4`; the first index decides whether the frame is voiced
/// (`index < voicing_threshold`). Each of the 4 subframes has a pitch lag (8 bits), a pitch gain
/// (4 bits / 15) and a fixed gain (`stepval[6 bits]`); its excitation (full, or every other
/// sample with the rest zeroed or interpolated and the fixed gain halved) and the adaptive
/// codebook give `data[i * 108 + j] = pitch * history[lag + j] + fixed * exc[j]`. The last 324
/// samples become the next history, then four steps of `rc += delta` each followed by the
/// synthesis filter over 12, 12, 12 and 396 samples.
pub fn utk_decode_frame(c: &mut Cpu, u: u32) -> R<()> {
    // A live frame can run without the excitation stack buffer and
    // helper calls only when the entire kernel is native.
    if c.live_object::<Utk>(u).is_some() && native_utk_helpers() {
        return with_utk(c, u, |bus, state| state.frame(bus));
    }
    let (f20, f21) = (c.f[20], c.f[21]);
    lend(c, EXC_BYTES, |c, exc| {
        with_utk_ports(c, u, exc, |p, state| state.frame(p))
    })?;
    c.f[20] = f20;
    c.f[21] = f21;
    Ok(())
}

// Only these operations need to interrupt a borrowed decode. Resume
// delivery at the same sample once the pointers are back in Rust.
enum Resume {
    Frame,
    Patch { src: u32, dst: u32, count: u32 },
    Copy { src: u32, dst: u32, words: u32 },
    Done,
}

fn be(bus: &mut Bus, p: u32) -> u16 {
    u16::from_be_bytes([bus.read8(p), bus.read8(p.wrapping_add(1))])
}

/// `int SND_UtkDecode(Utk *u, float **dst, int n)` (0x3cde68, `CMTBLKDecf_Decode`): hand out up
/// to `n` samples (no more than the stream has left) to `*dst`: what is left of the decoded
/// frame first, further 432-sample frames as needed; a codec-1 stream has a byte-aligned header
/// after each frame (`UtkDecoder::header`). Returns the number of samples (0 at the end of the
/// stream). The caller advances `*dst` itself.
pub fn utk_decode(c: &mut Cpu, u: u32, dst_pp: u32, n: u32) -> R<u32> {
    let base = scratch_base(c);
    let mut request: Option<(u32, u32)> = None;
    let mut framed = false;
    loop {
        let step = c.with_live_buffers::<Utk, Scratch, _>(u, base, |bus, live, mut scratch| {
            UtkDecoder::view(bus, u, live.map(|u| &mut u.decoder), |bus, state| {
                let (total, todo) = request.get_or_insert_with(|| {
                    let left = state.remaining as i32;
                    if left == 0 {
                        return (0, 0);
                    }
                    let total = (n as i32).min(left);
                    state.dst = bus.read32(dst_pp);
                    (total as u32, total.max(0) as u32)
                });
                while *todo != 0 {
                    if framed || state.buffered == 0 {
                        if framed {
                            framed = false;
                        } else {
                            return Ok::<_, Unwound>(Resume::Frame);
                        }
                        state.buffered = utk::FRAME;
                        if state.version == 1
                            && let Some(patch) = state.header(bus, u)
                        {
                            return Ok(patch);
                        }
                    }
                    let take = (*todo).min(state.buffered);
                    let dst = state.dst;
                    let offset = dst.wrapping_sub(base);
                    let bytes = take << 2;
                    *todo -= take;
                    if state.buffered > utk::FRAME
                        || dst.wrapping_sub(u) < Utk::SIZE
                        || u.wrapping_sub(dst) < bytes
                        || (scratch.is_some()
                            && offset < Scratch::SIZE
                            && (offset & 3 != 0 || bytes > Scratch::SIZE - offset))
                    {
                        let first = utk::FRAME.wrapping_sub(state.buffered);
                        return Ok(Resume::Copy {
                            src: u.wrapping_add(utk::DATA).wrapping_add(first << 2),
                            dst,
                            words: take,
                        });
                    }
                    let first = 756 - state.buffered as usize;
                    let samples = &state.samples[first..first + take as usize];
                    Words {
                        base,
                        samples: scratch
                            .as_deref_mut()
                            .filter(|_| offset < Scratch::SIZE)
                            .map(|s| &mut s.samples[..]),
                    }
                    .copy(bus, dst, samples);
                    state.dst = dst.wrapping_add(bytes);
                    state.buffered -= take;
                }
                state.remaining = state.remaining.wrapping_sub(*total);
                Ok(Resume::Done)
            })
        })?;
        match step {
            Resume::Done => return Ok(request.unwrap().0),
            Resume::Frame => {
                call_utk_decode_frame(c, u)?;
                framed = true;
            }
            Resume::Patch { src, dst, count } => {
                c.lend_whole(&[u, base], |c| {
                    for i in 0..count {
                        let sample = be(&mut c.bus, src.wrapping_add(2 * i)) as i16 as i32;
                        wf(c, dst.wrapping_add(4 * i), FpuF32::from_i32(sample));
                    }
                });
                with_utk(c, u, |bus, state| state.restart(bus));
            }
            Resume::Copy { src, dst, words } => {
                // A forward copy can overwrite its own source or the cursors.
                c.lend_whole(&[u, base], |c| mem_copy(c, dst, src, words));
                with_utk(c, u, |_, state| {
                    state.dst = state.dst.wrapping_add(words << 2);
                    state.buffered = state.buffered.wrapping_sub(words);
                });
            }
        }
    }
}

// --- The UTK stream decoder. ---------------------------------------------------------------

/// The looping MicroTalk decoder object: its UTK decoder, the sample position, the loop start
/// and end samples, the stream data.
const DU_DECODER: u32 = 0x1c;
const DU_POS: u32 = 0x20;
const DU_LOOP_START: u32 = 0x24;
const DU_LOOP_END: u32 = 0x28;
const DU_DATA: u32 = 0x2c;

/// `int SND_DecUtk_DecodeLoop(DecUtk *d, int n, int, float *out)` (0x3c9520,
/// `SFILTER_unpackmtlf`): decode `n` samples of a looping MicroTalk sound to `out`. Whenever the
/// decoder runs out before the request is met the position goes back to the loop start, the
/// decoder state is reset (`SND_UtkSetState({0, 0, 1})`) and the loop's `end - start + 1`
/// samples are fed again. Returns 1.
pub fn dec_utk_decode_loop(c: &mut Cpu, d: u32, n: u32, out: u32) -> R<u32> {
    lend(c, 0x20, |c, s| {
        // `{0, 0, 1}` for SetState at s, the output cursor at s + 0x10.
        let cursor = s.wrapping_add(0x10);
        ww(c, cursor, out);
        let mut n = n as i32;
        if n > 0 {
            loop {
                let decoder = rw(c, d.wrapping_add(DU_DECODER));
                let k = call_utk_decode(c, decoder, cursor, n as u32)? as i32;
                let at = rw(c, cursor).wrapping_add((k as u32) << 2);
                n = n.wrapping_sub(k);
                let pos = rw(c, d.wrapping_add(DU_POS)).wrapping_add(k as u32);
                ww(c, cursor, at);
                ww(c, d.wrapping_add(DU_POS), pos);
                if k < n {
                    let start = rw(c, d.wrapping_add(DU_LOOP_START));
                    let decoder = rw(c, d.wrapping_add(DU_DECODER));
                    ww(c, d.wrapping_add(DU_POS), start);
                    ww(c, s.wrapping_add(4), 0);
                    ww(c, s, 0);
                    ww(c, s.wrapping_add(8), 1);
                    call_utk_set_state(c, decoder, s)?;
                    let end = rw(c, d.wrapping_add(DU_LOOP_END));
                    let start = rw(c, d.wrapping_add(DU_LOOP_START));
                    let decoder = rw(c, d.wrapping_add(DU_DECODER));
                    let data = rw(c, d.wrapping_add(DU_DATA));
                    let count = end.wrapping_sub(start).wrapping_add(1);
                    feed_utk(c, decoder, data, count)?;
                }
                if n <= 0 {
                    break;
                }
            }
        }
        Ok(1)
    })
}

/// `void *SND_DecUtk_InitMem(DecUtk *self, DecUtkCfg *cfg)` (0x3c9420,
/// `SFILTER_unpackmtfinit`): set up a one-shot MicroTalk decoder: the callbacks, the frame count
/// and the version from `cfg`, a fresh decoder (`SND_UtkAlloc(0xd68)`, `SND_UtkReset`) whose
/// whole-init flag is set (`GetState`, `SetState`), codec 0 below version 3 and 1 from there, fed
/// the sample (`SND_UtkSetInput(state, cfg->input, count * 4, count)`).
pub fn dec_utk_init_mem(c: &mut Cpu, this: u32, cfg: u32) -> R<()> {
    // The decoder's callbacks: process, release, and the cfg's get-position.
    ww(c, this, UTK_MEM_DECODE);
    let count = rw(c, cfg.wrapping_add(0xc));
    ww(c, this.wrapping_add(0x20), 0);
    ww(c, this.wrapping_add(0x1c), count);
    let version = rw(c, cfg.wrapping_add(0x24));
    ww(c, this.wrapping_add(0x24), version);
    ww(c, cfg.wrapping_add(0x28), 0x003c_9358);
    ww(c, this.wrapping_add(4), 0x003c_93f8);
    // The old body passed `a1 = 0x3c9358` and `a2 = count` along with the size.
    let memory = call_utk_alloc(c, 0xd68, 0x003c_9358, count, 0)?;
    let state = call_utk_reset(c, memory)?;
    init_utk_state(c, this.wrapping_add(0x28), state)?;
    let version = rw(c, this.wrapping_add(0x24));
    let decoder = rw(c, this.wrapping_add(0x28));
    call_utk_set_mode(c, decoder, u32::from((version as i32) >= 3))?;
    let count = rw(c, this.wrapping_add(0x1c));
    let decoder = rw(c, this.wrapping_add(0x28));
    let input = rw(c, cfg);
    feed_utk(c, decoder, input, count)?;
    Ok(())
}

// --- EA-XA. --------------------------------------------------------------------------------

impl XaBlock {
    // Keep the count at its entry value until all blocks have completed.
    // A PCM call can change both history floats and both cursors.
    fn blocks(&mut self, io: &mut impl DecoderIo, out: &mut Words<'_>) -> R<()> {
        let mut left = self.count as i32;
        while left > 0 {
            let header = io.bus().read8(self.input) as u32;
            left -= eaxa::BLOCK;
            if header != eaxa::RAW_HEADER {
                self.adpcm(io.bus(), header, out);
            } else if let Some(mut p) = io.ports() {
                p.call(self, call_eaxa_decode_raw_block)?;
            } else {
                self.pcm(io.bus(), out);
            }
        }
        self.count = left as u32;
        Ok(())
    }

    fn adpcm(&mut self, bus: &mut Bus, header: u32, out: &mut Words<'_>) {
        let predictor = header >> 4;
        let shift = header & 0xf;
        let c0 = FpuF32(bus.read32(EAXA_COEFS + (predictor << 2)));
        let c1 = FpuF32(bus.read32(EAXA_COEFS + (predictor << 2) + 0x10));
        let hi_shift = 12u32.wrapping_sub(shift) & 31;
        let lo_shift = shift + 16;
        let (mut h1, mut h2) = (FpuF32(self.h1), FpuF32(self.h2));
        for p in 0..14u32 {
            let b = bus.read8(self.input.wrapping_add(1 + p)) as i8 as i32;
            let hi = (((b >> 4) as u32) << hi_shift) as i32;
            let lo = (((b as u32) << 28) as i32) >> lo_shift;
            let acc = FpuF32::madd(FpuF32::from_i32(hi) + FpuF32::ZERO, h1, c0);
            h2 = FpuF32::madd(acc, h2, c1);
            out.write(bus, self.output.wrapping_add(8 * p), h2.0);
            let acc = FpuF32::madd(FpuF32::from_i32(lo) + FpuF32::ZERO, h2, c0);
            h1 = FpuF32::madd(acc, h1, c1);
            out.write(bus, self.output.wrapping_add(8 * p + 4), h1.0);
        }
        self.h1 = h1.0;
        self.h2 = h2.0;
        self.input = self.input.wrapping_add(15);
        self.output = self.output.wrapping_add(0x70);
    }

    fn pcm(&mut self, bus: &mut Bus, out: &mut Words<'_>) {
        let sample = |bus: &mut Bus, at| FpuF32::from_i32(be(bus, at) as i16 as i32).0;
        self.h1 = sample(bus, self.input.wrapping_add(1));
        self.h2 = sample(bus, self.input.wrapping_add(3));
        let mut from = self.input.wrapping_add(5);
        for _ in 0..eaxa::BLOCK {
            let v = sample(bus, from);
            out.write(bus, self.output, v);
            self.output = self.output.wrapping_add(4);
            from = from.wrapping_add(2);
        }
        self.input = from;
    }
}

impl XaDecoder {
    fn run_blocks(&mut self, io: &mut impl DecoderIo, buf: u32, out: &mut Words<'_>) -> R<()> {
        if let Some(mut p) = io.ports() {
            p.call(self, |c, s| {
                call_eaxa_decode_blocks(c, s.wrapping_add(eaxa::COUNT))
            })?;
            Ok(())
        } else if self.block.output == buf {
            self.block.blocks(
                io,
                &mut Words {
                    base: buf,
                    samples: Some(&mut self.samples),
                },
            )
        } else {
            self.block.blocks(io, out)
        }
    }

    // A stream normally resumes inside the previous block. A supplied
    // read pointer or a replacement block writer can point elsewhere.
    fn copy_tail(&self, bus: &mut Bus, buf: u32, read: u32, out: &mut Words<'_>, dst: u32, n: u32) {
        let offset = read.wrapping_sub(buf);
        let start = (offset / 4) as usize;
        if offset & 3 == 0
            && let Some(tail) = self.samples.get(start..start + n as usize)
        {
            out.copy(bus, dst, tail);
        } else {
            for i in 0..n {
                let word = bus.read32(read.wrapping_add(4 * i));
                out.write(bus, dst.wrapping_add(4 * i), word);
            }
        }
    }

    fn decode(
        &mut self,
        io: &mut impl DecoderIo,
        at: u32,
        dst: u32,
        n: u32,
        mut out: Words<'_>,
    ) -> R<u32> {
        self.block.output = dst;
        if self.remaining == 0 {
            return Ok(0);
        }
        let buf = at.wrapping_add(eaxa::BUF);
        let mut m = (n as i32).min(self.remaining as i32);
        let mut delivered = 0;
        if self.pending != 0 {
            let k = m.min(self.pending as i32);
            if k > 0 {
                self.copy_tail(io.bus(), buf, self.read, &mut out, dst, k as u32);
                let bytes = (k as u32) << 2;
                self.block.output = dst.wrapping_add(bytes);
                self.read = self.read.wrapping_add(bytes);
            }
            delivered = k;
            self.remaining = self.remaining.wrapping_sub(k as u32);
            self.pending = self.pending.wrapping_sub(k as u32);
            m = m.wrapping_sub(k);
        }
        let blocks = m / eaxa::BLOCK * eaxa::BLOCK;
        let rest = m - blocks;
        self.block.count = blocks as u32;
        if blocks > 0 {
            self.run_blocks(io, buf, &mut out)?;
            self.remaining = self.remaining.wrapping_sub(blocks as u32);
            delivered = delivered.wrapping_add(blocks);
        }
        if rest > 0 {
            let saved = self.block.output;
            self.block.count = rest as u32;
            self.block.output = buf;
            self.run_blocks(io, buf, &mut out)?;
            self.remaining = self.remaining.wrapping_sub(rest as u32);
            // The predictor consumed a full block, leaving count negative.
            self.read = self.block.output.wrapping_add(self.block.count << 2);
            self.pending = self.block.count.wrapping_neg();
            self.block.output = self.block.output.wrapping_sub(0x70);
            self.copy_tail(
                io.bus(),
                buf,
                self.block.output,
                &mut out,
                saved,
                rest as u32,
            );
            delivered = delivered.wrapping_add(rest);
        }
        if (self.remaining as i32) <= 0 {
            self.pending = 0;
        }
        Ok(delivered as u32)
    }
}

/// `void SND_EaxaDecodeBlocks(EaxaState *st)` (0x3cca08, `decodexac`): decode 28-sample blocks
/// while `st->left > 0`. A block is a header byte (high nibble: the predictor, low nibble: the
/// shift) and 14 bytes of nibbles, high first:
/// `y = (nibble << 28 >> (shift + 16)) + h1 * c0[p] + h2 * c1[p]` (the nibble plus 0, then the
/// two products, each rounded). A 0xee header is a raw block (`SND_EaxaDecodeRawBlock`); the
/// history, input and output are then reloaded from the state. The count is written back at the
/// end only.
pub fn eaxa_decode_blocks(c: &mut Cpu, st: u32) -> R<()> {
    with_xa_block(c, st, |p, state| state.blocks(p, &mut Words::guest()))
}

/// `int SND_EaxaDecode(Eaxa *s, float **pout, int n)` (0x3ccf90, `CEAXABLKDecf_Decode`): decode
/// up to `n` samples of an EA-XA stream to `*pout`; returns how many were written.
///
/// First the samples left over from the last partial block are copied out, then whole
/// 28-sample blocks are decoded straight to the output (`SND_EaxaDecodeBlocks`), and a
/// remainder is decoded as one block into `s + 0x24`, its first samples copied and the rest left
/// pending (`PENDING` negated count, read pointer `READ`). The stream's remaining count goes
/// down by every sample delivered; when it runs out nothing stays pending.
pub fn eaxa_decode(c: &mut Cpu, s: u32, pout: u32, n: u32) -> R<u32> {
    let dst = rw(c, pout);
    let base = scratch_base(c);
    let offset = dst.wrapping_sub(base);
    let fits = offset >= Scratch::SIZE
        || (offset & 3 == 0 && (n as i32).max(0) as u32 <= (Scratch::SIZE - offset) / 4);
    if fits
        && c.live_object::<Eaxa>(s).is_some()
        && native_port!(EAXA_DECODE_BLOCKS, a_eaxa_decode_blocks)
        && native_port!(EAXA_DECODE_RAW, a_eaxa_decode_raw_block)
        && let Some(r) = c.with_live_buffers::<Eaxa, Scratch, _>(s, base, |bus, live, scratch| {
            let x = &mut live?.decoder;
            let samples = scratch
                .filter(|_| offset < Scratch::SIZE)
                .map(|v| &mut v.samples[..]);
            Some(x.decode(bus, s, dst, n, Words { base, samples }))
        })
    {
        return r;
    }
    // The decoder can call a replacement with the predictor pointer.
    // Publish both buffers and reload them even if the callee unwinds.
    crate::snd_ee::lend_mix_buffers(c, &[s], |c| {
        XaDecoder::view(&mut Ports { c, at: s, exc: 0 }, s, None, |p, x| {
            x.decode(p, s, dst, n, Words::guest())
        })
    })
}

/// The EA-XA stream decoder object: its ADPCM decoder, the current block (sample data), the
/// block's sample count, the samples decoded from it, the codec version (<= 2: blocks start with
/// two history samples), the stream and the channel, and the samples not yet released to the
/// stream.
const DX_DECODER: u32 = 0x1c;
const DX_BLOCK: u32 = 0x20;
const DX_BLOCK_SAMPLES: u32 = 0x24;
const DX_BLOCK_POS: u32 = 0x28;
const DX_VERSION: u32 = 0x2c;
const DX_STREAM: u32 = 0x30;
const DX_UNRELEASED: u32 = 0x34;
const DX_CHANNEL: u32 = 0x38;

/// `int SND_DecEaxa_DecodeStream(DecEaxa *d, int n, int, short **out)` (0x3ca460,
/// `SFILTER_unpackxapf`): release the samples consumed by the last call to the stream, then
/// decode `n` samples: whatever the ADPCM decoder still holds, then block after block popped from
/// the stream (`SNDSTRM_PopBlock`; blocks of a version <= 2 stream seed the decoder's history
/// from their first two samples, and once one did, every later block does too). When the stream
/// runs dry the rest of the output is cleared (only if something was decoded since the last
/// release). Returns the number of samples decoded.
pub fn dec_eaxa_decode_stream(c: &mut Cpu, d: u32, n: u32, out: u32) -> R<u32> {
    let at = |o: u32| d.wrapping_add(o);
    lend(c, 0x20, |c, s| {
        // Two history floats at s, the output cursor at s + 0x10, the pop's extra word at
        // s + 0x14.
        let cursor = s.wrapping_add(0x10);
        ww(c, cursor, out);
        let unreleased = rw(c, at(DX_UNRELEASED));
        if unreleased != 0 {
            let stream = rw(c, at(DX_STREAM));
            let channel = rb(c, at(DX_CHANNEL));
            crate::sndstrm::call_adapt_release_bytes(c, stream, channel, unreleased)?;
            ww(c, at(DX_UNRELEASED), 0);
        }
        let mut n = n as i32;
        let mut seed = false;
        let mut decoded: i32 = 0;
        if n > 0 {
            loop {
                let decoder = rw(c, at(DX_DECODER));
                let k = call_eaxa_decode(c, decoder, cursor, n as u32)? as i32;
                let moved = rw(c, cursor).wrapping_add((k as u32) << 2);
                let pos = rw(c, at(DX_BLOCK_POS)).wrapping_add(k as u32);
                let unreleased = rw(c, at(DX_UNRELEASED)).wrapping_add(k as u32);
                decoded = decoded.wrapping_add(k);
                ww(c, at(DX_BLOCK_POS), pos);
                ww(c, cursor, moved);
                ww(c, at(DX_UNRELEASED), unreleased);
                let dry = k < n;
                n = n.wrapping_sub(k);
                if dry {
                    let stream = rw(c, at(DX_STREAM));
                    let channel = rb(c, at(DX_CHANNEL));
                    let block = crate::sndstrm::call_adapt_pop_block(
                        c,
                        stream,
                        channel,
                        at(DX_BLOCK_SAMPLES),
                        s.wrapping_add(0x14),
                    )?;
                    ww(c, at(DX_BLOCK), block);
                    if block != 0 {
                        if (rw(c, at(DX_VERSION)) as i32) <= 2 {
                            seed = true;
                        }
                        if seed {
                            let first = c.bus.read16(block) as i16 as i32;
                            wf(c, s, FpuF32::from_i32(first));
                            let second = c.bus.read16(block.wrapping_add(2)) as i16 as i32;
                            wf(c, s.wrapping_add(4), FpuF32::from_i32(second));
                            let decoder = rw(c, at(DX_DECODER));
                            call_eaxa_set_history(c, decoder, s)?;
                            let block = rw(c, at(DX_BLOCK)).wrapping_add(4);
                            ww(c, at(DX_BLOCK), block);
                        }
                        let samples = rw(c, at(DX_BLOCK_SAMPLES));
                        ww(c, at(DX_BLOCK_POS), 0);
                        let decoder = rw(c, at(DX_DECODER));
                        let block = rw(c, at(DX_BLOCK));
                        feed_xa(c, decoder, block, samples)?;
                    } else {
                        if n > 0 && rw(c, at(DX_UNRELEASED)) != 0 {
                            let dst = rw(c, cursor);
                            mem_zero(c, dst, n as u32);
                        }
                        n = 0;
                    }
                }
                if n <= 0 {
                    break;
                }
            }
        }
        Ok(decoded as u32)
    })
}

// --- Second list: decoder objects, allocator hooks, PCM16. ---------------------------------

#[inline]
fn wb(c: &mut Cpu, a: u32, v: u32) {
    c.bus.write8(a, v as u8)
}

#[inline]
fn wh(c: &mut Cpu, a: u32, v: u32) {
    c.bus.write16(a, v as u16)
}

/// `Utk *SND_UtkReset(Utk *self)` (0x3cddb8, `CMTBLKDecf_CMTBLKDecf`): a fresh decoder: nothing
/// buffered, codec version 1, no input, no patch. Returns `self`.
pub fn utk_reset(c: &mut Cpu, this: u32) -> u32 {
    if crate::snd_memory::in_heap(c, this, Utk::SIZE) {
        c.object::<Utk>(this);
    }
    with_utk(c, this, |_, u| {
        u.buffered = 0;
        u.version = 1;
        u.remaining = 0;
        u.size = 0;
        u.raw_frames = 0;
        u.offset = 0;
        u.whole = 0;
        u.patch = 0;
    });
    this
}

/// `UtkState SND_UtkGetState(UtkState *out, Utk *self)` (0x3ce078): the resumable state
/// `{shiftreg, bufframes, doWholeInit}` of `self` (words `+4`, `+0xd44`, `+0xd5c`) stored at
/// `out`. Returns `out`.
pub fn utk_get_state(c: &mut Cpu, out: u32, this: u32) -> u32 {
    let words = with_utk(c, this, |_, u| [u.shift, u.buffered, u.whole]);
    for (i, word) in words.into_iter().enumerate() {
        ww(c, out.wrapping_add(4 * i as u32), word);
    }
    out
}

/// `void SND_DecUtk_FreeLoop(DecUtk *d)` (0x3c95f0): destroy the looping decoder at `+0x1c`
/// when there is one. The result is the deallocator's (`None`: not called).
pub fn dec_utk_free_loop(c: &mut Cpu, d: u32) -> R<Option<u32>> {
    let decoder = rw(c, d.wrapping_add(DU_DECODER));
    if decoder == 0 {
        return Ok(None);
    }
    release_utk(c, decoder);
    Ok(Some(call_utk_free(c, decoder, 0, 0, 0)?))
}

/// `void SND_DecUtk_FreeStream(DecUtkStream *d)` (0x3c9938, `SFILTER_unpackmtpfrestore`):
/// destroy the stream's decoder at `+0x34` when there is one. The result is the deallocator's
/// (`None`: not called).
pub fn dec_utk_free_stream(c: &mut Cpu, d: u32) -> R<Option<u32>> {
    let decoder = rw(c, d.wrapping_add(DS_DECODER));
    if decoder == 0 {
        return Ok(None);
    }
    release_utk(c, decoder);
    Ok(Some(call_utk_free(c, decoder, 0, 0, 0)?))
}

/// `void SND_DecEaxa_FreeStream(DecEaxaStream *d)` (0x3ca5e8, `SFILTER_unpackxapfrestore`):
/// free the ADPCM decoder at `+0x1c` when there is one. The result is `SND_EaxaFree`'s (`None`:
/// not called).
pub fn dec_eaxa_free_stream(c: &mut Cpu, d: u32) -> R<Option<u32>> {
    free_xa_node(c, d)
}

/// `void SND_DecEaxa_FreeLoop(DecEaxa *d)` (0x3ca360): free the looping ADPCM decoder at `+0x1c`
/// when there is one. The result is `SND_EaxaFree`'s (`None`: not called).
pub fn dec_eaxa_free_loop(c: &mut Cpu, d: u32) -> R<Option<u32>> {
    free_xa_node(c, d)
}

/// `void *SND_EaxaAlloc(...)` (0x3ccef0): the decoder library's allocator hook (`CODANew`,
/// shared with `SND_UtkAlloc`), called with the arguments as they came.
pub fn eaxa_alloc(c: &mut Cpu, a0: u32, a1: u32, a2: u32, a3: u32) -> R<u32> {
    let f = rw(c, CODA_NEW);
    gcall(c, f, [a0, a1, a2, a3])
}

/// `void SND_EaxaFree(...)` (0x3ccf18): the decoder library's deallocator hook (`CODADelete`),
/// called with the arguments as they came.
pub fn eaxa_free(c: &mut Cpu, a0: u32, a1: u32, a2: u32, a3: u32) -> R<u32> {
    release_xa(c, a0);
    let f = rw(c, CODA_DELETE);
    gcall(c, f, [a0, a1, a2, a3])
}

/// `Eaxa *SND_EaxaReset(Eaxa *self)` (0x3ccf40): no input, no size, no samples left and both
/// predictor histories cleared. Returns `self`.
pub fn eaxa_reset(c: &mut Cpu, this: u32) -> u32 {
    if crate::snd_memory::in_heap(c, this, Eaxa::SIZE) {
        c.object::<Eaxa>(this);
    }
    with_xa(c, this, |_, x| {
        x.size = 0;
        x.remaining = 0;
        x.pending = 0;
        x.block.h1 = 0;
        x.block.h2 = 0;
    });
    this
}

/// `void SND_DecSetAllocFunc(void *(*alloc)(int))` (0x3cc918): the decoder library's allocator.
pub fn dec_set_alloc_func(c: &mut Cpu, f: u32) {
    ww(c, CODA_NEW, f);
}

/// `void SND_DecSetFreeFunc(void (*free)(void *))` (0x3cc928): the decoder library's
/// deallocator.
pub fn dec_set_free_func(c: &mut Cpu, f: u32) {
    ww(c, CODA_DELETE, f);
}

/// `EaxaHistory SND_EaxaGetHistory(Eaxa *self)` (0x3cd138): the two predictor history floats
/// returned by value as one 64-bit word: `sample1` (`+0x98`) in the low half, `sample2`
/// (`+0x9c`) in the high half.
pub fn eaxa_get_history(c: &mut Cpu, this: u32) -> u64 {
    with_xa(c, this, |_, x| {
        (u64::from(x.block.h2) << 32) | u64::from(x.block.h1)
    })
}

/// `SND_DecUtk_InitLoop` and `SND_DecEaxa_InitLoop` state: the looping decoder object is
/// `{decode, free, ..., decoder +0x1c, pos +0x20, loop start +0x24, loop end +0x28, data +0x2c}`
/// (`DU_*`, `DX_DECODER`) and the configuration `{input +0, data +4, frames +0xc, loop start
/// +0x10, loop end +0x14, version +0x24, get-position slot +0x28}`.
const CFG_INPUT: u32 = 0x0;
const CFG_DATA: u32 = 0x4;
const CFG_FRAMES: u32 = 0xc;
const CFG_LOOP_START: u32 = 0x10;
const CFG_LOOP_END: u32 = 0x14;
const CFG_VERSION: u32 = 0x24;
const CFG_GET_POS: u32 = 0x28;

/// `void SND_DecUtk_InitLoop(DecUtk *self, DecUtkCfg *cfg)` (0x3c9618, `SFILTER_unpackmtlfinit`):
/// set up a looping MicroTalk decoder: the callbacks (decode 0x3c9520, free 0x3c95f0), the loop
/// start and end samples and the stream data from `cfg`, a fresh decoder (`SND_UtkAlloc(0xd68)`,
/// `SND_UtkReset`) whose whole-init flag is set (`GetState`, `SetState`), fed the loop start's
/// worth of samples (`SND_UtkSetInput(state, cfg->input, count * 4, count)`, `count` = the loop
/// start). The cfg's get-position slot gets 0x3c9518.
pub fn dec_utk_init_loop(c: &mut Cpu, this: u32, cfg: u32) -> R<()> {
    let at = |o: u32| this.wrapping_add(o);
    ww(c, this, UTK_LOOP_DECODE);
    ww(c, at(4), 0x003c_95f0);
    let data = rw(c, cfg.wrapping_add(CFG_DATA));
    ww(c, at(DU_POS), 0);
    ww(c, at(DU_DATA), data);
    let start = rw(c, cfg.wrapping_add(CFG_LOOP_START));
    ww(c, at(DU_LOOP_START), start);
    let end = rw(c, cfg.wrapping_add(CFG_LOOP_END));
    ww(c, at(DU_LOOP_END), end);
    let memory = call_utk_alloc(c, 0xd68, 0, 0, 0)?;
    let state = call_utk_reset(c, memory)?;
    init_utk_state(c, at(DU_DECODER), state)?;
    let count = rw(c, at(DU_LOOP_START));
    let decoder = rw(c, at(DU_DECODER));
    let input = rw(c, cfg.wrapping_add(CFG_INPUT));
    feed_utk(c, decoder, input, count)?;
    ww(c, cfg.wrapping_add(CFG_GET_POS), 0x003c_9518);
    Ok(())
}

/// `void SND_DecEaxa_InitLoop(DecEaxa *self, DecEaxaCfg *cfg)` (0x3ca388,
/// `SFILTER_unpackxaplfinit`): set up a looping EA-XA decoder: the callbacks (decode 0x3ca0b8,
/// free 0x3ca360), the stream data, the loop positions and the version (`+0x30`) from `cfg`, a
/// fresh ADPCM decoder (`SND_EaxaAlloc(0xa8)`, `SND_EaxaReset`). Version 3 and up feed it the
/// loop start's worth of samples (`SND_EaxaSetInput`); older codecs keep the data pointer, the
/// frame count and the sample range at `+0x34..+0x48` for the decode loop's priming. The cfg's
/// get-position slot gets 0x3ca358.
pub fn dec_eaxa_init_loop(c: &mut Cpu, this: u32, cfg: u32) -> R<()> {
    let at = |o: u32| this.wrapping_add(o);
    ww(c, this, EAXA_LOOP_DECODE);
    ww(c, at(4), 0x003c_a360);
    let data = rw(c, cfg.wrapping_add(CFG_DATA));
    ww(c, at(DU_POS), 0);
    ww(c, at(DU_DATA), data);
    let version = rw(c, cfg.wrapping_add(CFG_VERSION));
    ww(c, at(DX_VERSION_LOOP), version);
    let start = rw(c, cfg.wrapping_add(CFG_LOOP_START));
    ww(c, at(DU_LOOP_START), start);
    let end = rw(c, cfg.wrapping_add(CFG_LOOP_END));
    ww(c, at(DU_LOOP_END), end);
    let memory = call_eaxa_alloc(c, 0xa8, 0, 0, 0)?;
    let state = call_eaxa_reset(c, memory)?;
    ww(c, at(DU_DECODER), state);
    ww(c, cfg.wrapping_add(CFG_GET_POS), 0x003c_a358);
    if (rw(c, at(DX_VERSION_LOOP)) as i32) >= 3 {
        let count = rw(c, at(DU_LOOP_START));
        let decoder = rw(c, at(DU_DECODER));
        let input = rw(c, cfg.wrapping_add(CFG_INPUT));
        feed_xa(c, decoder, input, count)?;
    } else {
        let input = rw(c, cfg.wrapping_add(CFG_INPUT));
        ww(c, at(0x34), input);
        let frames = rw(c, cfg.wrapping_add(CFG_FRAMES));
        ww(c, at(0x3c), 0);
        ww(c, at(0x38), frames);
        ww(c, at(0x40), 0);
        let start = rw(c, cfg.wrapping_add(CFG_LOOP_START));
        ww(c, at(0x44), start);
        let end = rw(c, cfg.wrapping_add(CFG_LOOP_END));
        ww(c, at(0x48), end);
    }
    Ok(())
}

/// The version word of a looping EA-XA decoder object.
const DX_VERSION_LOOP: u32 = 0x30;

/// `void SND_DecEaxa_InitStream(DecEaxaStream *d, StreamDesc *desc)` (0x3ca610,
/// `SFILTER_unpackxapfinit`): set up a packet-fed EA-XA decoder for the voice `desc+0x1c`: the
/// callbacks (decode 0x3ca460, free 0x3ca5e8), the stream of the voice's master channel
/// (`+0x30`) and its sub-voice index (`+0x38`, a byte), the codec version (`desc+0x24`, to
/// `+0x2c`), the frame count (`desc+0xc`, to `+0x24`), no block yet, nothing decoded or to
/// release, and a fresh ADPCM decoder (`SND_EaxaAlloc(0xa8)`, `SND_EaxaReset`) at `+0x1c`.
pub fn dec_eaxa_init_stream(c: &mut Cpu, d: u32, desc: u32) -> R<()> {
    let at = |o: u32| d.wrapping_add(o);
    ww(c, at(4), 0x003c_a5e8);
    ww(c, d, EAXA_STREAM_DECODE);
    let voice = rw(c, desc.wrapping_add(0x1c));
    let master = crate::snd_ee::call_voice_get_master_channel(c, voice)?;
    let stream = crate::sndstrm::call_adapt_find_by_channel(c, master)?;
    ww(c, at(DX_STREAM), stream);
    let voice = rw(c, desc.wrapping_add(0x1c));
    let sub = crate::snd_ee::call_voice_get_sub_index(c, voice)?;
    wb(c, at(DX_CHANNEL), sub);
    let version = rw(c, desc.wrapping_add(0x24));
    ww(c, at(DX_BLOCK), 0);
    ww(c, at(DX_VERSION), version);
    let samples = rw(c, desc.wrapping_add(0xc));
    ww(c, at(DX_BLOCK_POS), 0);
    ww(c, at(DX_UNRELEASED), 0);
    ww(c, at(DX_BLOCK_SAMPLES), samples);
    let memory = call_eaxa_alloc(c, 0xa8, 0, 0, 0)?;
    let state = call_eaxa_reset(c, memory)?;
    ww(c, at(DX_DECODER), state);
    Ok(())
}

/// The packet-fed MicroTalk stream decoder object: the decoded block (`psample`), the frame
/// count of the block, the stream, the samples not yet released to it, the position in the
/// block (a halfword), the codec version, the UTK decoder and the stream's channel (a byte).
const DS_PSAMPLE: u32 = 0x1c;
const DS_TOTAL: u32 = 0x20;
const DS_HANDLE: u32 = 0x24;
const DS_PREV: u32 = 0x28;
const DS_CURRENT: u32 = 0x2c;
const DS_VERSION: u32 = 0x30;
const DS_DECODER: u32 = 0x34;
const DS_CHANNEL: u32 = 0x38;

/// `void SND_DecUtk_InitStream(DecUtkStream *d, StreamDesc *desc)` (0x3c9960,
/// `SFILTER_unpackmtpfinit`): set up a packet-fed MicroTalk decoder for the voice `desc+0x1c`:
/// the callbacks (decode 0x3c96f0, free 0x3c9938), the stream of the voice's master channel
/// (`+0x24`) and its sub-voice index (`+0x38`, a byte), no block, no position, the codec version
/// (`desc+0x24`, to `+0x30`), the frame count (`desc+0xc`, to `+0x20`) and a fresh decoder
/// (`SND_UtkAlloc(0xd68)`, `SND_UtkReset`) at `+0x34` with nothing to release.
pub fn dec_utk_init_stream(c: &mut Cpu, d: u32, desc: u32) -> R<()> {
    let at = |o: u32| d.wrapping_add(o);
    ww(c, d, UTK_STREAM_DECODE);
    let voice = rw(c, desc.wrapping_add(0x1c));
    let master = crate::snd_ee::call_voice_get_master_channel(c, voice)?;
    let stream = crate::sndstrm::call_adapt_find_by_channel(c, master)?;
    ww(c, at(DS_HANDLE), stream);
    let voice = rw(c, desc.wrapping_add(0x1c));
    let sub = crate::snd_ee::call_voice_get_sub_index(c, voice)?;
    wb(c, at(DS_CHANNEL), sub);
    ww(c, at(DS_PSAMPLE), 0);
    wh(c, at(DS_CURRENT), 0);
    let version = rw(c, desc.wrapping_add(0x24));
    ww(c, at(DS_VERSION), version);
    let frames = rw(c, desc.wrapping_add(0xc));
    ww(c, at(4), 0x003c_9938);
    ww(c, at(DS_TOTAL), frames);
    let memory = call_utk_alloc(c, 0xd68, 0, 0, 0)?;
    let decoder = call_utk_reset(c, memory)?;
    ww(c, at(DS_DECODER), decoder);
    ww(c, at(DS_PREV), 0);
    Ok(())
}

enum Restart {
    Resume,
    First,
    FirstV3,
}

/// Copy the current shift register and frame count into a restart state.
/// A fresh stream block from codec 3 up discards buffered frames.
fn restart_state(c: &mut Cpu, decoder: u32, s: u32, restart: Restart) -> R<()> {
    let cur = s.wrapping_add(0x10);
    call_utk_get_state(c, cur, decoder)?;
    let shiftreg = rw(c, cur);
    let bufframes = rw(c, cur.wrapping_add(4));
    ww(c, s, shiftreg);
    ww(
        c,
        s.wrapping_add(4),
        if matches!(restart, Restart::FirstV3) {
            0
        } else {
            bufframes
        },
    );
    ww(
        c,
        s.wrapping_add(8),
        u32::from(!matches!(restart, Restart::Resume)),
    );
    Ok(())
}

// GetState may replace the decoder in the memory or loop node.
fn init_utk_state(c: &mut Cpu, slot: u32, decoder: u32) -> R<()> {
    ww(c, slot, decoder);
    lend(c, 0x20, |c, s| {
        restart_state(c, decoder, s, Restart::First)?;
        let decoder = rw(c, slot);
        call_utk_set_state(c, decoder, s)?;
        Ok(())
    })
}

fn utk_restart(c: &mut Cpu, decoder: u32, s: u32, first: bool, version: i32) -> R<()> {
    let from_v3 = version >= 3;
    let restart = if !first {
        Restart::Resume
    } else if from_v3 {
        Restart::FirstV3
    } else {
        Restart::First
    };
    restart_state(c, decoder, s, restart)?;
    call_utk_set_state(c, decoder, s)?;
    call_utk_set_mode(c, decoder, u32::from(from_v3))?;
    Ok(())
}

/// `int SND_DecUtk_DecodeStream(DecUtkStream *d, int n, int, short **out)` (0x3c96f0,
/// `SFILTER_unpackmtpf`): release the samples consumed by the last call to the stream, then
/// decode `n` samples through `SND_UtkDecode`, each time the decoder runs dry popping the next
/// block (`SNDSTRM_PopBlock`) and restarting the decoder on it (`utk_restart`, then
/// `SND_UtkSetInput(decoder, block + 1, frames * 4, frames)`). When the stream ends the rest of
/// the output is cleared (only if something was decoded since the last release). Returns the
/// number of samples decoded.
pub fn dec_utk_decode_stream(c: &mut Cpu, d: u32, n: u32, out: u32) -> R<u32> {
    let at = |o: u32| d.wrapping_add(o);
    // The new state at s, the current at s + 0x10, the output cursor at s + 0x20, the pop's
    // "last block" word at s + 0x24.
    lend(c, 0x30, |c, s| {
        let cursor = s.wrapping_add(0x20);
        let last = s.wrapping_add(0x24);
        ww(c, cursor, out);
        let prev = rw(c, at(DS_PREV));
        if prev != 0 {
            let stream = rw(c, at(DS_HANDLE));
            let channel = rb(c, at(DS_CHANNEL));
            crate::sndstrm::call_adapt_release_bytes(c, stream, channel, prev)?;
            ww(c, at(DS_PREV), 0);
        }
        let mut n = n as i32;
        let mut total: u32 = 0;
        while n > 0 {
            let decoder = rw(c, at(DS_DECODER));
            let got = call_utk_decode(c, decoder, cursor, n as u32)? as i32;
            let moved = rw(c, cursor).wrapping_add((got as u32) << 2);
            let position = c.bus.read16(at(DS_CURRENT)) as u32;
            total = total.wrapping_add(got as u32);
            wh(c, at(DS_CURRENT), position.wrapping_add(got as u32));
            let prev = rw(c, at(DS_PREV)).wrapping_add(got as u32);
            ww(c, cursor, moved);
            ww(c, at(DS_PREV), prev);
            let dry = got < n;
            n = n.wrapping_sub(got);
            if !dry {
                continue;
            }
            let stream = rw(c, at(DS_HANDLE));
            let channel = rb(c, at(DS_CHANNEL));
            let block =
                crate::sndstrm::call_adapt_pop_block(c, stream, channel, at(DS_TOTAL), last)?;
            ww(c, at(DS_PSAMPLE), block);
            if block == 0 {
                if n > 0 && rw(c, at(DS_PREV)) != 0 {
                    let dst = rw(c, cursor);
                    mem_zero(c, dst, n as u32);
                }
                ww(c, at(DS_TOTAL), 0);
                n = 0;
                continue;
            }
            wh(c, at(DS_CURRENT), 0);
            let version = rw(c, at(DS_VERSION)) as i32;
            let first = rw(c, last) == 0;
            let decoder = rw(c, at(DS_DECODER));
            utk_restart(c, decoder, s, first, version)?;
            let frames = rw(c, at(DS_TOTAL));
            let decoder = rw(c, at(DS_DECODER));
            let block = rw(c, at(DS_PSAMPLE));
            feed_utk(c, decoder, block.wrapping_add(1), frames)?;
        }
        Ok(total)
    })
}

/// `void SND_Pcm16ToFloatScalar(int n, short *src, float *dst)` (0x3c9da0): `n` samples
/// converted one at a time: the `n & 3` leading ones, then (for `n >= 4`) groups of four up to
/// `dst + 4 n`. Conversions are exact (`cvt.s.w` of a halfword).
pub fn pcm16_to_float_scalar(c: &mut Cpu, n: u32, src: u32, dst: u32) {
    with_output(c, dst, n, |bus, mut out| {
        let mut from = src;
        let mut to = dst;
        for _ in 0..(n & 3) {
            let v = bus.read16(from) as i16 as i32;
            out.write(bus, to, FpuF32::from_i32(v).0);
            from = from.wrapping_add(2);
            to = to.wrapping_add(4);
        }
        if (n as i32) >= 4 {
            let end = dst.wrapping_add(n << 2);
            loop {
                let mut v = [0i32; 4];
                for (k, v) in v.iter_mut().enumerate() {
                    *v = bus.read16(from.wrapping_add(2 * k as u32)) as i16 as i32;
                }
                for (k, v) in v.iter().enumerate() {
                    out.write(bus, to.wrapping_add(4 * k as u32), FpuF32::from_i32(*v).0);
                }
                to = to.wrapping_add(16);
                from = from.wrapping_add(8);
                if to == end {
                    break;
                }
            }
        }
    });
}

/// `void SND_Pcm16ToFloat(int n, short *src, float *dst)` (0x3c9e50, `MIXI_convert16ToFloat`):
/// int16 to float. A `src` that is not 8-byte aligned or a `dst` that is not 16-byte aligned
/// goes through the scalar routine whole. Otherwise a `n & 15` remainder goes through it first,
/// placed after the first `n & 0x7ff0` samples, and sixteen samples at a time are converted
/// (the VU0 `itof` blocks; at least one block runs, as the loop is bottom-tested) for the
/// `n & 0x7ff0` samples (all of `n` when it is a multiple of 16). The vector registers the old
/// body left behind are not reproduced.
pub fn pcm16_to_float(c: &mut Cpu, n: u32, src: u32, dst: u32) -> R<()> {
    if src & 7 != 0 || dst & 0xf != 0 {
        call_pcm16_to_float_scalar(c, n, src, dst)?;
        return Ok(());
    }
    let mut blocks = n;
    let rest = n & 0xf;
    if rest != 0 {
        blocks = n & 0x7ff0;
        call_pcm16_to_float_scalar(
            c,
            rest,
            src.wrapping_add(blocks << 1),
            dst.wrapping_add(blocks << 2),
        )?;
        if (blocks as i32) <= 0 {
            return Ok(());
        }
    }
    let mut left = blocks as i32;
    with_output(c, dst, blocks.max(16), |bus, mut out| {
        let mut from = src;
        let mut to = dst;
        loop {
            let mut v = [0i32; 16];
            for (k, v) in v.iter_mut().enumerate() {
                *v = bus.read16(from.wrapping_add(2 * k as u32)) as i16 as i32;
            }
            for (k, v) in v.iter().enumerate() {
                out.write(bus, to.wrapping_add(4 * k as u32), FpuF32::from_i32(*v).0);
            }
            left = left.wrapping_sub(16);
            from = from.wrapping_add(0x20);
            if left <= 0 {
                break;
            }
            to = to.wrapping_add(0x40);
        }
    });
    Ok(())
}

/// The one-shot PCM16 decoder object: the samples, the frame position, the frame count and the
/// 16-bit flag.
const DP_SAMPLES: u32 = 0x1c;
const DP_POS: u32 = 0x20;
const DP_TOTAL: u32 = 0x24;
const DP_BITS16: u32 = 0x28;

/// `int SND_DecPcm16_DecodeMem(DecPcm16 *d, int n, int, float *buf)` (0x3c9a00,
/// `SFILTER_unpackf`): convert `n` frames from the current position to floats in `buf`
/// (`SND_Pcm16ToFloat`, only when the 16-bit flag is set), clearing what lies past the frame
/// count (`memset`). Returns 1, or -1 when the position is already at the end.
pub fn dec_pcm16_decode_mem(c: &mut Cpu, d: u32, n: u32, buf: u32) -> R<u32> {
    let at = |o: u32| d.wrapping_add(o);
    let pos = rw(c, at(DP_POS));
    let total = rw(c, at(DP_TOTAL));
    if pos >= total {
        return Ok(u32::MAX);
    }
    let next = pos.wrapping_add(n);
    ww(c, at(DP_POS), next);
    if next < total {
        if rw(c, at(DP_BITS16)) != 0 {
            let samples = rw(c, at(DP_SAMPLES)).wrapping_add(pos << 1);
            call_pcm16_to_float(c, n, samples, buf)?;
        }
        return Ok(1);
    }
    let first = total.wrapping_sub(pos);
    if rw(c, at(DP_BITS16)) != 0 {
        let samples = rw(c, at(DP_SAMPLES)).wrapping_add(pos << 1);
        call_pcm16_to_float(c, first, samples, buf)?;
    }
    let rest = n.wrapping_sub(first);
    mem_zero(c, buf.wrapping_add(first << 2), rest << 2);
    Ok(1)
}

// --- Register adapters (the override table's entries). -------------------------------------

/// Leave with `r` as the result, returning to `ra`; nothing when a callee unwound.
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// As [`done`] for a function without a result (`v0` is left alone).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_eaxa_decode_blocks(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = eaxa_decode_blocks(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_eaxa_set_history(c: &mut Cpu) {
    eaxa_set_history(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_utk_decode_excitation(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = utk_decode_excitation(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done_void(c, ra, r);
}

fn a_utk_read_bits(c: &mut Cpu) {
    let v = utk_read_bits(c, arg(c, 0), arg(c, 1));
    set_ret(c, v);
    ret(c);
}

fn a_utk_skip_bits(c: &mut Cpu) {
    utk_skip_bits(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_utk_interpolate(c: &mut Cpu) {
    utk_interpolate(c, arg(c, 0));
    ret(c);
}

fn a_utk_rc_to_lpc(c: &mut Cpu) {
    utk_rc_to_lpc(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_utk_synthesize(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = utk_synthesize(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_void(c, ra, r);
}

/// Native decoders defer loans to their writers and return None.
/// Other stages need the mixer buffers plus the private decoder at
/// this node, or just the buffers when the address is zero.
pub(super) fn private_decoder(c: &mut Cpu, method: u32, node: u32) -> Option<u32> {
    let (native, offset) = match method {
        PCM16_MEM_DECODE => (native_port!(PCM16_MEM_DECODE, a_dec_pcm16_decode_mem), 0),
        PCM16_LOOP_DECODE => (native_port!(PCM16_LOOP_DECODE, a_dec_pcm16_decode_loop), 0),
        PCM16_STREAM_DECODE => (
            native_port!(PCM16_STREAM_DECODE, a_dec_pcm16_decode_stream),
            0,
        ),
        UTK_MEM_DECODE => (
            native_port!(UTK_MEM_DECODE, a_dec_utk_decode_mem),
            DM_DECODER,
        ),
        UTK_LOOP_DECODE => (
            native_port!(UTK_LOOP_DECODE, a_dec_utk_decode_loop),
            DU_DECODER,
        ),
        UTK_STREAM_DECODE => (
            native_port!(UTK_STREAM_DECODE, a_dec_utk_decode_stream),
            DS_DECODER,
        ),
        EAXA_MEM_DECODE => (
            native_port!(EAXA_MEM_DECODE, a_dec_eaxa_decode_mem),
            EM_DECODER,
        ),
        EAXA_LOOP_DECODE => (
            native_port!(EAXA_LOOP_DECODE, a_dec_eaxa_decode_loop),
            DU_DECODER,
        ),
        EAXA_STREAM_DECODE => (
            native_port!(EAXA_STREAM_DECODE, a_dec_eaxa_decode_stream),
            DX_DECODER,
        ),
        _ => (false, 0),
    };
    if native {
        None
    } else if offset == 0 {
        Some(0)
    } else {
        Some(rw(c, node.wrapping_add(offset)))
    }
}

fn a_dec_utk_decode_mem(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dec_utk_decode_mem(c, arg(c, 0), arg(c, 1), arg(c, 3));
    done(c, ra, r);
}

fn a_utk_set_mode(c: &mut Cpu) {
    utk_set_mode(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_utk_lpc_filter(c: &mut Cpu) {
    utk_lpc_filter(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    ret(c);
}

fn a_utk_decode_frame(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = utk_decode_frame(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_utk_decode(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = utk_decode(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done(c, ra, r);
}

fn a_dec_utk_decode_loop(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dec_utk_decode_loop(c, arg(c, 0), arg(c, 1), arg(c, 3));
    done(c, ra, r);
}

fn a_dec_eaxa_decode_stream(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dec_eaxa_decode_stream(c, arg(c, 0), arg(c, 1), arg(c, 3));
    done(c, ra, r);
}

fn a_eaxa_decode(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = eaxa_decode(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done(c, ra, r);
}

fn a_eaxa_set_input(c: &mut Cpu) {
    let v = eaxa_set_input(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    set_ret(c, v);
    ret(c);
}

fn a_utk_parse_header(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = utk_parse_header(c, arg(c, 1), arg(c, 2), arg(c, 3));
    done_void(c, ra, r);
}

fn a_utk_set_input(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = utk_set_input(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done(c, ra, r);
}

fn a_dec_utk_init_mem(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dec_utk_init_mem(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_utk_set_state(c: &mut Cpu) {
    utk_set_state(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_dec_alloc_thunk(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dec_alloc_thunk(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done(c, ra, r);
}

fn a_dec_free_thunk(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dec_free_thunk(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done(c, ra, r);
}

fn a_dec_utk_free(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = dec_utk_free(c, arg(c, 0)) {
        if let Some(v) = v {
            set_ret(c, v);
        }
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_utk_alloc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = utk_alloc(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done(c, ra, r);
}

fn a_utk_free(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = utk_free(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done(c, ra, r);
}

/// As [`done`] for a function whose result is a callee's, when it made a call (`v0` is left
/// alone otherwise).
fn done_opt(c: &mut Cpu, ra: u64, r: R<Option<u32>>) {
    if let Ok(v) = r {
        if let Some(v) = v {
            set_ret(c, v);
        }
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_utk_reset(c: &mut Cpu) {
    let v = utk_reset(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_utk_get_state(c: &mut Cpu) {
    let v = utk_get_state(c, arg(c, 0), arg(c, 1));
    set_ret(c, v);
    ret(c);
}

fn a_dec_utk_free_loop(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dec_utk_free_loop(c, arg(c, 0));
    done_opt(c, ra, r);
}

fn a_dec_utk_free_stream(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dec_utk_free_stream(c, arg(c, 0));
    done_opt(c, ra, r);
}

fn a_dec_eaxa_free_stream(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dec_eaxa_free_stream(c, arg(c, 0));
    done_opt(c, ra, r);
}

fn a_dec_eaxa_free_loop(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dec_eaxa_free_loop(c, arg(c, 0));
    done_opt(c, ra, r);
}

fn a_eaxa_alloc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = eaxa_alloc(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done(c, ra, r);
}

fn a_eaxa_free(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = eaxa_free(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done(c, ra, r);
}

fn a_eaxa_reset(c: &mut Cpu) {
    let v = eaxa_reset(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_dec_set_alloc_func(c: &mut Cpu) {
    dec_set_alloc_func(c, arg(c, 0));
    ret(c);
}

fn a_dec_set_free_func(c: &mut Cpu) {
    dec_set_free_func(c, arg(c, 0));
    ret(c);
}

/// The history pair comes back in `v0` whole (the 64-bit result of a two-float struct); the
/// floats are also left in `f0` (`sample2`) and `f1` (`sample1`) as the old body left them.
fn a_eaxa_get_history(c: &mut Cpu) {
    let v = eaxa_get_history(c, arg(c, 0));
    c.g[V0][0] = v;
    c.f[0] = (v >> 32) as u32;
    c.f[1] = v as u32;
    ret(c);
}

fn a_dec_utk_init_loop(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dec_utk_init_loop(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_dec_eaxa_init_loop(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dec_eaxa_init_loop(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_dec_eaxa_init_stream(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dec_eaxa_init_stream(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_dec_utk_init_stream(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dec_utk_init_stream(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_dec_utk_decode_stream(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dec_utk_decode_stream(c, arg(c, 0), arg(c, 1), arg(c, 3));
    done(c, ra, r);
}

fn a_pcm16_to_float_scalar(c: &mut Cpu) {
    pcm16_to_float_scalar(c, arg(c, 0), arg(c, 1), arg(c, 2));
    ret(c);
}

fn a_pcm16_to_float(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = pcm16_to_float(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_void(c, ra, r);
}

fn a_dec_pcm16_decode_mem(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dec_pcm16_decode_mem(c, arg(c, 0), arg(c, 1), arg(c, 3));
    done(c, ra, r);
}

// --- Third list: PCM16, EA-XA memory and loop decoders, raw blocks, position getters. -------

/// The streamed PCM16 decoder object: the block's samples, the frame count of the block (the
/// first block is fetched because it starts at -1), the position in it, the stream, the frames
/// handed out and not yet released, the 16-bit flag and the stream's channel (a byte).
const PS_SAMPLE: u32 = 0x1c;
const PS_TOTAL: u32 = 0x20;
const PS_CURRENT: u32 = 0x24;
const PS_STREAM: u32 = 0x28;
const PS_HANDED: u32 = 0x2c;
const PS_BITS16: u32 = 0x30;
const PS_CHANNEL: u32 = 0x31;
/// The looping PCM16 decoder object (`DP_SAMPLES`, `DP_POS` as for the one-shot one): the loop's
/// first and last frame and the 16-bit flag.
const PL_START: u32 = 0x24;
const PL_END: u32 = 0x28;
const PL_BITS16: u32 = 0x2c;
/// The one-shot EA-XA decoder object: the ADPCM decoder, the samples, their frame count and the
/// position.
const EM_DECODER: u32 = 0x1c;
const EM_SAMPLES: u32 = 0x20;
const EM_TOTAL: u32 = 0x24;
const EM_POS: u32 = 0x28;
/// The looping EA-XA decoder object (`DU_*` for the decoder, position, loop range and loop data,
/// `DX_VERSION_LOOP`): the codec version below 3 keeps the sample data (`+0x34`), whether the
/// start of the loop was fed (`+0x40`) and met (`+0x3c`), the sustain range (`+0x44`, `+0x48`) and
/// the decoder history saved there (`+0x4c`, `+0x50`).
const XL_SAMPLE: u32 = 0x34;
const XL_START_MET: u32 = 0x3c;
const XL_FED: u32 = 0x40;
const XL_SUSTAIN_START: u32 = 0x44;
const XL_SUSTAIN_END: u32 = 0x48;
const XL_HIST1: u32 = 0x4c;
const XL_HIST2: u32 = 0x50;
/// The decoders' tables of callbacks in the game image: the one-shot and looping PCM16 decoders'
/// decode functions and position getters, the one-shot EA-XA decoder's decode, free and position
/// getter.
const PCM16_MEM_DECODE: u32 = 0x003c_9a00;
const PCM16_MEM_GET_POS: u32 = 0x003c_99f8;
const PCM16_LOOP_DECODE: u32 = 0x003c_9b10;
const PCM16_LOOP_GET_POS: u32 = 0x003c_9b08;
const PCM16_STREAM_DECODE: u32 = 0x003c_9c08;
const EAXA_MEM_DECODE: u32 = 0x003c_9f58;
const EAXA_MEM_FREE: u32 = 0x003c_a000;
const EAXA_MEM_GET_POS: u32 = 0x003c_9ff8;

/// `int SND_DecUtk_GetPosMem(DecUtk *d)` (0x3c9358): the position (`+0x20`).
pub fn dec_utk_get_pos_mem(c: &mut Cpu, d: u32) -> u32 {
    rw(c, d.wrapping_add(DU_POS))
}

/// `int SND_DecUtk_GetPosLoop(DecUtk *d)` (0x3c9518): the position (`+0x20`).
pub fn dec_utk_get_pos_loop(c: &mut Cpu, d: u32) -> u32 {
    rw(c, d.wrapping_add(DU_POS))
}

/// `int SND_DecEaxa_GetPosMem(DecEaxa *d)` (0x3c9ff8): the position (`+0x28`).
pub fn dec_eaxa_get_pos_mem(c: &mut Cpu, d: u32) -> u32 {
    rw(c, d.wrapping_add(EM_POS))
}

/// `int SND_DecEaxa_GetPosLoop(DecEaxa *d)` (0x3ca358): the position (`+0x20`).
pub fn dec_eaxa_get_pos_loop(c: &mut Cpu, d: u32) -> u32 {
    rw(c, d.wrapping_add(DU_POS))
}

/// `void SND_DecPcm16_InitMem(DecPcm16 *d, Cfg *cfg)` (0x3c9ac8, `SFILTER_unpackfinit`): the
/// one-shot decoder starts at frame 0 over the cfg's samples (`+0`) with its frame count (`+0xc`)
/// and 16-bit flag (`+0x18`); the cfg's get-position slot (`+0x28`) gets 0x3c99f8. The decode
/// callback is 0x3c9a00; no free callback (`+4` is cleared).
pub fn dec_pcm16_init_mem(c: &mut Cpu, d: u32, cfg: u32) {
    let at = |o: u32| d.wrapping_add(o);
    ww(c, d, PCM16_MEM_DECODE);
    let samples = rw(c, cfg);
    ww(c, at(DP_POS), 0);
    ww(c, at(DP_SAMPLES), samples);
    let total = rw(c, cfg.wrapping_add(0xc));
    ww(c, at(DP_TOTAL), total);
    let bits16 = rw(c, cfg.wrapping_add(0x18));
    ww(c, at(DP_BITS16), bits16);
    ww(c, cfg.wrapping_add(CFG_GET_POS), PCM16_MEM_GET_POS);
    ww(c, at(4), 0);
}

/// `void SND_DecPcm16_InitLoop(DecPcm16 *d, Cfg *cfg)` (0x3c9bc8, `SFILTER_unpacklfinit`): the
/// looping decoder starts at frame 0 over the cfg's samples (`+0`) with the loop's first and
/// last frame (`+0x10`, `+0x14`) and the 16-bit flag (`+0x18`); the cfg's get-position slot gets
/// 0x3c9b08. The decode callback is 0x3c9b10.
pub fn dec_pcm16_init_loop(c: &mut Cpu, d: u32, cfg: u32) {
    let at = |o: u32| d.wrapping_add(o);
    ww(c, d, PCM16_LOOP_DECODE);
    let samples = rw(c, cfg);
    ww(c, at(DP_POS), 0);
    ww(c, at(DP_SAMPLES), samples);
    let start = rw(c, cfg.wrapping_add(CFG_LOOP_START));
    ww(c, at(PL_START), start);
    let end = rw(c, cfg.wrapping_add(CFG_LOOP_END));
    ww(c, at(PL_END), end);
    let bits16 = rw(c, cfg.wrapping_add(0x18));
    ww(c, at(PL_BITS16), bits16);
    ww(c, cfg.wrapping_add(CFG_GET_POS), PCM16_LOOP_GET_POS);
}

/// `void SND_DecPcm16_InitStream(DecPcm16Stream *d, StreamDesc *desc)` (0x3c9d28,
/// `SFILTER_unpackpfinit`): set up a packet-fed PCM16 decoder for the voice `desc+0x1c`: the
/// decode callback (0x3c9c08), the stream of the voice's master channel (`+0x28`) and its
/// sub-voice index (`+0x31`, a byte), the 16-bit flag (`desc+0x18`, a byte, to `+0x30`), no block
/// (frame count -1, position 0, no samples) and nothing handed out.
pub fn dec_pcm16_init_stream(c: &mut Cpu, d: u32, desc: u32) -> R<()> {
    let at = |o: u32| d.wrapping_add(o);
    ww(c, d, PCM16_STREAM_DECODE);
    let voice = rw(c, desc.wrapping_add(0x1c));
    let master = crate::snd_ee::call_voice_get_master_channel(c, voice)?;
    let stream = crate::sndstrm::call_adapt_find_by_channel(c, master)?;
    ww(c, at(PS_STREAM), stream);
    let voice = rw(c, desc.wrapping_add(0x1c));
    let sub = crate::snd_ee::call_voice_get_sub_index(c, voice)?;
    wb(c, at(PS_CHANNEL), sub);
    ww(c, at(PS_TOTAL), u32::MAX);
    ww(c, at(PS_SAMPLE), 0);
    ww(c, at(PS_CURRENT), 0);
    let bits16 = rb(c, desc.wrapping_add(0x18));
    ww(c, at(PS_HANDED), 0);
    wb(c, at(PS_BITS16), bits16);
    Ok(())
}

/// `int SND_DecPcm16_DecodeLoop(DecPcm16 *d, int n, int, float *buf)` (0x3c9b10,
/// `SFILTER_unpacklf`): convert `n` frames to floats in `buf` (`SND_Pcm16ToFloat`, only when the
/// 16-bit flag is set), in runs up to the loop's last frame and wrapping to its first. Returns 1.
pub fn dec_pcm16_decode_loop(c: &mut Cpu, d: u32, n: u32, buf: u32) -> R<u32> {
    let at = |o: u32| d.wrapping_add(o);
    let mut n = n as i32;
    let mut buf = buf;
    while n > 0 {
        let pos = rw(c, at(DP_POS));
        let end = rw(c, at(PL_END));
        let mut run = end.wrapping_sub(pos).wrapping_add(1) as i32;
        if n < run {
            run = n;
        }
        if rw(c, at(PL_BITS16)) != 0 {
            let samples = rw(c, at(DP_SAMPLES)).wrapping_add(pos << 1);
            call_pcm16_to_float(c, run as u32, samples, buf)?;
        }
        let pos = rw(c, at(DP_POS)).wrapping_add(run as u32);
        let end = rw(c, at(PL_END));
        buf = buf.wrapping_add((run as u32) << 2);
        n = n.wrapping_sub(run);
        ww(c, at(DP_POS), pos);
        if end < pos {
            let start = rw(c, at(PL_START));
            ww(c, at(DP_POS), start);
        }
    }
    Ok(1)
}

/// `int SND_DecPcm16_DecodeStream(DecPcm16Stream *d, int n, int, float *buf)` (0x3c9c08,
/// `SFILTER_unpackpf`): release the frames handed out by the last call to the stream, then
/// convert `n` frames: the rest of the current block (`SND_Pcm16ToFloat`, only when the 16-bit
/// flag is set), then block after block popped from the stream (`SNDSTRM_PopBlock`, which also
/// gives the block's frame count). When the stream is dry the rest of the output is cleared (only
/// if something was handed out since the last release). Returns the frames handed out.
pub fn dec_pcm16_decode_stream(c: &mut Cpu, d: u32, n: u32, buf: u32) -> R<u32> {
    let at = |o: u32| d.wrapping_add(o);
    lend(c, 0x10, |c, s| {
        // The pop's frame count is at s, its extra word at s + 4.
        let handed = rw(c, at(PS_HANDED));
        if handed != 0 {
            let stream = rw(c, at(PS_STREAM));
            let channel = rb(c, at(PS_CHANNEL));
            crate::sndstrm::call_adapt_release_bytes(c, stream, channel, handed)?;
            ww(c, at(PS_HANDED), 0);
        }
        let mut n = n as i32;
        let mut buf = buf;
        if n > 0 {
            loop {
                let cur = rw(c, at(PS_CURRENT)) as i32;
                let total = rw(c, at(PS_TOTAL)) as i32;
                if cur >= total {
                    let stream = rw(c, at(PS_STREAM));
                    let channel = rb(c, at(PS_CHANNEL));
                    let block = crate::sndstrm::call_adapt_pop_block(
                        c,
                        stream,
                        channel,
                        s,
                        s.wrapping_add(4),
                    )?;
                    ww(c, at(PS_SAMPLE), block);
                    if block == 0 {
                        if rw(c, at(PS_HANDED)) != 0 {
                            mem_zero(c, buf, (n as u32) << 2);
                        }
                        break;
                    }
                    let frames = rw(c, s);
                    ww(c, at(PS_CURRENT), 0);
                    ww(c, at(PS_TOTAL), frames);
                }
                let pos = rw(c, at(PS_CURRENT));
                let total = rw(c, at(PS_TOTAL));
                let mut run = total.wrapping_sub(pos) as i32;
                if n < run {
                    run = n;
                }
                if rb(c, at(PS_BITS16)) != 0 {
                    let samples = rw(c, at(PS_SAMPLE)).wrapping_add(pos << 1);
                    call_pcm16_to_float(c, run as u32, samples, buf)?;
                }
                let pos = rw(c, at(PS_CURRENT)).wrapping_add(run as u32);
                let handed = rw(c, at(PS_HANDED)).wrapping_add(run as u32);
                buf = buf.wrapping_add((run as u32) << 2);
                n = n.wrapping_sub(run);
                ww(c, at(PS_CURRENT), pos);
                ww(c, at(PS_HANDED), handed);
                if n <= 0 {
                    break;
                }
            }
        }
        Ok(rw(c, at(PS_HANDED)))
    })
}

/// `int SND_DecEaxa_DecodeMem(DecEaxaMem *d, int n, int, float *buf)` (0x3c9f58,
/// `SFILTER_unpackxaf`): decode up to `n` samples of the one-shot EA-XA sample with
/// `SND_EaxaDecode` into `buf` (the output cursor lives in scratch), count them in the position
/// and clear what the decoder did not fill (`memset`). Returns `n` after a short decode (the
/// cleared remainder counts as delivered), the decoded count otherwise, or -1 when the position
/// is already at the end.
pub fn dec_eaxa_decode_mem(c: &mut Cpu, d: u32, n: u32, buf: u32) -> R<u32> {
    let at = |o: u32| d.wrapping_add(o);
    lend(c, 0x10, |c, s| {
        let pos = rw(c, at(EM_POS)) as i32;
        let total = rw(c, at(EM_TOTAL)) as i32;
        ww(c, s, buf);
        if !(pos < total) {
            return Ok(u32::MAX);
        }
        let decoder = rw(c, at(EM_DECODER));
        let got = call_eaxa_decode(c, decoder, s, n)? as i32;
        let cursor = rw(c, s);
        let zero_from = cursor.wrapping_add((got as u32) << 2);
        let pos = rw(c, at(EM_POS)).wrapping_add(got as u32);
        ww(c, at(EM_POS), pos);
        ww(c, s, zero_from);
        if got < n as i32 {
            let rest = (n as i32).wrapping_sub(got);
            mem_zero(c, zero_from, (rest as u32) << 2);
            return Ok(got.wrapping_add(rest) as u32);
        }
        Ok(got as u32)
    })
}

/// `void SND_DecEaxa_Free(DecEaxaMem *d)` (0x3ca000, `SFILTER_unpackxafrestore`): free the ADPCM
/// decoder at `+0x1c` when there is one. The result is `SND_EaxaFree`'s (`None`: not called).
pub fn dec_eaxa_free_mem(c: &mut Cpu, d: u32) -> R<Option<u32>> {
    free_xa_node(c, d)
}

/// `int SND_DecEaxa_InitMem(DecEaxaMem *d, Cfg *cfg)` (0x3ca028, `SFILTER_unpackxafinit`): set up
/// the one-shot EA-XA decoder: the callbacks (decode 0x3c9f58, free 0x3ca000), the cfg's samples
/// (`+0`) and frame count (`+0xc`), position 0, a fresh ADPCM decoder (`SND_EaxaAlloc(0xa8)`,
/// `SND_EaxaReset`) fed the samples (`SND_EaxaSetInput(decoder, samples, frames * 4, frames)`).
/// The cfg's get-position slot gets 0x3c9ff8. Returns what `SND_EaxaSetInput` returned.
pub fn dec_eaxa_init_mem(c: &mut Cpu, d: u32, cfg: u32) -> R<u32> {
    let at = |o: u32| d.wrapping_add(o);
    ww(c, d, EAXA_MEM_DECODE);
    ww(c, at(4), EAXA_MEM_FREE);
    let samples = rw(c, cfg);
    ww(c, at(EM_SAMPLES), samples);
    let frames = rw(c, cfg.wrapping_add(0xc));
    ww(c, at(EM_POS), 0);
    ww(c, at(EM_TOTAL), frames);
    let memory = call_eaxa_alloc(c, 0xa8, 0, 0, 0)?;
    let decoder = call_eaxa_reset(c, memory)?;
    ww(c, at(EM_DECODER), decoder);
    ww(c, cfg.wrapping_add(CFG_GET_POS), EAXA_MEM_GET_POS);
    let frames = rw(c, at(EM_TOTAL));
    let samples = rw(c, at(EM_SAMPLES));
    let decoder = rw(c, at(EM_DECODER));
    feed_xa(c, decoder, samples, frames)
}

/// `int SND_DecEaxa_DecodeLoop(DecEaxaLoop *d, int n, int, float *buf)` (0x3ca0b8,
/// `SFILTER_unpackxalf`): decode `n` samples of a looping EA-XA sample through `SND_EaxaDecode`,
/// refeeding the loop whenever the decoder runs dry. From codec version 3 the loop data
/// (`+0x2c`) is refed from the loop start (`+0x24`) to its end (`+0x28`). Older codecs work in
/// 28-sample blocks of 15 bytes: the first call feeds the sample up to the block before the
/// sustain start (`+0x44`); when the decoder runs dry the position goes back to that block and the
/// blocks up to the sustain end (`+0x48`) are fed again, the first time saving the decoder's
/// history (`+0x4c`, `+0x50`: `SND_EaxaGetHistory`) and decoding on, later restoring it
/// (`SND_EaxaSetHistory`) and decoding the blocks' lead-in into scratch. Returns the samples
/// decoded.
pub fn dec_eaxa_decode_loop(c: &mut Cpu, d: u32, n: u32, buf: u32) -> R<u32> {
    let at = |o: u32| d.wrapping_add(o);
    lend(c, 0x120, |c, s| {
        // The output cursor at s + 0xa0, the scratch cursor at s + 0xa4, the scratch samples at
        // s + 0x18 and the history pair for `SND_EaxaSetHistory` at s.
        let cursor = s.wrapping_add(0xa0);
        ww(c, cursor, buf);
        let mut n = n as i32;
        let mut used: i32 = 0;
        if (rw(c, at(DX_VERSION_LOOP)) as i32) < 3 {
            if rw(c, at(XL_FED)) == 0 {
                let start = rw(c, at(XL_SUSTAIN_START)) as i32;
                let k = idiv(start, 0x1c).wrapping_mul(0x1c);
                let decoder = rw(c, at(DU_DECODER));
                let sample = rw(c, at(XL_SAMPLE));
                feed_xa(c, decoder, sample, k as u32)?;
                ww(c, at(XL_FED), 1);
            }
            while n != 0 {
                let decoder = rw(c, at(DU_DECODER));
                let got = call_eaxa_decode(c, decoder, cursor, n as u32)? as i32;
                let moved = rw(c, cursor).wrapping_add((got as u32) << 2);
                let pos = rw(c, at(DU_POS)).wrapping_add(got as u32);
                used = used.wrapping_add(got);
                ww(c, cursor, moved);
                ww(c, at(DU_POS), pos);
                let dry = got < n;
                n = n.wrapping_sub(got);
                if !dry {
                    continue;
                }
                let start = rw(c, at(XL_SUSTAIN_START)) as i32;
                let end = rw(c, at(XL_SUSTAIN_END));
                let lead = start.wrapping_rem(0x1c);
                let block_start = start.wrapping_sub(lead);
                ww(c, at(DU_POS), block_start as u32);
                let blocks = idiv(block_start, 0x1c);
                let count = end.wrapping_sub(block_start as u32).wrapping_add(1);
                let sample = rw(c, at(XL_SAMPLE));
                let from = sample.wrapping_add((blocks.wrapping_mul(15)) as u32);
                let decoder = rw(c, at(DU_DECODER));
                feed_xa(c, decoder, from, count)?;
                if rw(c, at(XL_START_MET)) != 0 {
                    let h1 = rw(c, at(XL_HIST1));
                    let h2 = rw(c, at(XL_HIST2));
                    ww(c, s, h1);
                    ww(c, s.wrapping_add(4), h2);
                    let decoder = rw(c, at(DU_DECODER));
                    call_eaxa_set_history(c, decoder, s)?;
                    let scratch_cursor = s.wrapping_add(0xa4);
                    ww(c, scratch_cursor, s.wrapping_add(0x18));
                    let decoder = rw(c, at(DU_DECODER));
                    let got = call_eaxa_decode(c, decoder, scratch_cursor, lead as u32)?;
                    let pos = rw(c, at(DU_POS)).wrapping_add(got);
                    ww(c, at(DU_POS), pos);
                } else {
                    let decoder = rw(c, at(DU_DECODER));
                    call_eaxa_get_history(c, decoder)?;
                    // The two floats come back in `v0`: `sample1` in the low word.
                    let pair = c.g[V0][0];
                    ww(c, at(XL_HIST1), pair as u32);
                    ww(c, at(XL_HIST2), (pair >> 32) as u32);
                    let decoder = rw(c, at(DU_DECODER));
                    let got = call_eaxa_decode(c, decoder, cursor, n as u32)? as i32;
                    let moved = rw(c, cursor).wrapping_add((got as u32) << 2);
                    let pos = rw(c, at(DU_POS)).wrapping_add(got as u32);
                    ww(c, cursor, moved);
                    ww(c, at(DU_POS), pos);
                    n = n.wrapping_sub(got);
                    ww(c, at(XL_START_MET), 1);
                    used = used.wrapping_add(got);
                }
            }
        } else if n > 0 {
            loop {
                let decoder = rw(c, at(DU_DECODER));
                let got = call_eaxa_decode(c, decoder, cursor, n as u32)? as i32;
                let moved = rw(c, cursor).wrapping_add((got as u32) << 2);
                let pos = rw(c, at(DU_POS)).wrapping_add(got as u32);
                n = n.wrapping_sub(got);
                ww(c, cursor, moved);
                ww(c, at(DU_POS), pos);
                used = used.wrapping_add(got);
                if got < n {
                    let start = rw(c, at(DU_LOOP_START));
                    let end = rw(c, at(DU_LOOP_END));
                    let data = rw(c, at(DU_DATA));
                    let count = end.wrapping_sub(start).wrapping_add(1);
                    ww(c, at(DU_POS), start);
                    let decoder = rw(c, at(DU_DECODER));
                    feed_xa(c, decoder, data, count)?;
                }
                if n <= 0 {
                    break;
                }
            }
        }
        Ok(used as u32)
    })
}

/// `void SND_EaxaDecodeRawBlock(EaxaState *st)` (0x3cc938, `process_raw_block`): a block whose
/// header byte is 0xee holds uncompressed samples, 30 big-endian halfwords after the header: the
/// first two become the history (`sample1`, `sample2`: `st+4`, `st+8`), the other 28 go to the
/// output (`st+0x10`, advanced by 0x70) as floats; the input (`st+0xc`) moves past them. Another
/// header leaves the state alone. (`v0` is left alone: the callers do not read it.)
pub fn eaxa_decode_raw_block(c: &mut Cpu, st: u32) {
    with_xa_block(c, st, |p, state| {
        if p.bus().read8(state.input) as u32 == eaxa::RAW_HEADER {
            state.pcm(p.bus(), &mut Words::guest());
        }
    });
}

// --- Register adapters of the third list. --------------------------------------------------

fn a_dec_utk_get_pos_mem(c: &mut Cpu) {
    let v = dec_utk_get_pos_mem(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_dec_utk_get_pos_loop(c: &mut Cpu) {
    let v = dec_utk_get_pos_loop(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_dec_eaxa_get_pos_mem(c: &mut Cpu) {
    let v = dec_eaxa_get_pos_mem(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_dec_eaxa_get_pos_loop(c: &mut Cpu) {
    let v = dec_eaxa_get_pos_loop(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_dec_pcm16_init_mem(c: &mut Cpu) {
    dec_pcm16_init_mem(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_dec_pcm16_init_loop(c: &mut Cpu) {
    dec_pcm16_init_loop(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_dec_pcm16_init_stream(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dec_pcm16_init_stream(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_dec_pcm16_decode_loop(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dec_pcm16_decode_loop(c, arg(c, 0), arg(c, 1), arg(c, 3));
    done(c, ra, r);
}

fn a_dec_pcm16_decode_stream(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dec_pcm16_decode_stream(c, arg(c, 0), arg(c, 1), arg(c, 3));
    done(c, ra, r);
}

fn a_dec_eaxa_decode_mem(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dec_eaxa_decode_mem(c, arg(c, 0), arg(c, 1), arg(c, 3));
    done(c, ra, r);
}

fn a_dec_eaxa_free_mem(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dec_eaxa_free_mem(c, arg(c, 0));
    done_opt(c, ra, r);
}

fn a_dec_eaxa_init_mem(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dec_eaxa_init_mem(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}

fn a_dec_eaxa_decode_loop(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dec_eaxa_decode_loop(c, arg(c, 0), arg(c, 1), arg(c, 3));
    done(c, ra, r);
}

fn a_eaxa_decode_raw_block(c: &mut Cpu) {
    eaxa_decode_raw_block(c, arg(c, 0));
    ret(c);
}

/// The replacements of this unit: (address, register adapter, name).
/// SND_Pcm16ToFloatScalar called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_pcm16_to_float_scalar(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c9da0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_pcm16_to_float_scalar)
    {
        // Added by hand so a replacement sees the output buffer.
        return crate::snd_ee::lend_mix_buffers(c, &[x2], |c| {
            ssx3_game_base::call::gcall(c, AT, [x0, x1, x2])
        });
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        pcm16_to_float_scalar(c, x0, x1, x2);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_Pcm16ToFloat called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_pcm16_to_float(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c9e50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_pcm16_to_float)
    {
        // Added by hand so a replacement sees the output buffer.
        return crate::snd_ee::lend_mix_buffers(c, &[x2], |c| {
            ssx3_game_base::call::gcall(c, AT, [x0, x1, x2])
        });
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = pcm16_to_float(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_EaxaDecodeRawBlock called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_eaxa_decode_raw_block(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cc938;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_eaxa_decode_raw_block)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        eaxa_decode_raw_block(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_EaxaDecodeBlocks called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_eaxa_decode_blocks(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cca08;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_eaxa_decode_blocks)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = eaxa_decode_blocks(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_EaxaAlloc called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_eaxa_alloc(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ccef0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_eaxa_alloc)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = eaxa_alloc(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_EaxaFree called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_eaxa_free(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ccf18;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_eaxa_free)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = eaxa_free(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_EaxaReset called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_eaxa_reset(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ccf40;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_eaxa_reset)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = eaxa_reset(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_EaxaSetInput called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_eaxa_set_input(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ccf60;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_eaxa_set_input)
    {
        // Added by hand so a replacement sees the decoder state.
        return crate::snd_ee::lend_mix_buffers(c, &[x0], |c| {
            ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3])
        });
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = eaxa_set_input(c, x0, x1, x2, x3);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_EaxaDecode called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_eaxa_decode(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ccf90;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_eaxa_decode)
    {
        // Added by hand so a replacement sees the decoder state.
        return crate::snd_ee::lend_mix_buffers(c, &[x0], |c| {
            ssx3_game_base::call::gcall(c, AT, [x0, x1, x2])
        });
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = eaxa_decode(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_EaxaGetHistory called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_eaxa_get_history(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cd138;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_eaxa_get_history)
    {
        // Added by hand so a replacement sees the decoder state.
        return crate::snd_ee::lend_mix_buffers(c, &[x0], |c| {
            ssx3_game_base::call::gcall(c, AT, [x0])
        });
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = eaxa_get_history(c, x0);
        c.g[V0][0] = v;
        c.f[0] = (v >> 32) as u32;
        c.f[1] = v as u32;
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_EaxaSetHistory called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_eaxa_set_history(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cd190;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_eaxa_set_history)
    {
        // Added by hand so a replacement sees the decoder state.
        return crate::snd_ee::lend_mix_buffers(c, &[x0], |c| {
            ssx3_game_base::call::gcall(c, AT, [x0, x1])
        });
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        eaxa_set_history(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_UtkAlloc called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_utk_alloc(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cd1a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_utk_alloc)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = utk_alloc(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_UtkFree called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_utk_free(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cd1d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_utk_free)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = utk_free(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_UtkReadBits called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_utk_read_bits(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cd1f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_utk_read_bits)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = utk_read_bits(c, x0, x1);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_UtkSkipBits called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_utk_skip_bits(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cd260;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_utk_skip_bits)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        utk_skip_bits(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_UtkDecodeExcitation called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_utk_decode_excitation(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cd2b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_utk_decode_excitation)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = utk_decode_excitation(c, x0, x1, x2, x3);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_UtkInterpolate called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_utk_interpolate(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cd518;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_utk_interpolate)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        utk_interpolate(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_UtkRcToLpc called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_utk_rc_to_lpc(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cd590;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_utk_rc_to_lpc)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        utk_rc_to_lpc(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_UtkSynthesize called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_utk_synthesize(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cd690;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_utk_synthesize)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = utk_synthesize(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_UtkDecodeFrame called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_utk_decode_frame(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cd878;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_utk_decode_frame)
    {
        // Added by hand so a replacement sees the decoder state.
        return crate::snd_ee::lend_mix_buffers(c, &[x0], |c| {
            ssx3_game_base::call::gcall(c, AT, [x0])
        });
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = utk_decode_frame(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_UtkReset called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_utk_reset(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cddb8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_utk_reset)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = utk_reset(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_UtkSetInput called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_utk_set_input(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cdde8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_utk_set_input)
    {
        // Added by hand so a replacement sees the decoder state.
        return crate::snd_ee::lend_mix_buffers(c, &[x0], |c| {
            ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3])
        });
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = utk_set_input(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_UtkDecode called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_utk_decode(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cde68;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_utk_decode)
    {
        // Added by hand so a replacement sees the decoder state.
        return crate::snd_ee::lend_mix_buffers(c, &[x0], |c| {
            ssx3_game_base::call::gcall(c, AT, [x0, x1, x2])
        });
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = utk_decode(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_UtkGetState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_utk_get_state(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ce078;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_utk_get_state)
    {
        // Added by hand so a replacement sees the decoder state.
        return crate::snd_ee::lend_mix_buffers(c, &[x1], |c| {
            ssx3_game_base::call::gcall(c, AT, [x0, x1])
        });
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = utk_get_state(c, x0, x1);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_UtkSetState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_utk_set_state(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ce0b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_utk_set_state)
    {
        // Added by hand so a replacement sees the decoder state.
        return crate::snd_ee::lend_mix_buffers(c, &[x0], |c| {
            ssx3_game_base::call::gcall(c, AT, [x0, x1])
        });
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        utk_set_state(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_UtkSetMode called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_utk_set_mode(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ce0d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_utk_set_mode)
    {
        // Added by hand so a replacement sees the decoder state.
        return crate::snd_ee::lend_mix_buffers(c, &[x0], |c| {
            ssx3_game_base::call::gcall(c, AT, [x0, x1])
        });
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        utk_set_mode(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DecSetAllocFunc called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dec_set_alloc_func(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cc918;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dec_set_alloc_func)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        dec_set_alloc_func(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DecSetFreeFunc called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dec_set_free_func(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cc928;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dec_set_free_func)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        dec_set_free_func(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_UtkParseHeader called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_utk_parse_header(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003cd6f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_utk_parse_header)
    {
        // Added by hand so a replacement sees the decoder state.
        return crate::snd_ee::lend_mix_buffers(c, &[x2], |c| {
            ssx3_game_base::call::gcall(c, AT, [0, x1, x2, x3])
        });
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [0, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = utk_parse_header(c, x1, x2, x3);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_UtkLpcFilter called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_utk_lpc_filter(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ce410;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_utk_lpc_filter)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        utk_lpc_filter(c, x0, x1, x2, x3);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (EAXA_SET_INPUT, a_eaxa_set_input, "SND_EaxaSetInput"),
    (EAXA_DECODE, a_eaxa_decode, "SND_EaxaDecode"),
    (
        EAXA_DECODE_BLOCKS,
        a_eaxa_decode_blocks,
        "SND_EaxaDecodeBlocks",
    ),
    (EAXA_SET_HISTORY, a_eaxa_set_history, "SND_EaxaSetHistory"),
    (
        UTK_DECODE_EXCITATION,
        a_utk_decode_excitation,
        "SND_UtkDecodeExcitation",
    ),
    (UTK_SET_MODE, a_utk_set_mode, "SND_UtkSetMode"),
    (0x003c_e410, a_utk_lpc_filter, "SND_UtkLpcFilter"),
    (UTK_READ_BITS, a_utk_read_bits, "SND_UtkReadBits"),
    (UTK_SKIP_BITS, a_utk_skip_bits, "SND_UtkSkipBits"),
    (UTK_INTERPOLATE, a_utk_interpolate, "SND_UtkInterpolate"),
    (UTK_RC_TO_LPC, a_utk_rc_to_lpc, "SND_UtkRcToLpc"),
    (UTK_SYNTHESIZE, a_utk_synthesize, "SND_UtkSynthesize"),
    (UTK_MEM_DECODE, a_dec_utk_decode_mem, "SND_DecUtk_DecodeMem"),
    (UTK_DECODE_FRAME, a_utk_decode_frame, "SND_UtkDecodeFrame"),
    (UTK_DECODE, a_utk_decode, "SND_UtkDecode"),
    (
        UTK_LOOP_DECODE,
        a_dec_utk_decode_loop,
        "SND_DecUtk_DecodeLoop",
    ),
    (
        EAXA_STREAM_DECODE,
        a_dec_eaxa_decode_stream,
        "SND_DecEaxa_DecodeStream",
    ),
    (0x003c_d6f0, a_utk_parse_header, "SND_UtkParseHeader"),
    (UTK_SET_INPUT, a_utk_set_input, "SND_UtkSetInput"),
    (0x003c_9420, a_dec_utk_init_mem, "SND_DecUtk_InitMem"),
    (UTK_SET_STATE, a_utk_set_state, "SND_UtkSetState"),
    (0x003c_7cc0, a_dec_alloc_thunk, "SND_DecAllocThunk"),
    (0x003c_7ce0, a_dec_free_thunk, "SND_DecFreeThunk"),
    (0x003c_93f8, a_dec_utk_free, "SND_DecUtk_Free"),
    (0x003c_d1a8, a_utk_alloc, "SND_UtkAlloc"),
    (0x003c_d1d0, a_utk_free, "SND_UtkFree"),
    (0x003c_ddb8, a_utk_reset, "SND_UtkReset"),
    (UTK_GET_STATE, a_utk_get_state, "SND_UtkGetState"),
    (0x003c_95f0, a_dec_utk_free_loop, "SND_DecUtk_FreeLoop"),
    (
        0x003c_a5e8,
        a_dec_eaxa_free_stream,
        "SND_DecEaxa_FreeStream",
    ),
    (
        0x003c_a610,
        a_dec_eaxa_init_stream,
        "SND_DecEaxa_InitStream",
    ),
    (0x003c_cef0, a_eaxa_alloc, "SND_EaxaAlloc"),
    (0x003c_cf18, a_eaxa_free, "SND_EaxaFree"),
    (0x003c_cf40, a_eaxa_reset, "SND_EaxaReset"),
    (0x003c_9618, a_dec_utk_init_loop, "SND_DecUtk_InitLoop"),
    (0x003c_a360, a_dec_eaxa_free_loop, "SND_DecEaxa_FreeLoop"),
    (0x003c_a388, a_dec_eaxa_init_loop, "SND_DecEaxa_InitLoop"),
    (0x003c_c918, a_dec_set_alloc_func, "SND_DecSetAllocFunc"),
    (0x003c_c928, a_dec_set_free_func, "SND_DecSetFreeFunc"),
    (EAXA_GET_HISTORY, a_eaxa_get_history, "SND_EaxaGetHistory"),
    (
        0x003c_9da0,
        a_pcm16_to_float_scalar,
        "SND_Pcm16ToFloatScalar",
    ),
    (PCM16_TO_FLOAT, a_pcm16_to_float, "SND_Pcm16ToFloat"),
    (
        UTK_STREAM_DECODE,
        a_dec_utk_decode_stream,
        "SND_DecUtk_DecodeStream",
    ),
    (0x003c_9938, a_dec_utk_free_stream, "SND_DecUtk_FreeStream"),
    (0x003c_9960, a_dec_utk_init_stream, "SND_DecUtk_InitStream"),
    (
        0x003c_9a00,
        a_dec_pcm16_decode_mem,
        "SND_DecPcm16_DecodeMem",
    ),
    (
        0x003c_9b10,
        a_dec_pcm16_decode_loop,
        "SND_DecPcm16_DecodeLoop",
    ),
    (
        0x003c_9c08,
        a_dec_pcm16_decode_stream,
        "SND_DecPcm16_DecodeStream",
    ),
    (
        0x003c_9d28,
        a_dec_pcm16_init_stream,
        "SND_DecPcm16_InitStream",
    ),
    (0x003c_9f58, a_dec_eaxa_decode_mem, "SND_DecEaxa_DecodeMem"),
    (0x003c_a000, a_dec_eaxa_free_mem, "SND_DecEaxa_Free"),
    (0x003c_a028, a_dec_eaxa_init_mem, "SND_DecEaxa_InitMem"),
    (
        EAXA_LOOP_DECODE,
        a_dec_eaxa_decode_loop,
        "SND_DecEaxa_DecodeLoop",
    ),
    (
        EAXA_DECODE_RAW,
        a_eaxa_decode_raw_block,
        "SND_EaxaDecodeRawBlock",
    ),
    (0x003c_9358, a_dec_utk_get_pos_mem, "SND_DecUtk_GetPosMem"),
    (0x003c_9518, a_dec_utk_get_pos_loop, "SND_DecUtk_GetPosLoop"),
    (0x003c_9ac8, a_dec_pcm16_init_mem, "SND_DecPcm16_InitMem"),
    (0x003c_9bc8, a_dec_pcm16_init_loop, "SND_DecPcm16_InitLoop"),
    (0x003c_9ff8, a_dec_eaxa_get_pos_mem, "SND_DecEaxa_GetPosMem"),
    (
        0x003c_a358,
        a_dec_eaxa_get_pos_loop,
        "SND_DecEaxa_GetPosLoop",
    ),
];

// --- Boundary tests against the generated bodies. ------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    mod eaxa {
        pub use super::super::eaxa::*;
        pub const PENDING: u32 = 4;
        pub const REMAINING: u32 = 8;
        pub const READ: u32 = 0x10;
        pub const HIST1: u32 = 0x98;
        pub const INPUT: u32 = 0xa0;
        pub const ST_LEFT: u32 = 0;
        pub const ST_HIST1: u32 = 4;
        pub const ST_INPUT: u32 = 0xc;
        pub const ST_OUTPUT: u32 = 0x10;
    }
    mod utk {
        pub use super::super::utk::*;
        pub const DATAPTR: u32 = 0;
        pub const SHIFTREG: u32 = 4;
        pub const BITCOUNT: u32 = 8;
        pub const MODE: u32 = 12;
        pub const VOICING_THRESHOLD: u32 = 16;
        pub const STEPVAL: u32 = 0x14;
        pub const HISTORY: u32 = 0x174;
        pub const BUFFRAMES: u32 = 0xd44;
        pub const REMAINING: u32 = 0xd54;
        pub const DO_WHOLE_INIT: u32 = 0xd5c;
        pub const HAS_PCM: u32 = 0xd60;
        pub const CODEC_VERSION: u32 = 0xd64;
    }
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, elf_image};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 100;
    /// Seeds for the tests whose real callees decode whole frames.
    const HEAVY: u32 = 40;
    /// An address with no function behind it: calls to it are faked by the harness.
    const NOWHERE: u32 = 0x0068_0000;
    /// Gate word of the gated fakes, the call counters and the scripted answers.
    const GATE: u32 = DATA + 0x7f00;
    const MAGIC: u32 = 0x5dec_0d01;
    const CALLS_DECODE: u32 = GATE + 8;
    const CALLS_POP: u32 = GATE + 12;
    const FRAME_PTR: u32 = GATE + 0x10;
    const SCRIPT: u32 = GATE + 0x40;
    const SCRIPT_POP: u32 = GATE + 0x80;

    /// The UTK state (0x1000 bytes), a decoder object, the stream decoder objects, an EA-XA
    /// state, a word holding an output cursor, an excitation reader, small float arrays, the
    /// input bytes and the output buffer.
    const U: u32 = DATA + 0x4_0000;
    const OBJ: u32 = DATA + 0x5_0000;
    const OBJ2: u32 = DATA + 0x5_1000;
    const CUR: u32 = DATA + 0x5_2000;
    const RDB: u32 = DATA + 0x5_3000;
    const ST: u32 = DATA + 0x5_4000;
    const READER: u32 = DATA + 0x5_5000;
    const ARR: u32 = DATA + 0x5_6000;
    const IN: u32 = DATA + 0x6_0000;
    const OUT: u32 = DATA + 0x7_0000;
    /// `SND_DecUtk_InitMem`'s objects stay clear of the heap block its faked allocator hands out.
    const INIT_THIS: u32 = DATA + 0x9_0000;
    const INIT_CFG: u32 = DATA + 0x9_1000;
    const INIT_IN: u32 = DATA + 0xa_0000;

    const TEMPBUF: u32 = 0x0051_5bf0; // MIXER + TEMPBUF in snd_ee

    // Install this test binary's adapters in the child, so nested calls
    // borrow the same Scratch type as the test. RAM under it starts at 0.
    fn scratch_machine() -> Box<Cpu> {
        let mut c = crate::difftest::fresh();
        for &(at, port, _) in TYPED {
            assert!(ssx3_game_base::ports::set(at, port));
        }
        ww(&mut c, TEMPBUF, OUT);
        c.object::<Scratch>(OUT).samples.fill(77);
        c
    }

    fn decode(c: &mut Cpu, method: u32, n: u32, result: u32, expected: &[f32]) {
        let got = gcall(c, method, [OBJ, n, 0, OUT + 16]).unwrap();
        assert_eq!(got, result);
        let data = &c.live_object::<Scratch>(OUT).unwrap().samples;
        assert_eq!(data[..4], [77; 4]);
        for (i, v) in expected.iter().enumerate() {
            assert_eq!(data[4 + i], v.to_bits(), "sample {i}");
        }
        assert_eq!(data[4 + expected.len()], 77);
    }

    fn utk_tail(c: &mut Cpu, slot: u32) {
        ww(c, OBJ + slot, U);
        ww(c, U + utk::REMAINING, 2);
        ww(c, U + utk::BUFFRAMES, 2);
        let last = U + utk::DATA + 430 * 4;
        ww(c, last, 9.0f32.to_bits());
        ww(c, last + 4, (-5.0f32).to_bits());
    }

    macro_rules! scratch_test {
        ($name:ident, $c:ident, $body:block) => {
            #[test]
            fn $name() {
                fakes::in_child(module_path!(), stringify!($name), || {
                    let $c = &mut *scratch_machine();
                    $body
                });
            }
        };
    }

    fn masks(c: &mut Cpu) {
        for n in 0..10 {
            ww(c, UTK_BIT_MASKS + 4 * n, (1 << n) - 1);
        }
    }

    scratch_test!(utk_lifetime, c, {
        use crate::snd_memory::{mem_alloc, mem_free};
        Utk::check_layout();
        crate::snd::mem_init_heap(c, U, 0x4000);
        let first = mem_alloc(c, Utk::SIZE);
        let next = mem_alloc(c, Utk::SIZE);
        assert_eq!((first, next), (U + 32, U + 32 + 0xd70));
        ww(c, first + utk::SHIFTREG, 57);
        ww(c, first + utk::REMAINING, 44);
        assert_eq!(utk_reset(c, first), first);
        assert!(c.live_object::<Utk>(first).is_some());
        let u = &mut c.live_object::<Utk>(first).unwrap().decoder;
        assert_eq!((u.shift, u.remaining, u.version), (57, 0, 1));
        u.samples[755] = 71;
        utk_reset(c, next);
        c.object::<Utk>(next).decoder.shift = 27;
        mem_free(c, first);
        assert!(c.live_object::<Utk>(first).is_none());
        assert_eq!(rw(c, first + utk::BUFFRAMES - 4), 71);
        assert_eq!(c.object::<Utk>(next).decoder.shift, 27);
        assert_eq!(mem_alloc(c, Utk::SIZE), first);
        utk_reset(c, first);
        c.object::<Utk>(first).decoder.shift = 73;
        ww(c, OBJ + DM_DECODER, first);
        hook(0x003c_d1d0, |c| {
            let p = arg(c, 0);
            assert_eq!(rw(c, p + utk::SHIFTREG), 73);
            set_ret(c, 5);
            ret(c);
        });
        assert_eq!(dec_utk_free(c, OBJ).unwrap(), Some(5));
        assert!(c.live_object::<Utk>(first).is_none());
        crate::snd::mem_init_heap(c, U, 0x4000);
        assert!(c.live_object::<Utk>(next).is_none());
    });

    scratch_test!(utk_restart_and_feed, c, {
        masks(c);
        let u = &mut c.object::<Utk>(U).decoder;
        u.shift = 17;
        u.buffered = 6;
        u.whole = 9;
        u.version = 3;
        u.samples.fill(47);
        u.coeff.fill(48);
        u.output.fill(49);
        utk_restart(c, U, ST, false, 3).unwrap();
        assert_eq!(rw(c, ST + 0x18), 9);
        let u = &mut c.object::<Utk>(U).decoder;
        assert_eq!((u.shift, u.buffered, u.whole, u.version), (17, 6, 0, 1));
        utk_restart(c, U, ST, true, 3).unwrap();
        assert_eq!(c.object::<Utk>(U).decoder.buffered, 0);
        c.bus.write8(IN, 0xee);
        c.bus.write8(IN + 1, 1);
        assert_eq!(utk_set_input(c, U, IN, 500, 125).unwrap(), 0);
        assert_eq!(utk_set_input(c, U, IN + 8, 4, 1).unwrap(), u32::MAX);
        let u = &mut c.object::<Utk>(U).decoder;
        assert_eq!(
            (u.ptr, u.bits, u.shift, u.mode, u.threshold),
            (IN + 4, 9, 0, 1, 32)
        );
        assert_eq!((u.patch, u.remaining, u.size, u.src), (1, 125, 500, IN));
        assert_eq!(u.gains[0], 8.0f32.to_bits());
        assert_eq!(u.gains[1], 0x4105_1eb8);
        assert_eq!(u.coeff, [0; 12]);
        assert_eq!(u.output, [0; 12]);
        assert_eq!(&u.samples[..324], &[0; 324]);
        assert_eq!(u.samples[324], 47);
        assert_eq!(
            c.peek_span(U + utk::REMAINING, 4, |c| rw(c, U + utk::REMAINING)),
            125
        );
    });

    scratch_test!(utk_frame_samples, c, {
        masks(c);
        // Zero taps and pitch. +2, -2 and +2 at samples 0, 108 and
        // 431 cost one extra bit each, with a fixed gain of two.
        c.bus.write8(IN + 10, 3 << 2);
        c.bus.write8(IN + 26, 1 << 1);
        c.bus.write8(IN + 71, 3 << 1);
        let u = &mut c.object::<Utk>(U).decoder;
        u.gains[0] = 2.0f32.to_bits();
        assert_eq!(utk_set_input(c, U, IN, 100, 432).unwrap(), 0);
        ww(c, OBJ + DM_DECODER, U);
        ww(c, OBJ + DM_END, 432);
        c.f[20] = 37;
        c.f[21] = 38;
        decode(c, UTK_MEM_DECODE, 2, 1, &[4., 0.]);
        let u = &mut c.object::<Utk>(U).decoder;
        assert_eq!(
            (u.ptr, u.bits, u.remaining, u.buffered, u.dst),
            (IN + 73, 13, 430, 430, OUT + 24)
        );
        assert_eq!(u.samples[0], (-4.0f32).to_bits());
        assert_eq!(u.samples[323], 4.0f32.to_bits());
        assert_eq!(u.output[0], 4.0f32.to_bits());
        assert_eq!((c.f[20], c.f[21]), (37, 38));
        ww(c, CUR, ARR);
        assert_eq!(utk_decode(c, U, CUR, 500).unwrap(), 430);
        assert_eq!(rw(c, ARR + 106 * 4), (-4.0f32).to_bits());
        assert_eq!(rw(c, ARR + 429 * 4), 4.0f32.to_bits());
        assert_eq!(c.object::<Utk>(U).decoder.remaining, 0);
        assert_eq!(utk_decode(c, U, CUR, 5).unwrap(), 0);
    });

    scratch_test!(utk_live_tails, c, {
        for (method, slot, result) in [
            (UTK_LOOP_DECODE, DU_DECODER, 1),
            (UTK_STREAM_DECODE, DS_DECODER, 2),
        ] {
            ww(c, OBJ + slot, U);
            let u = &mut c.object::<Utk>(U).decoder;
            u.remaining = 2;
            u.buffered = 2;
            u.samples[754..].copy_from_slice(&[7.0f32.to_bits(), 9.0f32.to_bits()]);
            decode(c, method, 2, result, &[7., 9.]);
            let u = &mut c.object::<Utk>(U).decoder;
            assert_eq!((u.buffered, u.remaining), (0, 0));
        }
    });

    scratch_test!(utk_overlapping_tail, c, {
        // The first store replaces the next source sample. A snapshot
        // would send 7, 8, 9 instead of propagating 7 through the tail.
        for base in [ST, U] {
            let tail = base + utk::DATA + 428 * 4;
            ww(c, base + utk::REMAINING, 4);
            ww(c, base + utk::BUFFRAMES, 4);
            for i in 0..4 {
                ww(c, tail + 4 * i, 7 + i);
            }
            if base == U {
                c.object::<Utk>(base);
            }
            ww(c, CUR, tail + 4);
            assert_eq!(utk_decode(c, base, CUR, 3).unwrap(), 3);
            assert_eq!(c.live_object::<Utk>(base).is_some(), base == U);
            if base == U {
                c.release_object(base);
            }
            for i in 0..4 {
                assert_eq!(rw(c, tail + 4 * i), 7);
            }
            assert_eq!(rw(c, base + utk::BUFFRAMES), 1);
            assert_eq!(rw(c, base + utk::REMAINING), 1);
        }
    });

    scratch_test!(utk_pcm_patch, c, {
        masks(c);
        // 64 coefficient bits + 4 * (18 header + 108 zero bits) = 71 bytes.
        // Use an odd header and a signed, big-endian patch.
        for (i, byte) in [0, 1, 0, 2, 0xff, 0xfe, 0, 7, 0xee, 0x5a]
            .into_iter()
            .enumerate()
        {
            c.bus.write8(IN + 71 + i as u32, byte);
        }
        let u = &mut c.object::<Utk>(U).decoder;
        u.version = 1;
        u.remaining = 3;
        u.ptr = IN + 1;
        u.bits = 8;
        u.patch = 1;
        ww(c, CUR, OUT + 16);
        assert_eq!(utk_decode(c, U, CUR, 3).unwrap(), 3);
        assert_eq!(
            c.object::<Scratch>(OUT).samples[5..7],
            [(-2.0f32).to_bits(), 7.0f32.to_bits()]
        );
        let u = &mut c.object::<Utk>(U).decoder;
        assert_eq!(
            (
                u.offset,
                u.raw_frames,
                u.src,
                u.ptr,
                u.patch,
                u.shift,
                u.bits
            ),
            (1, 2, IN + 79, IN + 81, 1, 0x5a, 8)
        );
    });

    scratch_test!(utk_synthesis, c, {
        masks(c);
        // A synthetic voiced alphabet with runs, escapes and signed levels.
        for i in 0..512 {
            c.bus.write8(UTK_SYMBOLS + i, ((i & 7) ^ (i >> 8)) as u8);
        }
        for i in 0..8 {
            ww(c, UTK_CODES + 12 * i, i & 1);
            ww(c, UTK_CODES + 12 * i + 4, 3);
            ww(c, UTK_CODES + 12 * i + 8, (i as f32 - 5.5).to_bits());
        }
        for i in 0..64 {
            ww(c, RC_TABLE + 4 * i, ((i as f32 - 32.) / 128.).to_bits());
        }
        for i in 0..2048 {
            c.bus.write8(IN + i, (i * 73 + 109) as u8);
        }
        // The first eight pitch bits select the maximum lag.
        c.bus.write8(IN + 8, 255);
        for mode in [0, 1] {
            for base in [ST, U] {
                for k in 0..Utk::SIZE / 4 {
                    ww(c, base + 4 * k, 0);
                }
                ww(c, base + utk::DATAPTR, IN + 1);
                ww(c, base + utk::BITCOUNT, 8);
                ww(c, base + utk::SHIFTREG, 109);
                ww(c, base + utk::MODE, mode);
                ww(c, base + utk::VOICING_THRESHOLD, 64);
                for k in 0..64 {
                    ww(c, base + utk::STEPVAL + 4 * k, (k as f32 + 1.).to_bits());
                }
                ww(c, base + utk::OUTPUT, 0.5f32.to_bits());
            }
            utk_decode_frame(c, ST).unwrap();
            c.object::<Utk>(U).decoder.remaining = 432;
            ww(c, CUR, OUT + 16);
            assert_eq!(utk_decode(c, U, CUR, 432).unwrap(), 432);
            assert_eq!(
                c.object::<Utk>(U).decoder.coeff[0],
                (13.0f32 / 128.).to_bits()
            );
            c.release_object(U);
            for i in 0..utk::BUFFRAMES / 4 {
                assert_eq!(rw(c, U + 4 * i), rw(c, ST + 4 * i), "mode {mode}, word {i}");
            }
        }
    });

    scratch_test!(utk_history_tail, c, {
        let u = &mut c.object::<Utk>(U).decoder;
        u.remaining = 1;
        u.buffered = 757;
        // A frame plus 324 history words and one more reaches the last filter output.
        u.output[11] = 6.0f32.to_bits();
        ww(c, CUR, OUT);
        assert_eq!(utk_decode(c, U, CUR, 1).unwrap(), 1);
        assert_eq!(c.object::<Scratch>(OUT).samples[0], 6.0f32.to_bits());
        let u = &c.object::<Utk>(U).decoder;
        assert_eq!((u.remaining, u.buffered, u.dst), (0, 756, OUT + 4));
    });

    scratch_test!(utk_replaced_reader, c, {
        masks(c);
        let u = &mut c.object::<Utk>(U).decoder;
        u.remaining = 1;
        u.bits = 8;
        u.ptr = IN + 1;
        ww(c, CUR, OUT + 16);
        hook(UTK_READ_BITS, |c| {
            ww(c, ARR, 1);
            fall_back(c);
        });
        assert_eq!(utk_decode(c, U, CUR, 1).unwrap(), 1);
        assert_eq!(rw(c, ARR), 1);
        assert_eq!(c.object::<Scratch>(OUT).samples[4], 0);
    });

    scratch_test!(utk_replacements, c, {
        c.object::<Utk>(U).decoder.shift = 42;
        hook(UTK_PARSE_HEADER, |c| {
            assert_eq!(rw(c, U + utk::SHIFTREG), 42);
            assert_eq!(rw(c, U + utk::REMAINING), 2);
            ww(c, U + utk::SHIFTREG, 43);
            ret(c);
        });
        utk_set_input(c, U, IN, 8, 2).unwrap();
        assert_eq!(c.object::<Utk>(U).decoder.shift, 43);
        hook(UTK_DECODE_FRAME, |c| {
            assert_eq!(rw(c, U + utk::SHIFTREG), 43);
            ww(c, U + utk::DATA, 7.0f32.to_bits());
            ww(c, U + utk::SHIFTREG, 44);
            ret(c);
        });
        ww(c, CUR, OUT + 16);
        assert_eq!(utk_decode(c, U, CUR, 1).unwrap(), 1);
        assert_eq!(c.object::<Scratch>(OUT).samples[4], 7.0f32.to_bits());
        assert_eq!(c.object::<Utk>(U).decoder.shift, 44);
        c.object::<Scratch>(OUT).samples[0] = 93;
        hook(UTK_DECODE, |c| {
            assert_eq!(rw(c, OUT), 93);
            ww(c, OUT, 94);
            assert_eq!(rw(c, U + utk::SHIFTREG), 44);
            ww(c, U + utk::SHIFTREG, 45);
            set_ret(c, 1);
            ret(c);
        });
        ww(c, OBJ + DM_DECODER, U);
        ww(c, OBJ + DM_END, 2);
        assert_eq!(dec_utk_decode_mem(c, OBJ, 1, OUT).unwrap(), 1);
        assert_eq!(c.object::<Scratch>(OUT).samples[0], 94);
        assert_eq!(c.object::<Utk>(U).decoder.shift, 45);
        // A replacement at the stage itself obtains the state from the node.
        ww(c, ST + 8, OBJ);
        ww(c, ST + 0x1c, 0x8000);
        ww(c, OBJ, UTK_MEM_DECODE);
        hook(UTK_MEM_DECODE, |c| {
            assert_eq!(rw(c, U + utk::SHIFTREG), 45);
            ww(c, U + utk::SHIFTREG, 46);
            set_ret(c, 0);
            ret(c);
        });
        assert_eq!(
            crate::snd_dsp::dsp_resample_process(c, ST, 16, OUT, ARR).unwrap(),
            0
        );
        assert_eq!(c.object::<Utk>(U).decoder.shift, 46);
    });

    scratch_test!(utk_interior_calls, c, {
        masks(c);
        c.bus.write8(IN, 0x35);
        c.object::<Utk>(U).decoder.ptr = IN + 88;
        utk_parse_header(c, IN, U, 0).unwrap();
        assert_eq!(c.object::<Utk>(U).decoder.shift, 0x35);
        c.object::<Utk>(U).decoder.shift = 0x37;
        assert_eq!(utk_read_bits(c, U, 3), 7);
        let u = &mut c.object::<Utk>(U).decoder;
        assert_eq!((u.shift, u.bits, u.ptr), (6, 13, IN + 2));
        u.shift = 17;
        utk_skip_bits(c, U, 1);
        assert_eq!(c.object::<Utk>(U).decoder.shift, 8);
        c.object::<Utk>(U).decoder.shift = 3;
        utk_decode_excitation(c, U, 0, ARR, 1).unwrap();
        assert_eq!(rw(c, ARR), 2.0f32.to_bits());
        c.object::<Utk>(U).decoder.coeff[0] = 0.5f32.to_bits();
        utk_rc_to_lpc(c, U + utk::COEFF, ARR);
        assert_eq!(rw(c, ARR), (-0.5f32).to_bits());
        c.object::<Utk>(U).decoder.output[0] = 2.0f32.to_bits();
        utk_lpc_filter(c, 1, ARR, U + utk::OUTPUT, U + utk::DATA);
        assert_eq!(c.object::<Utk>(U).decoder.samples[324], (-1.0f32).to_bits());
        let u = &mut c.object::<Utk>(U).decoder;
        u.output.fill(0);
        u.coeff.fill(0);
        u.samples[324] = 7.0f32.to_bits();
        utk_synthesize(c, U, 0, 1).unwrap();
        assert_eq!(c.object::<Utk>(U).decoder.samples[324], 7.0f32.to_bits());
        let u = &mut c.object::<Utk>(U).decoder;
        u.bits = 8;
        u.ptr = IN + 1;
        u.shift = 3;
        u.gains[0] = 1.0f32.to_bits();
        c.bus.write8(IN + 10, 3 << 2);
        utk_decode_frame(c, U).unwrap();
        assert_eq!(c.object::<Utk>(U).decoder.samples[324], 2.0f32.to_bits());
    });

    scratch_test!(utk_patch_before_data, c, {
        masks(c);
        // A signed start of -1 addresses the last history word.
        for (i, byte) in [0xff, 0xff, 0, 2, 0xff, 0xfd, 0, 11]
            .into_iter()
            .enumerate()
        {
            c.bus.write8(IN + 71 + i as u32, byte);
        }
        let u = &mut c.object::<Utk>(U).decoder;
        u.version = 1;
        u.remaining = 2;
        u.ptr = IN + 1;
        u.bits = 8;
        u.patch = 1;
        ww(c, CUR, OUT + 16);
        assert_eq!(utk_decode(c, U, CUR, 1).unwrap(), 1);
        assert_eq!(c.object::<Scratch>(OUT).samples[4], 11.0f32.to_bits());
        let u = &mut c.object::<Utk>(U).decoder;
        assert_eq!(
            (u.samples[323], u.remaining, u.buffered),
            ((-3.0f32).to_bits(), 1, 431)
        );
    });

    scratch_test!(utk_helper_hooks, c, {
        c.object::<Utk>(U).decoder.coeff[0] = 9;
        hook(UTK_RC_TO_LPC, |c| {
            if rw(c, U + utk::COEFF) != 9 {
                return fall_back(c);
            }
            ww(c, U + utk::COEFF, 10);
            ret(c);
        });
        utk_synthesize(c, U, 0, 1).unwrap();
        assert_eq!(c.object::<Utk>(U).decoder.coeff[0], 10);
        c.object::<Utk>(U).decoder.shift = 27;
        hook(UTK_READ_BITS, |c| {
            assert_eq!(rw(c, U + utk::SHIFTREG), 27);
            set_ret(c, 0);
            ret(c);
        });
        hook(UTK_DECODE_EXCITATION, |c| {
            let p = arg(c, 2);
            for i in 0..108 {
                ww(c, p + 4 * i, 0);
            }
            ret(c);
        });
        utk_decode_frame(c, U).unwrap();
        assert_eq!(c.object::<Utk>(U).decoder.shift, 27);
    });

    scratch_test!(scratch_utk_mem, c, {
        ww(c, OBJ + DM_END, 2);
        utk_tail(c, DM_DECODER);
        decode(c, UTK_MEM_DECODE, 3, 1, &[9., -5., 0.]);
    });

    scratch_test!(scratch_utk_loop, c, {
        utk_tail(c, DU_DECODER);
        decode(c, UTK_LOOP_DECODE, 2, 1, &[9., -5.]);
    });

    scratch_test!(scratch_utk_stream, c, {
        utk_tail(c, DS_DECODER);
        decode(c, UTK_STREAM_DECODE, 2, 2, &[9., -5.]);
        assert_eq!(rw(c, OBJ + DS_PREV), 2);
    });

    fn xa_block(c: &mut Cpu, slot: u32) {
        ww(c, OBJ + slot, ST);
        ww(c, ST + eaxa::REMAINING, 28);
        ww(c, ST + eaxa::INPUT, IN);
        // Predictor zero, shift 12, alternating signed nibbles.
        ww(c, EAXA_COEFS, 0);
        ww(c, EAXA_COEFS + 16, 0);
        wb(c, IN, 12);
        for i in 1..15 {
            wb(c, IN + i, 0x1f);
        }
    }

    scratch_test!(xa_crosses_scratch, c, {
        xa_block(c, EM_DECODER);
        c.object::<Eaxa>(ST);
        ww(c, CUR, OUT + Scratch::SIZE - 4);
        assert_eq!(eaxa_decode(c, ST, CUR, 2).unwrap(), 2);
        assert_eq!(
            *c.object::<Scratch>(OUT).samples.last().unwrap(),
            1.0f32.to_bits()
        );
        assert_eq!(rw(c, OUT + Scratch::SIZE), (-1.0f32).to_bits());
        assert_eq!(c.object::<Eaxa>(ST).decoder.remaining, 26);
    });

    scratch_test!(xa_lifetime, c, {
        use crate::snd_memory::{mem_alloc, mem_free};
        Eaxa::check_layout();
        crate::snd::mem_init_heap(c, U, 0x4000);
        let a = mem_alloc(c, Eaxa::SIZE);
        for offset in [4, 8, 12, 0x98, 0x9c, 0xa0] {
            ww(c, a + offset, 43);
        }
        assert_eq!(eaxa_reset(c, a), a);
        assert!(c.live_object::<Eaxa>(a).is_some());
        let x = &mut c.object::<Eaxa>(a).decoder;
        assert_eq!(
            (
                x.pending,
                x.remaining,
                x.size,
                x.block.h1,
                x.block.h2,
                x.block.input
            ),
            (0, 0, 0, 0, 0, 43)
        );
        x.samples[27] = 73;
        mem_free(c, a);
        assert!(c.live_object::<Eaxa>(a).is_none());
        assert_eq!(rw(c, a + 0x90), 73);
        assert_eq!(mem_alloc(c, Eaxa::SIZE), a);
        ww(c, OBJ + DX_DECODER, a);
        hook(0x003c_cf18, |c| {
            let a = arg(c, 0);
            assert_eq!(rw(c, a + 0x98), 81);
            set_ret(c, 5);
            ret(c);
        });
        for free in [dec_eaxa_free_mem, dec_eaxa_free_loop, dec_eaxa_free_stream] {
            eaxa_reset(c, a);
            c.object::<Eaxa>(a).decoder.block.h1 = 81;
            assert_eq!(free(c, OBJ).unwrap(), Some(5));
            assert!(c.live_object::<Eaxa>(a).is_none());
        }
        ww(c, CODA_DELETE, 0x003c_cf18);
        eaxa_reset(c, a);
        c.object::<Eaxa>(a).decoder.block.h1 = 81;
        assert_eq!(eaxa_free(c, a, 0, 0, 0).unwrap(), 5);
        assert!(c.live_object::<Eaxa>(a).is_none());
        eaxa_reset(c, a);
        crate::snd::mem_init_heap(c, U, 0x4000);
        assert!(c.live_object::<Eaxa>(a).is_none());
    });

    scratch_test!(xa_tail, c, {
        ww(c, OBJ + DU_DECODER, ST);
        ww(c, OBJ + DX_VERSION_LOOP, 3);
        ww(c, EAXA_COEFS + 16, 1.0f32.to_bits());
        let (a, b) = (2.0f32.to_bits(), 3.0f32.to_bits());
        ww(c, ARR, a);
        ww(c, ARR + 4, b);
        c.object::<Eaxa>(ST);
        eaxa_set_history(c, ST, ARR);
        assert_eq!(eaxa_get_history(c, ST), (u64::from(b) << 32) | u64::from(a));
        assert_eq!(eaxa_set_input(c, ST, IN, 15, 28), 0);
        assert_eq!(eaxa_set_input(c, ST, IN + 15, 30, 56), u32::MAX);
        // Zero nibbles with predictor (0,1) alternate the two seeds.
        decode(c, EAXA_LOOP_DECODE, 3, 3, &[3., 2., 3.]);
        let x = &c.object::<Eaxa>(ST).decoder;
        assert_eq!(
            (x.size, x.remaining, x.pending, x.read),
            (15, 25, 25, ST + 0x30)
        );
        assert_eq!(
            (x.block.input, x.block.output, x.block.count),
            (IN + 15, ST + 0x24, (-25i32) as u32)
        );
        assert_eq!(x.samples, [b, a].repeat(14).as_slice());
        ww(c, CUR, ARR);
        assert_eq!(eaxa_decode(c, ST, CUR, 30).unwrap(), 25);
        assert_eq!((rw(c, ARR), rw(c, ARR + 4), rw(c, ARR + 96)), (a, b, a));
        let x = &c.object::<Eaxa>(ST).decoder;
        assert_eq!(
            (x.remaining, x.pending, x.read, x.block.output),
            (0, 0, ST + 0x94, ARR + 100)
        );
    });

    scratch_test!(xa_stream, c, {
        ww(c, OBJ + DX_DECODER, ST);
        c.object::<Eaxa>(ST);
        assert_eq!(eaxa_set_input(c, ST, IN, 61, 28), 0);
        wb(c, IN, 0xee);
        wb(c, IN + 2, 5);
        wb(c, IN + 3, 0xff);
        wb(c, IN + 4, 0xf9);
        for i in 0..28 {
            wb(c, IN + 5 + 2 * i, 0xff);
            wb(c, IN + 6 + 2 * i, 0xfe);
        }
        decode(c, EAXA_STREAM_DECODE, 28, 28, &[-2.; 28]);
        let x = &c.object::<Eaxa>(ST).decoder;
        assert_eq!(
            (x.block.h1, x.block.h2),
            (5.0f32.to_bits(), (-7.0f32).to_bits())
        );
        assert_eq!(
            (x.block.input, x.block.output, x.remaining),
            (IN + 61, OUT + 128, 0)
        );
        assert_eq!(rw(c, OBJ + DX_UNRELEASED), 28);
    });

    scratch_test!(xa_interior, c, {
        xa_block(c, EM_DECODER);
        let st = ST + eaxa::COUNT;
        let b = &mut c.object::<Eaxa>(ST).decoder.block;
        b.count = 1;
        b.output = OUT;
        eaxa_decode_blocks(c, st).unwrap();
        assert_eq!(c.object::<Scratch>(OUT).samples[1], (-1.0f32).to_bits());
        let b = &mut c.object::<Eaxa>(ST).decoder.block;
        assert_eq!(
            (b.input, b.output, b.count),
            (IN + 15, OUT + 112, (-27i32) as u32)
        );
        wb(c, IN + 15, 0xee);
        wb(c, IN + 17, 11);
        wb(c, IN + 21, 8);
        eaxa_decode_raw_block(c, st);
        let b = &c.object::<Eaxa>(ST).decoder.block;
        assert_eq!(
            (b.h1, b.input, b.output),
            (11.0f32.to_bits(), IN + 76, OUT + 224)
        );
        assert_eq!(c.object::<Scratch>(OUT).samples[28], 8.0f32.to_bits());
    });

    scratch_test!(xa_helpers, c, {
        xa_block(c, EM_DECODER);
        ww(c, OBJ + EM_TOTAL, 57);
        wb(c, IN + 15, 0xee);
        c.object::<Eaxa>(ST).decoder.remaining = 57;
        hook(EAXA_DECODE_RAW, |c| {
            let st = arg(c, 0);
            assert_eq!(st, ST + eaxa::COUNT);
            assert_eq!(
                (rw(c, st), rw(c, st + 12), rw(c, st + 16)),
                (56, IN + 15, OUT + 128)
            );
            assert_eq!(rw(c, st + 4), (-1.0f32).to_bits());
            assert_eq!(rw(c, OUT + 16), 1.0f32.to_bits());
            ww(c, st + 4, 42);
            ww(c, st + 12, IN + 76);
            ww(c, st + 16, OUT + 240);
            ww(c, OUT + 128, 9);
            ret(c);
        });
        assert_eq!(dec_eaxa_decode_mem(c, OBJ, 56, OUT + 16).unwrap(), 56);
        assert_eq!(c.object::<Scratch>(OUT).samples[32], 9);
        let x = &c.object::<Eaxa>(ST).decoder;
        assert_eq!(
            (x.block.h1, x.block.input, x.block.output, x.remaining),
            (42, IN + 76, OUT + 240, 1)
        );
    });

    // Interceptions stay installed. Check the block hook in a child
    // without a raw-block hook that would also force the guest path.
    scratch_test!(xa_block_hook, c, {
        ww(c, OBJ + EM_TOTAL, 1);
        ww(c, OBJ + EM_DECODER, ST);
        let x = &mut c.object::<Eaxa>(ST).decoder;
        x.remaining = 1;
        x.block.input = IN;
        x.block.h1 = 42;
        hook(EAXA_DECODE_BLOCKS, |c| {
            let st = arg(c, 0);
            assert_eq!(
                (rw(c, st), rw(c, st + 4), rw(c, st + 16)),
                (1, 42, ST + 0x24)
            );
            ww(c, ST + 0x24, 39);
            ww(c, st, (-27i32) as u32);
            ww(c, st + 16, ST + 0x94);
            ret(c);
        });
        assert_eq!(dec_eaxa_decode_mem(c, OBJ, 1, OUT).unwrap(), 1);
        assert_eq!(c.object::<Scratch>(OUT).samples[0], 39);
        assert_eq!(c.object::<Eaxa>(ST).decoder.samples[0], 39);
    });

    scratch_test!(xa_replacements, c, {
        ww(c, OBJ + EM_TOTAL, 2);
        ww(c, OBJ + EM_DECODER, ST);
        c.object::<Eaxa>(ST).decoder.size = 41;
        hook(EAXA_DECODE, |c| {
            assert_eq!(rw(c, ST + 12), 41);
            ww(c, ST + 12, 42);
            set_ret(c, 1);
            ret(c);
        });
        assert_eq!(dec_eaxa_decode_mem(c, OBJ, 1, OUT).unwrap(), 1);
        assert_eq!(c.object::<Eaxa>(ST).decoder.size, 42);
        ww(c, OBJ2 + 8, OBJ);
        ww(c, OBJ2 + 0x1c, 0x8000);
        ww(c, OBJ, 0x003c_9f58);
        hook(0x003c_9f58, |c| {
            assert_eq!(rw(c, ST + 12), 42);
            ww(c, ST + 12, 43);
            set_ret(c, 0);
            ret(c);
        });
        assert_eq!(
            crate::snd_dsp::dsp_resample_process(c, OBJ2, 16, OUT, ARR).unwrap(),
            0
        );
        assert_eq!(c.object::<Eaxa>(ST).decoder.size, 43);
    });

    scratch_test!(xa_loop_hooks, c, {
        xa_block(c, DU_DECODER);
        ww(c, OBJ + XL_SAMPLE, IN);
        ww(c, OBJ + XL_FED, 1);
        c.object::<Eaxa>(ST).decoder.remaining = 0;
        hook(EAXA_SET_INPUT, |c| {
            assert_eq!(rw(c, ST + 8), 0);
            ww(c, ST + 8, 1);
            ww(c, ST + 0xa0, IN);
            set_ret(c, 0);
            ret(c);
        });
        hook(EAXA_GET_HISTORY, |c| {
            ww(c, ST + 12, 72);
            set_ret(c, 49);
            ret(c);
        });
        hook(EAXA_SET_HISTORY, |c| {
            let src = arg(c, 1);
            assert_eq!(rw(c, src), 49);
            ww(c, ST + 12, 73);
            ret(c);
        });
        for size in [72, 73] {
            decode(c, EAXA_LOOP_DECODE, 1, 1, &[1.]);
            assert_eq!(c.object::<Eaxa>(ST).decoder.size, size);
        }
    });

    scratch_test!(scratch_eaxa_mem, c, {
        xa_block(c, EM_DECODER);
        ww(c, OBJ + EM_TOTAL, 28);
        decode(c, 0x003c_9f58, 28, 28, &[1., -1.].repeat(14));
    });

    scratch_test!(scratch_eaxa_loop, c, {
        xa_block(c, DU_DECODER);
        ww(c, OBJ + DX_VERSION_LOOP, 3);
        ww(c, ST + eaxa::PENDING, 1);
        ww(c, ST + eaxa::READ, ST + eaxa::BUF);
        ww(c, ST + eaxa::BUF, 3.0f32.to_bits());
        decode(c, EAXA_LOOP_DECODE, 3, 3, &[3., 1., -1.]);
    });

    scratch_test!(scratch_eaxa_stream, c, {
        xa_block(c, DX_DECODER);
        wb(c, IN, 0xee);
        for i in 0..28 {
            wb(c, IN + 5 + 2 * i, 0xff);
            wb(c, IN + 6 + 2 * i, 0xfe);
        }
        decode(c, EAXA_STREAM_DECODE, 28, 28, &[-2.; 28]);
        assert_eq!(rw(c, OBJ + DX_UNRELEASED), 28);
    });

    // Each child replaces one stage or writer and checks the mixer's render block.
    fn resample_with_hook(c: &mut Cpu, stage: u32) {
        use crate::snd_ee::RenderBlock;
        ww(c, OBJ, stage);
        ww(c, OBJ2 + 8, OBJ);
        ww(c, OBJ2 + 0x1c, 0x8000);
        ww(c, TEMPBUF + 4, ARR);
        c.object::<RenderBlock>(ARR).samples[511] = 51;
        crate::snd_dsp::dsp_resample_process(c, OBJ2, 16, OUT, ARR).unwrap();
        assert_eq!(c.object::<RenderBlock>(ARR).samples[511], 52);
    }

    fn change_block(c: &mut Cpu) {
        assert_eq!(rw(c, ARR + 0x7fc), 51);
        ww(c, ARR + 0x7fc, 52);
    }

    enum Route {
        Resampler,
        Lowpass,
        Stretch,
        Voice,
    }

    fn run_decoder_stage(c: &mut Cpu, method: u32, route: Route) {
        ww(c, OBJ, method);
        ww(c, OBJ2 + 8, OBJ);
        ww(c, TEMPBUF + 4, ARR);
        match route {
            Route::Resampler => {
                ww(c, OBJ2 + 0x1c, 0x8000);
                crate::snd_dsp::dsp_resample_process(c, OBJ2, 16, OUT, ARR).unwrap();
            }
            Route::Lowpass => {
                crate::snd_dsp::dsp_lowpass_process(c, OBJ2, 16, OUT, ARR).unwrap();
            }
            Route::Stretch => {
                for &(at, port, _) in crate::snd_dsp::TYPED {
                    assert!(ssx3_game_base::ports::set(at, port));
                }
                ww(c, OBJ2 + 0x20, u32::MAX); // no packet handle
                ww(c, OBJ2 + 0x2c, 16); // window
                ww(c, OBJ2 + 0x30, 16); // frames left
                crate::snd_dsp::dsp_stretch_process(c, OBJ2, 16, OUT, ARR).unwrap();
            }
            Route::Voice => crate::snd_ee::tests::mix_test_head(c, OBJ),
        }
    }

    macro_rules! utk_stage_state {
        ($name:ident, $route:ident) => {
            scratch_test!($name, c, {
                ww(c, OBJ + DM_DECODER, U);
                c.object::<Utk>(U).decoder.shift = 42;
                hook(UTK_MEM_DECODE, change_shift);
                run_decoder_stage(c, UTK_MEM_DECODE, Route::$route);
                assert_eq!(c.object::<Utk>(U).decoder.shift, 43);
            });
        };
    }

    utk_stage_state!(utk_under_resampler, Resampler);
    utk_stage_state!(utk_under_lowpass, Lowpass);
    utk_stage_state!(utk_under_stretch, Stretch);
    utk_stage_state!(utk_voice_head, Voice);

    scratch_test!(replaced_lowpass_calls_replaced_utk, c, {
        const LOWPASS: u32 = 0x003c_a7b8;
        ww(c, OBJ, UTK_MEM_DECODE);
        ww(c, OBJ + DM_DECODER, U);
        ww(c, OBJ2, LOWPASS);
        ww(c, OBJ2 + 8, OBJ);
        ww(c, TEMPBUF + 4, ARR);
        c.object::<Utk>(U).decoder.shift = 42;
        hook(UTK_MEM_DECODE, change_shift);
        hook(LOWPASS, |c| {
            let ra = c.g[RA][0];
            let upstream = rw(c, arg(c, 0) + 8);
            let method = rw(c, upstream);
            let args = [upstream, arg(c, 1), arg(c, 2), arg(c, 3)];
            let result = gcall(c, method, args).unwrap();
            set_ret(c, result);
            c.g[RA][0] = ra;
            ret(c);
        });
        crate::snd_ee::tests::register_test_voice(c, OBJ);
        crate::snd_ee::tests::mix_test_head(c, OBJ2);
        assert_eq!(c.object::<Utk>(U).decoder.shift, 43);
    });

    macro_rules! xa_stage_state {
        ($name:ident, $route:ident) => {
            scratch_test!($name, c, {
                ww(c, OBJ + EM_DECODER, ST);
                c.object::<Eaxa>(ST).decoder.size = 64;
                hook(EAXA_MEM_DECODE, change_xa_size);
                run_decoder_stage(c, EAXA_MEM_DECODE, Route::$route);
                assert_eq!(c.object::<Eaxa>(ST).decoder.size, 65);
            });
        };
    }

    xa_stage_state!(xa_under_resampler, Resampler);
    xa_stage_state!(xa_under_lowpass, Lowpass);
    xa_stage_state!(xa_under_stretch, Stretch);
    xa_stage_state!(xa_voice_head, Voice);

    scratch_test!(replaced_ramp_calls_replaced_xa, c, {
        ww(c, OBJ, EAXA_MEM_DECODE);
        ww(c, OBJ + EM_DECODER, ST);
        ww(c, TEMPBUF + 4, ARR);
        c.object::<Eaxa>(ST).decoder.size = 64;
        hook(EAXA_MEM_DECODE, change_xa_size);
        crate::snd_ee::tests::replaced_test_ramp(c, OBJ);
        assert_eq!(c.object::<Eaxa>(ST).decoder.size, 65);
    });

    macro_rules! stage_hook {
        ($name:ident, $stage:expr) => {
            scratch_test!($name, c, {
                hook($stage, |c| {
                    change_block(c);
                    set_ret(c, 0);
                    ret(c);
                });
                resample_with_hook(c, $stage);
            });
        };
    }

    stage_hook!(hook_pcm_mem, PCM16_MEM_DECODE);
    stage_hook!(hook_pcm_loop, PCM16_LOOP_DECODE);
    stage_hook!(hook_pcm_stream, PCM16_STREAM_DECODE);

    stage_hook!(hook_utk_mem, UTK_MEM_DECODE);
    stage_hook!(hook_utk_loop, UTK_LOOP_DECODE);
    stage_hook!(hook_utk_stream, UTK_STREAM_DECODE);

    stage_hook!(hook_xa_mem, EAXA_MEM_DECODE);
    stage_hook!(hook_xa_loop, EAXA_LOOP_DECODE);
    stage_hook!(hook_xa_stream, EAXA_STREAM_DECODE);

    fn writer_hook(c: &mut Cpu) {
        change_block(c);
        fall_back(c);
    }

    scratch_test!(hook_pcm_writer, c, {
        hook(PCM16_TO_FLOAT, writer_hook);
        ww(c, OBJ + DP_TOTAL, 20);
        ww(c, OBJ + DP_BITS16, 1);
        ww(c, OBJ + DP_SAMPLES, IN);
        resample_with_hook(c, PCM16_MEM_DECODE);
    });

    macro_rules! utk_writer {
        ($name:ident, $at:expr) => {
            scratch_test!($name, c, {
                masks(c);
                let u = &mut c.object::<Utk>(U).decoder;
                u.remaining = 12;
                u.bits = 8;
                u.ptr = IN + 1;
                ww(c, OBJ + DM_END, 12);
                ww(c, OBJ + DM_DECODER, U);
                hook($at, writer_hook);
                resample_with_hook(c, UTK_MEM_DECODE);
            });
        };
    }

    utk_writer!(hook_utk_decode, UTK_DECODE);
    utk_writer!(hook_utk_frame, UTK_DECODE_FRAME);

    macro_rules! xa_writer {
        ($name:ident, $at:expr) => {
            scratch_test!($name, c, {
                xa_block(c, EM_DECODER);
                ww(c, OBJ + EM_TOTAL, 28);
                wb(c, IN, eaxa::RAW_HEADER);
                c.object::<Eaxa>(ST);
                hook($at, writer_hook);
                resample_with_hook(c, EAXA_MEM_DECODE);
            });
        };
    }

    xa_writer!(hook_xa_decode, EAXA_DECODE);
    xa_writer!(hook_xa_blocks, EAXA_DECODE_BLOCKS);
    xa_writer!(hook_xa_raw, EAXA_DECODE_RAW);

    fn change_xa_size(c: &mut Cpu) {
        assert_eq!(rw(c, ST + 12), 64);
        ww(c, ST + 12, 65);
        set_ret(c, 0);
        ret(c);
    }

    scratch_test!(hook_xa_loop_feed, c, {
        ww(c, OBJ + DU_DECODER, ST);
        ww(c, OBJ + XL_SAMPLE, IN);
        ww(c, OBJ + XL_SUSTAIN_START, 28);
        c.object::<Eaxa>(ST).decoder.size = 64;
        hook(EAXA_SET_INPUT, change_xa_size);
        dec_eaxa_decode_loop(c, OBJ, 0, OUT).unwrap();
        assert_eq!(c.object::<Eaxa>(ST).decoder.size, 65);
    });

    scratch_test!(hook_xa_history, c, {
        c.object::<Eaxa>(ST).decoder.size = 64;
        hook(EAXA_SET_HISTORY, change_xa_size);
        call_eaxa_set_history(c, ST, CUR).unwrap();
        assert_eq!(c.object::<Eaxa>(ST).decoder.size, 65);
    });

    // Each helper runs at least once. Change an unused word in the
    // borrowed scratch buffer on the first call and leave it there.
    fn touch_scratch(c: &mut Cpu) {
        let at = OUT + Scratch::SIZE - 4;
        match rw(c, at) {
            77 => ww(c, at, 78),
            78 => (),
            value => panic!("scratch word {value}"),
        }
        fall_back(c);
    }

    macro_rules! frame_helper {
        ($name:ident, $at:expr) => {
            scratch_test!($name, c, {
                masks(c);
                let u = &mut c.object::<Utk>(U).decoder;
                u.remaining = 1;
                u.mode = 1;
                u.bits = 8;
                u.ptr = IN + 1;
                ww(c, CUR, OUT + 16);
                hook($at, touch_scratch);
                assert_eq!(utk_decode(c, U, CUR, 1).unwrap(), 1);
                assert_eq!(c.object::<Scratch>(OUT).samples[2047], 78);
            });
        };
    }

    frame_helper!(hook_read_bits, UTK_READ_BITS);
    frame_helper!(hook_skip_bits, UTK_SKIP_BITS);
    frame_helper!(hook_excitation, UTK_DECODE_EXCITATION);
    frame_helper!(hook_interpolate, UTK_INTERPOLATE);
    frame_helper!(hook_synthesize, UTK_SYNTHESIZE);
    frame_helper!(hook_rc_to_lpc, UTK_RC_TO_LPC);
    frame_helper!(hook_lpc_filter, UTK_LPC_FILTER);

    scratch_test!(hook_read_header, c, {
        masks(c);
        c.object::<Utk>(U).decoder.whole = 1;
        hook(UTK_READ_BITS, touch_scratch);
        feed_utk(c, U, IN, 12).unwrap();
        assert_eq!(c.object::<Scratch>(OUT).samples[2047], 78);
    });

    fn change_shift(c: &mut Cpu) {
        assert_eq!(rw(c, U + utk::SHIFTREG), 42);
        ww(c, U + utk::SHIFTREG, 43);
        set_ret(c, 0);
        ret(c);
    }

    macro_rules! state_hook {
        ($name:ident, $at:expr, $call:ident, $($arg:expr),+) => {
            scratch_test!($name, c, {
                c.object::<Utk>(U).decoder.shift = 42;
                hook($at, change_shift);
                $call(c, U, $($arg),+).unwrap();
                assert_eq!(c.object::<Utk>(U).decoder.shift, 43);
            });
        };
    }

    state_hook!(hook_utk_state, UTK_SET_STATE, call_utk_set_state, CUR);
    state_hook!(hook_utk_mode, UTK_SET_MODE, call_utk_set_mode, 1);
    state_hook!(hook_utk_input, UTK_SET_INPUT, feed_utk, IN, 12);

    scratch_test!(hook_get_state_replaces_decoder, c, {
        c.object::<Utk>(U).decoder.shift = 42;
        hook(UTK_GET_STATE, |c| {
            ww(c, OBJ + DM_DECODER, ST);
            let out = arg(c, 0);
            ww(c, out, 71);
            change_shift(c);
        });
        init_utk_state(c, OBJ + DM_DECODER, U).unwrap();
        assert_eq!(c.object::<Utk>(U).decoder.shift, 43);
        assert_eq!(c.object::<Utk>(ST).decoder.shift, 71);
    });

    scratch_test!(scratch_pcm_mem, c, {
        ww(c, OBJ + DP_TOTAL, 16);
        ww(c, OBJ + DP_BITS16, 1);
        ww(c, OBJ + DP_SAMPLES, IN);
        for i in 0..8 {
            ww(c, IN + 4 * i, 0x8000_7fff);
        }
        decode(c, PCM16_MEM_DECODE, 16, 1, &[32767., -32768.].repeat(8));
    });

    scratch_test!(scratch_pcm_loop, c, {
        ww(c, OBJ + PL_END, 1);
        ww(c, OBJ + PL_BITS16, 1);
        ww(c, OBJ + DP_SAMPLES, IN);
        ww(c, IN, 0xfffe_0003);
        decode(c, PCM16_LOOP_DECODE, 4, 1, &[3., -2., 3., -2.]);
    });

    scratch_test!(scratch_pcm_stream, c, {
        ww(c, OBJ + PS_TOTAL, 6);
        ww(c, OBJ + PS_CURRENT, 1);
        wb(c, OBJ + PS_BITS16, 1);
        ww(c, OBJ + PS_SAMPLE, IN);
        ww(c, IN, 0x0007_0000);
        ww(c, IN + 4, 0xfffd_0002);
        ww(c, IN + 8, 0xffff_0004);
        decode(c, 0x003c_9c08, 5, 5, &[7., 2., -3., 4., -1.]);
    });

    scratch_test!(scratch_scalar_hook, c, {
        // A nested replacement sees the real output even though the
        // decoder adapter and its caller are both native.
        hook(PCM16_SCALAR, |c| {
            let dst = arg(c, 2);
            assert_eq!(rw(c, dst), 77);
            ww(c, dst, 5.0f32.to_bits());
            ret(c);
        });
        ww(c, OBJ, PCM16_MEM_DECODE);
        ww(c, OBJ + DP_TOTAL, 20);
        ww(c, OBJ + DP_BITS16, 1);
        ww(c, OBJ + DP_SAMPLES, IN);
        ww(c, OBJ2 + 8, OBJ);
        ww(c, OBJ2 + 0x1c, 0x8000);
        crate::snd_dsp::dsp_resample_process(c, OBJ2, 16, OUT, OUT + 0x3000).unwrap();
        assert_eq!(c.object::<Scratch>(OUT).samples[0], 5.0f32.to_bits());
    });

    scratch_test!(scratch_padding_crosses_end, c, {
        mem_zero(c, OUT + Scratch::SIZE - 4, 2);
        let samples = &c.live_object::<Scratch>(OUT).unwrap().samples;
        assert_eq!(samples[2046..], [77, 0]);
    });

    /// Gated fakes of the callees that are too heavy or too stateful to run for real: with the
    /// gate word off they run the generated body.
    macro_rules! gated {
        ($name:ident, $addr:expr, $generated:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                fakes::fake_call(c, $addr);
            }
        };
    }
    gated!(
        fake_mem_alloc,
        0x003b_5c60,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_mem_free,
        0x003b_5e98,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_release,
        0x003c_7010,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_utk_set_state,
        UTK_SET_STATE,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_utk_set_input,
        UTK_SET_INPUT,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_eaxa_set_history,
        EAXA_SET_HISTORY,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    gated!(
        fake_eaxa_set_input,
        EAXA_SET_INPUT,
        ssx3_game_base::difftest::fakes::deleted_body
    );

    /// `SND_UtkDecode`: answers the scripted counts in turn.
    fn fake_utk_decode(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        fakes::fake_call(c, UTK_DECODE);
        let n = c.bus.read32(CALLS_DECODE);
        c.bus.write32(CALLS_DECODE, n + 1);
        let k = c.bus.read32(SCRIPT + 4 * (n % 8));
        c.g[V0][0] = sx(k);
    }

    /// `SND_EaxaDecode`: answers the scripted counts in turn.
    fn fake_eaxa_decode(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        fakes::fake_call(c, EAXA_DECODE);
        let n = c.bus.read32(CALLS_DECODE);
        c.bus.write32(CALLS_DECODE, n + 1);
        let k = c.bus.read32(SCRIPT + 4 * (n % 8));
        c.g[V0][0] = sx(k);
    }

    /// `SNDSTRM_PopBlock`: answers the scripted `{block, samples}` pairs in turn and stores the
    /// sample count where the caller asked for it.
    fn fake_pop_block(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let samples_at = c.g[A2][0] as u32;
        fakes::fake_call(c, 0x003c_6de0);
        let n = c.bus.read32(CALLS_POP);
        c.bus.write32(CALLS_POP, n + 1);
        let at = SCRIPT_POP + 8 * (n % 4);
        let (block, samples) = (c.bus.read32(at), c.bus.read32(at + 4));
        c.bus.write32(samples_at, samples);
        c.g[V0][0] = sx(block);
    }

    /// `SND_UtkDecodeFrame`: leaves the bit reader at the scripted header.
    fn fake_utk_decode_frame(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let u = c.g[A0][0] as u32;
        fakes::fake_call(c, UTK_DECODE_FRAME);
        let at = c.bus.read32(FRAME_PTR);
        c.bus.write32(u + utk::DATAPTR, at);
    }

    fn install() {
        macro_rules! h {
            ($shard:ident, $slot:ident, $fake:ident) => {
                hook(
                    ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                    $fake,
                );
            };
        }
        h!(s13, OVERRIDE_003B5C60, fake_mem_alloc);
        h!(s13, OVERRIDE_003B5E98, fake_mem_free);
        h!(s13, OVERRIDE_003C7010, fake_release);
        h!(s13, OVERRIDE_003C6DE0, fake_pop_block);
        h!(s14, OVERRIDE_003CE0B8, fake_utk_set_state);
        h!(s14, OVERRIDE_003CDDE8, fake_utk_set_input);
        h!(s14, OVERRIDE_003CD190, fake_eaxa_set_history);
        h!(s14, OVERRIDE_003CCF60, fake_eaxa_set_input);
        h!(s14, OVERRIDE_003CDE68, fake_utk_decode);
        h!(s14, OVERRIDE_003CCF90, fake_eaxa_decode);
        h!(s14, OVERRIDE_003CD878, fake_utk_decode_frame);
    }

    /// newlib's `memcpy` and `memset`, which the old bodies called and the native decoders do
    /// without ([`mem_copy`], [`mem_zero`]): what they did shows in RAM, which is compared.
    const MEMCPY: u32 = 0x0041_605c;
    const MEMSET: u32 = 0x0041_6210;

    fn copy_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            MEMCPY | MEMSET => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    /// Where the wrapped bodies leave their 64-bit `v0` (the boundary oracle compares RAM, not
    /// registers; all 64 bits, so a wrong sign extension shows).
    const RET_AT: u32 = DATA + 0x7e00;

    /// Wrap a body (old or typed) so that its `v0` lands in RAM.
    macro_rules! with_v0 {
        ($typed:ident, $typedf:expr) => {
            fn $typed(c: &mut Cpu) {
                ($typedf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RET_AT, v);
            }
        };
    }

    /// Boundary run: a scrambled machine with the game image at `entry` (the generated twin
    /// needs `pc`), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        install();
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5dec_0000 ^ entry as u64, 0);
                elf_image(c);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            copy_map,
            &[],
        );
    }

    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    fn word(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn bytes(c: &mut Cpu, r: &mut Rng, at: u32, n: u32) {
        for i in 0..n {
            c.bus.write8(at + i, r.next_u32() as u8);
        }
    }

    fn floats(c: &mut Cpu, r: &mut Rng, at: u32, n: u32, range: f32) {
        for i in 0..n {
            c.bus.write32(at + 4 * i, r.f32(range));
        }
    }

    fn edge_floats(c: &mut Cpu, r: &mut Rng, at: u32, n: u32) {
        for i in 0..n {
            c.bus.write32(at + 4 * i, r.edge_f32());
        }
    }

    /// A UTK state with a consistent bit reader (over `data`) and finite floats everywhere.
    fn utk_obj(c: &mut Cpu, r: &mut Rng, u: u32, data: u32) {
        bytes(c, r, data, 0x2000);
        word(c, u + utk::DATAPTR, data + r.next_u32() % 64);
        word(c, u + utk::SHIFTREG, r.next_u32() & 0x7fff);
        word(c, u + utk::BITCOUNT, 8 + r.next_u32() % 8);
        word(c, u + utk::MODE, r.next_u32() & 1);
        word(c, u + utk::VOICING_THRESHOLD, r.next_u32() % 48);
        floats(c, r, u + utk::STEPVAL, 64, 300.0);
        floats(c, r, u + utk::COEFF, 12, 0.9);
        floats(c, r, u + utk::OUTPUT, 12, 1.0);
        floats(c, r, u + utk::HISTORY, 324, 1000.0);
        floats(c, r, u + utk::DATA, 432, 1000.0);
    }

    /// An EA-XA stream at `at`: compressed blocks (a header that is not 0xee and 14 bytes) and
    /// raw ones (0xee, 60 bytes).
    fn eaxa_stream(c: &mut Cpu, r: &mut Rng, at: u32) {
        let mut p = at;
        for _ in 0..8 {
            if r.next_u32() % 4 == 0 {
                c.bus.write8(p, 0xee);
                bytes(c, r, p + 1, 60);
                p += 61;
            } else {
                let h = r.next_u32() as u8;
                c.bus.write8(p, if h == 0xee { 0xed } else { h });
                bytes(c, r, p + 1, 14);
                p += 15;
            }
        }
    }

    // --- Accessors and thunks. -----------------------------------------------------------

    #[test]
    fn eaxa_set_history_boundary() {
        run(a_eaxa_set_history, EAXA_SET_HISTORY, SEEDS, &|c, r, _| {
            edge_floats(c, r, ARR, 2);
            args(c, &[OBJ, ARR]);
        });
    }

    #[test]
    fn utk_set_mode_boundary() {
        run(a_utk_set_mode, UTK_SET_MODE, SEEDS, &|c, r, _| {
            let v = r.next_u32();
            args(c, &[OBJ, v]);
        });
    }

    #[test]
    fn utk_set_state_boundary() {
        run(a_utk_set_state, UTK_SET_STATE, SEEDS, &|c, r, _| {
            for i in 0..3 {
                let v = r.next_u32();
                word(c, ARR + 4 * i, v);
            }
            args(c, &[OBJ, ARR]);
        });
    }

    /// Both outcomes of the no-data and busy checks, and the attach.
    #[test]
    fn eaxa_set_input_boundary() {
        run(a_eaxa_set_input, EAXA_SET_INPUT, SEEDS, &|c, r, seed| {
            let busy = if seed % 3 == 0 { r.next_u32() | 1 } else { 0 };
            word(c, OBJ + eaxa::REMAINING, busy);
            let data = if seed % 5 == 0 { 0 } else { IN };
            let (size, count) = (r.next_u32(), r.next_u32());
            args(c, &[OBJ, data, size, count]);
        });
    }

    /// The decoder library's allocator and deallocator pointers are faked; arguments pass
    /// through.
    #[test]
    fn utk_alloc_boundary() {
        run(a_utk_alloc, 0x003c_d1a8, SEEDS, &|c, r, seed| {
            word(c, CODA_NEW, NOWHERE + 0x10 * (seed % 5));
            let a = [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()];
            args(c, &a);
        });
    }

    #[test]
    fn utk_free_boundary() {
        run(a_utk_free, 0x003c_d1d0, SEEDS, &|c, r, seed| {
            word(c, CODA_DELETE, NOWHERE + 0x10 * (seed % 5));
            let a = [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()];
            args(c, &a);
        });
    }

    /// No decoder (nothing called) and a decoder (`SND_UtkFree` then the faked deallocator).
    #[test]
    fn dec_utk_free_boundary() {
        run(a_dec_utk_free, 0x003c_93f8, SEEDS, &|c, r, seed| {
            word(c, CODA_DELETE, NOWHERE);
            let decoder = if seed % 3 == 0 {
                0
            } else {
                r.next_u32() | 0x10
            };
            word(c, OBJ + 0x28, decoder);
            args(c, &[OBJ, r.next_u32()]);
        });
    }

    #[test]
    fn dec_alloc_thunk_boundary() {
        run(a_dec_alloc_thunk, 0x003c_7cc0, SEEDS, &|c, r, _| {
            word(c, GATE, MAGIC);
            let a = [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()];
            args(c, &a);
        });
    }

    #[test]
    fn dec_free_thunk_boundary() {
        run(a_dec_free_thunk, 0x003c_7ce0, SEEDS, &|c, r, _| {
            word(c, GATE, MAGIC);
            let a = [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()];
            args(c, &a);
        });
    }

    // --- UTK: header and input. ----------------------------------------------------------

    /// With and without the whole-init header (the gain table, the three clears).
    #[test]
    fn utk_parse_header_boundary() {
        run(a_utk_parse_header, 0x003c_d6f0, SEEDS, &|c, r, seed| {
            utk_obj(c, r, U, IN);
            let whole = (seed % 3 != 0) as u32;
            let junk = r.next_u32();
            args(c, &[junk, IN + 0x40 * (seed % 8), U, whole]);
        });
    }

    /// No data, busy, codec 1 with and without the 0xee marker, codec 0; the whole-init flag
    /// on and off.
    #[test]
    fn utk_set_input_boundary() {
        run(a_utk_set_input, UTK_SET_INPUT, SEEDS, &|c, r, seed| {
            utk_obj(c, r, U, IN);
            word(c, U + utk::REMAINING, if seed % 4 == 0 { 7 } else { 0 });
            word(c, U + utk::CODEC_VERSION, pick(r, &[0, 1, 1, 2]));
            word(c, U + utk::DO_WHOLE_INIT, r.next_u32() & 1);
            if seed % 2 == 0 {
                c.bus.write8(IN, 0xee);
            }
            let data = if seed % 9 == 0 { 0 } else { IN };
            let (size, count) = (r.next_u32() % 4000, r.next_u32() % 400);
            args(c, &[U, data, size, count]);
        });
    }

    /// The decoder object and its configuration; the real allocator pointer answers a block
    /// the real reset, state and input functions then work on; both codec modes (below and from
    /// version 3).
    #[test]
    fn dec_utk_init_mem_boundary() {
        run(a_dec_utk_init_mem, 0x003c_9420, HEAVY, &|c, r, seed| {
            bytes(c, r, INIT_IN, 0x400);
            word(c, CODA_NEW, NOWHERE);
            word(c, INIT_CFG, INIT_IN);
            word(c, INIT_CFG + 0xc, pick(r, &[0, 1, 5, 100]));
            word(c, INIT_CFG + 0x24, seed % 5);
            args(c, &[INIT_THIS, INIT_CFG]);
        });
    }

    // --- UTK: filter, excitation, frame. -------------------------------------------------

    /// A bit reader over random input: bit counts on both sides of the refill, a random shift
    /// register, and a width 0..=9 (`UTK_BIT_MASKS` has ten entries; the table after it is not
    /// masks, and the decoder reads at most 8 bits).
    fn reader(c: &mut Cpu, r: &mut Rng, seed: u32) {
        bytes(c, r, IN, 0x100);
        word(c, READER + utk::DATAPTR, IN + r.next_u32() % 64);
        word(c, READER + utk::SHIFTREG, r.next_u32());
        word(c, READER + utk::BITCOUNT, 8 + r.next_u32() % 25);
        args(c, &[READER, seed % 10]);
    }

    /// `SND_UtkReadBits` / `SND_UtkSkipBits` over [`reader`]'s states.
    #[test]
    fn utk_read_bits_boundary() {
        with_v0!(t, a_utk_read_bits);
        run(t, UTK_READ_BITS, SEEDS * 3, &reader);
    }

    #[test]
    fn utk_skip_bits_boundary() {
        run(a_utk_skip_bits, UTK_SKIP_BITS, SEEDS * 3, &reader);
    }

    /// `SND_UtkInterpolate`: sample-range floats, and edge patterns (zeros, denormals, the
    /// largest values, NaN/inf bit patterns).
    #[test]
    fn utk_interpolate_boundary() {
        run(a_utk_interpolate, UTK_INTERPOLATE, SEEDS, &|c, r, seed| {
            let p = ARR + 0x40;
            if seed % 2 == 0 {
                floats(c, r, p - 0x20, 0x100, 30000.0);
            } else {
                edge_floats(c, r, p - 0x20, 0x100);
            }
            args(c, &[p]);
        });
    }

    /// `SND_UtkRcToLpc`: coefficients in the quantiser's range (below 1 in magnitude), and edge
    /// patterns; the output starts as garbage (the recursion reads back what it wrote).
    #[test]
    fn utk_rc_to_lpc_boundary() {
        run(a_utk_rc_to_lpc, UTK_RC_TO_LPC, SEEDS * 2, &|c, r, seed| {
            if seed % 2 == 0 {
                floats(c, r, ARR, 12, 0.99);
            } else {
                edge_floats(c, r, ARR, 12);
            }
            edge_floats(c, r, ARR + 0x100, 12);
            args(c, &[ARR, ARR + 0x100]);
        });
    }

    /// `SND_UtkSynthesize`: the real `SND_UtkRcToLpc` and `SND_UtkLpcFilter` run; every
    /// subframe offset the decoder uses and past it, 0..4 blocks.
    #[test]
    fn utk_synthesize_boundary() {
        run(a_utk_synthesize, UTK_SYNTHESIZE, HEAVY, &|c, r, seed| {
            utk_obj(c, r, U, IN);
            args(c, &[U, (seed * 7) % 64, seed % 5]);
        });
    }

    /// `SND_DecUtk_DecodeMem`: already at the end (-1), a full decode, a short one (the rest
    /// cleared: the old body's `memset`), nothing decoded, and a negative decode result;
    /// requests 0..255.
    #[test]
    fn dec_utk_decode_mem_boundary() {
        with_v0!(t, a_dec_utk_decode_mem);
        run(t, UTK_MEM_DECODE, SEEDS * 2, &|c, r, seed| {
            word(c, GATE, MAGIC);
            word(c, CALLS_DECODE, 0);
            bytes(c, r, OBJ, 0x40);
            let n = r.next_u32() % 0x100;
            let ended = seed % 5 == 0;
            word(
                c,
                OBJ + DM_END,
                if ended {
                    0x100
                } else {
                    0x1000 + r.next_u32() % 0x100
                },
            );
            word(
                c,
                OBJ + DM_POS,
                if ended {
                    0x100 + r.next_u32() % 4
                } else {
                    r.next_u32() % 0x1000
                },
            );
            word(c, OBJ + DM_DECODER, U);
            let k = match seed % 4 {
                0 => n,
                1 => r.next_u32() % (n + 1),
                2 => 0,
                _ => 0xffff_ffff,
            };
            word(c, SCRIPT, k);
            floats(c, r, OUT - 0x10, 0x120, 1.0);
            let junk = r.next_u32();
            args(c, &[OBJ, n, junk, OUT]);
        });
    }

    /// One to three blocks, and the counts below one (one block still runs); finite and edge
    /// floats. The first case has one block whose last sum ends at -0, which the final `+ 0` makes
    /// +0, and a denormal tap.
    #[test]
    fn utk_lpc_filter_boundary() {
        /// The FPU registers the filter leaves, for the comparison.
        fn record(c: &mut Cpu) {
            let left = c.f;
            for (i, bits) in left.into_iter().chain([c.facc]).enumerate() {
                word(c, FPU_LEFT + 4 * i as u32, bits);
            }
        }
        const FPU_LEFT: u32 = OUT + 0x1000;
        run(
            |c| {
                a_utk_lpc_filter(c);
                record(c);
            },
            0x003c_e410,
            SEEDS,
            &|c, r, seed| {
                floats(c, r, ARR, 12, 1.5);
                floats(c, r, ARR + 0x40, 12, 100.0);
                if seed % 4 == 3 {
                    edge_floats(c, r, OUT, 36);
                } else {
                    floats(c, r, OUT, 36, 100.0);
                }
                let mut blocks = pick(r, &[1, 2, 3, 0, 0xffff_ffff]);
                if seed == 0 {
                    blocks = 1;
                    for i in 0..LPC_ORDER as u32 {
                        for at in [ARR, ARR + 0x40, OUT] {
                            word(c, at + 4 * i, 0);
                        }
                    }
                    word(c, ARR, 1.0f32.to_bits());
                    word(c, ARR + 4, 1);
                    word(c, OUT + 4 * 10, 0x0080_0000);
                    word(c, OUT + 4 * 11, 0x8080_0001);
                }
                args(c, &[blocks, ARR, ARR + 0x40, OUT]);
            },
        );
    }

    /// Voiced and unvoiced, strides 1 and 2: every symbol class (value, zero run clipped or
    /// not, escape with both signs) comes from the real tables and a random bit stream.
    #[test]
    fn utk_decode_excitation_boundary() {
        run(
            a_utk_decode_excitation,
            UTK_DECODE_EXCITATION,
            SEEDS,
            &|c, r, seed| {
                bytes(c, r, IN, 0x400);
                word(c, READER + utk::DATAPTR, IN + r.next_u32() % 16);
                word(c, READER + utk::SHIFTREG, r.next_u32() & 0x7fff);
                word(c, READER + utk::BITCOUNT, 8 + r.next_u32() % 8);
                for i in 0..0x100 {
                    word(c, OUT + 4 * i, 0x7e7e_7e7e);
                }
                let voiced = (seed % 2) as u32;
                let stride = 1 + (seed / 2 % 2);
                args(c, &[READER, voiced, OUT, stride]);
            },
        );
    }

    /// Both modes (full and reduced bandwidth, with the zero bit on and off: zeroed or
    /// interpolated gaps), voiced and unvoiced, over the real bit reader, excitation,
    /// interpolation and synthesis.
    #[test]
    fn utk_decode_frame_boundary() {
        run(a_utk_decode_frame, UTK_DECODE_FRAME, HEAVY, &|c, r, _| {
            // Use a uniform quantizer and a two-state, three-bit alphabet.
            // Both states include escapes, zero runs and signed samples.
            for n in 0..10 {
                word(c, UTK_BIT_MASKS + 4 * n, (1 << n) - 1);
            }
            for i in 0..64 {
                word(c, RC_TABLE + 4 * i, ((i as f32 - 31.5) / 64.0).to_bits());
            }
            for i in 0..512 {
                let symbol = (i & 7) ^ (i >> 8);
                c.bus.write8(UTK_SYMBOLS + i, symbol as u8);
            }
            for sym in 0..8 {
                let at = UTK_CODES + 12 * sym;
                word(c, at, sym & 1);
                word(c, at + 4, 3);
                word(c, at + 8, (sym as f32 - 5.5).to_bits());
            }
            utk_obj(c, r, U, IN);
            args(c, &[U]);
        });
    }

    /// The frame decoder is faked: its answer is the header the bit reader is left at. The
    /// stream has frames left or not, a partial frame pending or not, codec 1 with a PCM patch
    /// pending, followed by an 0xee tag or not.
    #[test]
    fn utk_decode_boundary() {
        run(a_utk_decode, UTK_DECODE, SEEDS, &|c, r, seed| {
            utk_obj(c, r, U, IN);
            word(c, GATE, MAGIC);
            word(c, U + utk::REMAINING, pick(r, &[0, 5, 100, 432, 500, 1000]));
            word(c, U + utk::BUFFRAMES, pick(r, &[0, 1, 100, 432]));
            word(c, U + utk::CODEC_VERSION, pick(r, &[0, 1, 1]));
            let pending = seed % 3 == 0;
            word(c, U + utk::HAS_PCM, pending as u32);
            // The header: start (BE) 0..200, count (BE) 0..100, the samples, then a tag.
            let hdr = IN + 0x1000;
            word(c, FRAME_PTR, hdr);
            let (start, count) = (r.next_u32() % 200, r.next_u32() % 100);
            c.bus.write8(hdr - 1, 0);
            c.bus.write8(hdr, start as u8);
            c.bus.write8(hdr + 1, 0);
            c.bus.write8(hdr + 2, count as u8);
            bytes(c, r, hdr + 3, 2 * count);
            let tag = if r.next_u32() % 2 == 0 { 0xee } else { 0x11 };
            c.bus.write8(hdr + 3 + 2 * count, tag);
            if !pending && r.next_u32() % 2 == 0 {
                c.bus.write8(hdr - 1, 0xee);
            }
            word(c, CUR, OUT);
            let n = pick(r, &[0, 1, 50, 432, 433, 900, 0xffff_fff0]);
            args(c, &[U, CUR, n]);
        });
    }

    // --- The UTK stream decoder. ---------------------------------------------------------

    /// `SND_UtkDecode`, `SND_UtkSetState` and `SND_UtkSetInput` are faked (the first answers a
    /// script that ends the request): the loop restarts any number of times.
    #[test]
    fn dec_utk_decode_loop_boundary() {
        run(a_dec_utk_decode_loop, UTK_LOOP_DECODE, SEEDS, &|c, r, _| {
            word(c, GATE, MAGIC);
            let n = pick(r, &[0, 1, 5, 100, 0xffff_ffff]);
            for i in 0..8 {
                let k = pick(r, &[0, 0, 1, 7, n, n.wrapping_add(3)]);
                word(c, SCRIPT + 4 * i, k);
            }
            word(c, SCRIPT + 28, n.wrapping_add(1));
            word(c, OBJ + DU_DECODER, U);
            word(c, OBJ + DU_POS, r.next_u32() % 1000);
            let start = r.next_u32() % 100;
            word(c, OBJ + DU_LOOP_START, start);
            word(c, OBJ + DU_LOOP_END, start + r.next_u32() % 300);
            word(c, OBJ + DU_DATA, IN);
            let junk = r.next_u32();
            args(c, &[OBJ, n, junk, OUT]);
        });
    }

    // --- EA-XA. --------------------------------------------------------------------------

    /// Compressed and raw blocks (the raw block's callee is real), the count running out
    /// mid-block, zero and negative counts, all predictors and shifts.
    #[test]
    fn eaxa_decode_blocks_boundary() {
        run(
            a_eaxa_decode_blocks,
            EAXA_DECODE_BLOCKS,
            SEEDS,
            &|c, r, _| {
                eaxa_stream(c, r, IN);
                word(
                    c,
                    ST + eaxa::ST_LEFT,
                    pick(r, &[0, 1, 28, 29, 56, 57, 100, 0xffff_fff0]),
                );
                edge_floats(c, r, ST + eaxa::ST_HIST1, 2);
                word(c, ST + eaxa::ST_INPUT, IN);
                word(c, ST + eaxa::ST_OUTPUT, OUT);
                args(c, &[ST]);
            },
        );
    }

    /// Nothing left; pending samples copied out (all or part of them); whole blocks; a
    /// remainder decoded into the block buffer and left pending; the stream running out.
    #[test]
    fn eaxa_decode_boundary() {
        run(a_eaxa_decode, EAXA_DECODE, SEEDS, &|c, r, _| {
            eaxa_stream(c, r, IN);
            floats(c, r, RDB, 40, 1000.0);
            floats(c, r, OBJ + eaxa::BUF, 28, 1000.0);
            word(c, OBJ + eaxa::REMAINING, pick(r, &[0, 9, 28, 57, 100, 300]));
            word(c, OBJ + eaxa::PENDING, pick(r, &[0, 5, 12, 40]));
            word(c, OBJ + eaxa::READ, RDB);
            edge_floats(c, r, OBJ + eaxa::HIST1, 2);
            word(c, OBJ + eaxa::INPUT, IN);
            word(c, CUR, OUT);
            let n = pick(r, &[0, 1, 5, 27, 28, 29, 56, 60, 100, 400]);
            args(c, &[OBJ, CUR, n]);
        });
    }

    /// The decoder, the stream calls and the history and input setters are faked (the decoder
    /// answers a script that ends the request): nothing to release or something; the stream
    /// delivering blocks (old and new codec versions: the history seed sticks) or running dry
    /// (cleared remainder only when samples were decoded since the last release).
    #[test]
    fn dec_eaxa_decode_stream_boundary() {
        run(
            a_dec_eaxa_decode_stream,
            EAXA_STREAM_DECODE,
            SEEDS,
            &|c, r, _| {
                word(c, GATE, MAGIC);
                let n = pick(r, &[0, 1, 5, 40, 100, 0xffff_ffff]);
                for i in 0..8 {
                    let k = pick(r, &[0, 0, 1, 7, n, n.wrapping_add(3)]);
                    word(c, SCRIPT + 4 * i, k);
                }
                word(c, SCRIPT + 28, n.wrapping_add(1));
                for i in 0..4 {
                    let block = if r.next_u32() % 3 == 0 {
                        0
                    } else {
                        IN + 0x40 * i
                    };
                    word(c, SCRIPT_POP + 8 * i, block);
                    word(c, SCRIPT_POP + 8 * i + 4, pick(r, &[28, 56, 100]));
                }
                bytes(c, r, IN, 0x400);
                word(c, OBJ2 + DX_DECODER, OBJ);
                word(c, OBJ2 + DX_VERSION, pick(r, &[1, 2, 3, 4]));
                word(c, OBJ2 + DX_STREAM, r.next_u32() | 0x10);
                word(c, OBJ2 + DX_UNRELEASED, pick(r, &[0, 0, 17]));
                word(c, OBJ2 + DX_BLOCK_POS, r.next_u32() % 100);
                c.bus.write8(OBJ2 + DX_CHANNEL, r.next_u32() as u8);
                let junk = r.next_u32();
                args(c, &[OBJ2, n, junk, OUT]);
            },
        );
    }

    // --- Second list: decoder objects, allocator hooks, PCM16. ----------------------------

    /// The second gate (the stream tests fake only the popping, releasing and decoding calls:
    /// the state calls run for real, so the states built for them are compared through the
    /// decoder object) and the scripted "last block" answers.
    const GATE2: u32 = GATE + 0x20;
    const MAGIC2: u32 = 0x5dec_0d02;
    const SCRIPT_LAST: u32 = GATE + 0xc0;

    with_v0!(new_utk_reset, a_utk_reset);
    with_v0!(new_utk_get_state, a_utk_get_state);
    with_v0!(new_eaxa_reset, a_eaxa_reset);
    with_v0!(new_eaxa_get_history, a_eaxa_get_history);
    with_v0!(new_eaxa_alloc, a_eaxa_alloc);
    with_v0!(new_eaxa_free, a_eaxa_free);
    with_v0!(new_dec_utk_decode_stream, a_dec_utk_decode_stream);
    with_v0!(new_dec_pcm16_decode_mem, a_dec_pcm16_decode_mem);

    /// `SND_UtkDecode`, `SNDSTRM_ReleaseBytes` and `SNDSTRM_PopBlock` for the stream test, behind
    /// the second gate (with it off they fall through to what is hooked below them). The pop
    /// also answers the scripted "last block" word.
    fn fake_utk_decode_s(c: &mut Cpu) {
        if c.bus.read32(GATE2) != MAGIC2 {
            return fall_back(c);
        }
        fakes::fake_call(c, UTK_DECODE);
        let n = c.bus.read32(CALLS_DECODE);
        c.bus.write32(CALLS_DECODE, n + 1);
        let k = c.bus.read32(SCRIPT + 4 * (n % 8));
        c.g[V0][0] = sx(k);
    }

    fn fake_release_s(c: &mut Cpu) {
        if c.bus.read32(GATE2) != MAGIC2 {
            return fall_back(c);
        }
        fakes::fake_call(c, 0x003c_7010);
    }

    fn fake_pop_block_s(c: &mut Cpu) {
        if c.bus.read32(GATE2) != MAGIC2 {
            return fall_back(c);
        }
        let samples_at = c.g[A2][0] as u32;
        let last_at = c.g[A3][0] as u32;
        fakes::fake_call(c, 0x003c_6de0);
        let n = c.bus.read32(CALLS_POP);
        c.bus.write32(CALLS_POP, n + 1);
        let at = SCRIPT_POP + 8 * (n % 4);
        let (block, samples) = (c.bus.read32(at), c.bus.read32(at + 4));
        let last = c.bus.read32(SCRIPT_LAST + 4 * (n % 4));
        c.bus.write32(samples_at, samples);
        c.bus.write32(last_at, last);
        c.g[V0][0] = sx(block);
    }

    fn install_stream() {
        install();
        hook(0x003c_7010, fake_release_s);
        hook(0x003c_6de0, fake_pop_block_s);
        hook(UTK_DECODE, fake_utk_decode_s);
    }

    /// The decoder state of a fresh object: random words over the fields the functions touch.
    fn noise(c: &mut Cpu, r: &mut Rng, at: u32, words: u32) {
        for i in 0..words {
            let v = r.next_u32();
            word(c, at + 4 * i, v);
        }
    }

    #[test]
    fn utk_reset_boundary() {
        run(new_utk_reset, 0x003c_ddb8, SEEDS, &|c, r, _| {
            noise(c, r, OBJ + 0xd40, 12);
            args(c, &[OBJ]);
        });
    }

    #[test]
    fn utk_get_state_boundary() {
        run(new_utk_get_state, UTK_GET_STATE, SEEDS, &|c, r, _| {
            noise(c, r, OBJ, 0x40);
            noise(c, r, OBJ + 0xd40, 12);
            noise(c, r, ARR, 4);
            args(c, &[ARR, OBJ]);
        });
    }

    #[test]
    fn eaxa_reset_boundary() {
        run(new_eaxa_reset, 0x003c_cf40, SEEDS, &|c, r, _| {
            noise(c, r, OBJ, 0x2c);
            args(c, &[OBJ]);
        });
    }

    /// Finite and edge floats as the two history samples; the result pair goes through RAM.
    #[test]
    fn eaxa_get_history_boundary() {
        run(
            new_eaxa_get_history,
            EAXA_GET_HISTORY,
            SEEDS,
            &|c, r, seed| {
                if seed % 2 == 0 {
                    edge_floats(c, r, OBJ + eaxa::HIST1, 2);
                } else {
                    floats(c, r, OBJ + eaxa::HIST1, 2, 1000.0);
                }
                args(c, &[OBJ]);
            },
        );
    }

    /// The allocator and deallocator hooks are faked targets; arguments pass through and so
    /// does the result.
    #[test]
    fn eaxa_alloc_boundary() {
        run(new_eaxa_alloc, 0x003c_cef0, SEEDS, &|c, r, seed| {
            word(c, CODA_NEW, NOWHERE + 0x10 * (seed % 5));
            let a = [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()];
            args(c, &a);
        });
    }

    #[test]
    fn eaxa_free_boundary() {
        run(new_eaxa_free, 0x003c_cf18, SEEDS, &|c, r, seed| {
            word(c, CODA_DELETE, NOWHERE + 0x10 * (seed % 5));
            let a = [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()];
            args(c, &a);
        });
    }

    #[test]
    fn dec_set_alloc_func_boundary() {
        run(a_dec_set_alloc_func, 0x003c_c918, SEEDS, &|c, r, _| {
            let f = r.next_u32();
            word(c, CODA_NEW, r.next_u32());
            word(c, CODA_DELETE, r.next_u32());
            args(c, &[f]);
        });
    }

    #[test]
    fn dec_set_free_func_boundary() {
        run(a_dec_set_free_func, 0x003c_c928, SEEDS, &|c, r, _| {
            let f = r.next_u32();
            word(c, CODA_NEW, r.next_u32());
            word(c, CODA_DELETE, r.next_u32());
            args(c, &[f]);
        });
    }

    /// Free functions: no decoder (nothing called) and a decoder (the library's free, then the
    /// faked deallocator).
    fn free_fixture(c: &mut Cpu, r: &mut Rng, seed: u32, field: u32) {
        word(c, CODA_DELETE, NOWHERE);
        let decoder = if seed % 3 == 0 {
            0
        } else {
            r.next_u32() | 0x10
        };
        word(c, OBJ + field, decoder);
        args(c, &[OBJ, r.next_u32()]);
    }

    #[test]
    fn dec_utk_free_loop_boundary() {
        run(a_dec_utk_free_loop, 0x003c_95f0, SEEDS, &|c, r, seed| {
            free_fixture(c, r, seed, DU_DECODER)
        });
    }

    #[test]
    fn dec_utk_free_stream_boundary() {
        run(a_dec_utk_free_stream, 0x003c_9938, SEEDS, &|c, r, seed| {
            free_fixture(c, r, seed, DS_DECODER)
        });
    }

    #[test]
    fn dec_eaxa_free_stream_boundary() {
        run(a_dec_eaxa_free_stream, 0x003c_a5e8, SEEDS, &|c, r, seed| {
            free_fixture(c, r, seed, DX_DECODER)
        });
    }

    #[test]
    fn dec_eaxa_free_loop_boundary() {
        run(a_dec_eaxa_free_loop, 0x003c_a360, SEEDS, &|c, r, seed| {
            free_fixture(c, r, seed, DX_DECODER)
        });
    }

    /// The configuration, the real allocator hook answering a block the real reset, state and
    /// input functions then work on; `SND_UtkSetInput` sees the loop start's frame count (zero
    /// and non-zero).
    #[test]
    fn dec_utk_init_loop_boundary() {
        run(a_dec_utk_init_loop, 0x003c_9618, HEAVY, &|c, r, _| {
            bytes(c, r, INIT_IN, 0x400);
            word(c, CODA_NEW, NOWHERE);
            word(c, INIT_CFG + CFG_INPUT, INIT_IN);
            word(c, INIT_CFG + CFG_DATA, INIT_IN + 0x10);
            let start = pick(r, &[0, 1, 5, 40, 100]);
            word(c, INIT_CFG + CFG_LOOP_START, start);
            word(c, INIT_CFG + CFG_LOOP_END, start + r.next_u32() % 300);
            args(c, &[INIT_THIS, INIT_CFG]);
        });
    }

    /// Both codec generations: below version 3 the cfg's data, frames and sample range are kept
    /// for the decode loop's priming; from 3 up `SND_EaxaSetInput` gets the loop start's frame
    /// count.
    #[test]
    fn dec_eaxa_init_loop_boundary() {
        run(a_dec_eaxa_init_loop, 0x003c_a388, HEAVY, &|c, r, seed| {
            bytes(c, r, INIT_IN, 0x400);
            word(c, CODA_NEW, NOWHERE);
            word(c, INIT_CFG + CFG_INPUT, INIT_IN);
            word(c, INIT_CFG + CFG_DATA, INIT_IN + 0x10);
            word(c, INIT_CFG + CFG_FRAMES, pick(r, &[0, 1, 5, 100]));
            word(c, INIT_CFG + CFG_VERSION, seed % 5);
            let start = pick(r, &[0, 1, 5, 40, 100]);
            word(c, INIT_CFG + CFG_LOOP_START, start);
            word(c, INIT_CFG + CFG_LOOP_END, start + r.next_u32() % 300);
            args(c, &[INIT_THIS, INIT_CFG]);
        });
    }

    /// A voice description for the two stream initialisers: a small voice number (the real
    /// voice and stream lookups read the library state, which is clear here), the codec version
    /// and the frame count.
    fn stream_desc(c: &mut Cpu, r: &mut Rng) {
        word(c, INIT_CFG + 0x1c, pick(r, &[0, 1, 2, 3]));
        word(c, INIT_CFG + 0x24, r.next_u32());
        word(c, INIT_CFG + 0xc, r.next_u32());
        noise(c, r, INIT_THIS, 0x20);
    }

    #[test]
    fn dec_eaxa_init_stream_boundary() {
        run(a_dec_eaxa_init_stream, 0x003c_a610, HEAVY, &|c, r, _| {
            word(c, CODA_NEW, NOWHERE);
            stream_desc(c, r);
            args(c, &[INIT_THIS, INIT_CFG]);
        });
    }

    #[test]
    fn dec_utk_init_stream_boundary() {
        run(a_dec_utk_init_stream, 0x003c_9960, HEAVY, &|c, r, _| {
            word(c, CODA_NEW, NOWHERE);
            stream_desc(c, r);
            args(c, &[INIT_THIS, INIT_CFG]);
        });
    }

    /// The decode, pop and release calls are faked (the decoder answers a script that ends the
    /// request; the pop answers blocks, frame counts and the "last block" flag); the state
    /// calls (`GetState`, `SetState`, `SetMode`, `SetInput`) and `memset` run for real, so the
    /// states built per codec generation (below and from version 3), first or later block, are
    /// compared through the decoder object. Reached: nothing to release or something; the
    /// stream delivering blocks or ending (cleared remainder only when samples were decoded
    /// since the last release); `n` zero and negative.
    #[test]
    fn dec_utk_decode_stream_boundary() {
        install_stream();
        run(
            new_dec_utk_decode_stream,
            UTK_STREAM_DECODE,
            HEAVY,
            &|c, r, _| {
                utk_obj(c, r, U, IN);
                word(c, GATE2, MAGIC2);
                word(c, U + utk::REMAINING, pick(r, &[0, 0, 5]));
                word(c, U + utk::CODEC_VERSION, pick(r, &[0, 1]));
                word(c, U + utk::DO_WHOLE_INIT, r.next_u32() & 1);
                word(c, U + utk::BUFFRAMES, pick(r, &[0, 1, 100]));
                let n = pick(r, &[0, 1, 5, 40, 100, 0xffff_ffff]);
                for i in 0..8 {
                    let k = pick(r, &[0, 0, 1, 7, n, n.wrapping_add(3)]);
                    word(c, SCRIPT + 4 * i, k);
                }
                word(c, SCRIPT + 28, n.wrapping_add(1));
                for i in 0..4 {
                    let block = if r.next_u32() % 3 == 0 {
                        0
                    } else {
                        IN + 0x100 * (i + 1)
                    };
                    word(c, SCRIPT_POP + 8 * i, block);
                    word(c, SCRIPT_POP + 8 * i + 4, pick(r, &[5, 28, 100]));
                    word(c, SCRIPT_LAST + 4 * i, r.next_u32() % 2);
                }
                word(c, OBJ2 + DS_DECODER, U);
                word(c, OBJ2 + DS_VERSION, pick(r, &[1, 2, 3, 4]));
                word(c, OBJ2 + DS_HANDLE, r.next_u32() | 0x10);
                word(c, OBJ2 + DS_PREV, pick(r, &[0, 0, 17]));
                word(c, OBJ2 + DS_TOTAL, r.next_u32());
                c.bus.write16(OBJ2 + DS_CURRENT, r.next_u32() as u16);
                c.bus.write8(OBJ2 + DS_CHANNEL, r.next_u32() as u8);
                let junk = r.next_u32();
                args(c, &[OBJ2, n, junk, OUT]);
            },
        );
    }

    /// Whole-sample runs through the scalar routine (the lengths below four, the `n & 3`
    /// head, the groups of four) at the alignments halfword samples and word floats come in,
    /// negative counts included (head only).
    #[test]
    fn pcm16_to_float_scalar_boundary() {
        run(a_pcm16_to_float_scalar, 0x003c_9da0, SEEDS, &|c, r, _| {
            bytes(c, r, IN, 0x400);
            for i in 0..0x100 {
                word(c, OUT + 4 * i, 0x7e7e_7e7e);
            }
            let n = pick(
                r,
                &[
                    0,
                    1,
                    2,
                    3,
                    4,
                    5,
                    7,
                    8,
                    9,
                    12,
                    13,
                    100,
                    0xffff_ffff,
                    0xffff_fffc,
                ],
            );
            let src = IN + pick(r, &[0, 2, 4, 6]);
            let dst = OUT + pick(r, &[0, 4, 8, 16]);
            args(c, &[n, src, dst]);
        });
    }

    /// Misaligned source or destination (the whole block through the scalar routine); aligned
    /// ones with and without a remainder (`n & 15`), counts that are multiples of 16, the
    /// zero count (one block still runs) and one large count (the `0x7ff0` mask).
    #[test]
    fn pcm16_to_float_boundary() {
        run(a_pcm16_to_float, PCM16_TO_FLOAT, HEAVY, &|c, r, seed| {
            bytes(c, r, IN, 0x8100);
            let n = if seed % 20 == 5 {
                0x4013
            } else {
                pick(r, &[0, 1, 3, 4, 8, 15, 16, 17, 31, 32, 33, 48, 50, 64, 100])
            };
            let src = IN + 8 * (r.next_u32() % 4) + pick(r, &[0, 0, 0, 0, 2]);
            let dst = OUT + pick(r, &[0, 0, 0, 16, 4, 8]);
            args(c, &[n, src, dst]);
        });
    }

    /// Past the end (-1); a run that stays inside the sample (with and without the 16-bit
    /// flag); a run that reaches the end (converted part with or without the flag, then the
    /// clear). The real converter and `memset` run.
    #[test]
    fn dec_pcm16_decode_mem_boundary() {
        run(new_dec_pcm16_decode_mem, 0x003c_9a00, HEAVY, &|c, r, _| {
            bytes(c, r, IN, 0x2000);
            let pos = r.next_u32() % 150;
            word(c, OBJ + DP_SAMPLES, IN);
            word(c, OBJ + DP_POS, pos);
            word(c, OBJ + DP_TOTAL, r.next_u32() % 300);
            word(c, OBJ + DP_BITS16, pick(r, &[0, 1, 1]));
            let n = pick(r, &[0, 1, 3, 4, 5, 16, 17, 31, 33, 60, 100]);
            let junk = r.next_u32();
            let buf = OUT + pick(r, &[0, 0, 16, 4]);
            args(c, &[OBJ, n, junk, buf]);
        });
    }

    // --- Third list: PCM16, EA-XA memory and loop decoders, raw blocks, getters. ----------------

    with_v0!(new_dec_utk_get_pos_mem, a_dec_utk_get_pos_mem);
    with_v0!(new_dec_utk_get_pos_loop, a_dec_utk_get_pos_loop);
    with_v0!(new_dec_eaxa_get_pos_mem, a_dec_eaxa_get_pos_mem);
    with_v0!(new_dec_eaxa_get_pos_loop, a_dec_eaxa_get_pos_loop);
    with_v0!(new_dec_pcm16_decode_loop, a_dec_pcm16_decode_loop);
    with_v0!(new_dec_pcm16_decode_stream, a_dec_pcm16_decode_stream);
    with_v0!(new_dec_eaxa_decode_mem, a_dec_eaxa_decode_mem);
    with_v0!(new_dec_eaxa_init_mem, a_dec_eaxa_init_mem);
    with_v0!(new_dec_eaxa_decode_loop, a_dec_eaxa_decode_loop);

    /// The third gate (the capped `SND_EaxaDecode` of the looping decoder's test), its call
    /// counter and the scripted counts.
    const GATE3: u32 = GATE + 0x30;
    const MAGIC3: u32 = 0x5dec_0d03;
    const CALLS3: u32 = GATE + 0x34;
    const SCRIPT3: u32 = GATE + 0x100;

    /// `SND_EaxaDecode` for the looping decoder: answers the scripted counts in turn, never more
    /// than asked for (the real decoder never delivers more, and the loops end only because
    /// of it), never below zero.
    fn fake_eaxa_decode_capped(c: &mut Cpu) {
        if c.bus.read32(GATE3) != MAGIC3 {
            return fall_back(c);
        }
        let want = c.g[A2][0] as u32 as i32;
        fakes::fake_call(c, EAXA_DECODE);
        let n = c.bus.read32(CALLS3);
        c.bus.write32(CALLS3, n + 1);
        let k = c.bus.read32(SCRIPT3 + 4 * (n % 8)) as i32;
        c.g[V0][0] = sx(k.clamp(0, want.max(0)) as u32);
    }

    /// Position getters: the word at the offset the decoder keeps it at, through `v0`.
    fn pos_fixture(c: &mut Cpu, r: &mut Rng) {
        noise(c, r, OBJ, 0x20);
        args(c, &[OBJ]);
    }

    #[test]
    fn dec_utk_get_pos_mem_boundary() {
        run(new_dec_utk_get_pos_mem, 0x003c_9358, SEEDS, &|c, r, _| {
            pos_fixture(c, r)
        });
    }

    #[test]
    fn dec_utk_get_pos_loop_boundary() {
        run(new_dec_utk_get_pos_loop, 0x003c_9518, SEEDS, &|c, r, _| {
            pos_fixture(c, r)
        });
    }

    #[test]
    fn dec_eaxa_get_pos_mem_boundary() {
        run(new_dec_eaxa_get_pos_mem, 0x003c_9ff8, SEEDS, &|c, r, _| {
            pos_fixture(c, r)
        });
    }

    #[test]
    fn dec_eaxa_get_pos_loop_boundary() {
        run(new_dec_eaxa_get_pos_loop, 0x003c_a358, SEEDS, &|c, r, _| {
            pos_fixture(c, r)
        });
    }

    /// Straight-line initialisers: random object and configuration words (every field the
    /// body reads or writes gets a fresh value each seed).
    #[test]
    fn dec_pcm16_init_mem_boundary() {
        run(a_dec_pcm16_init_mem, 0x003c_9ac8, SEEDS, &|c, r, _| {
            noise(c, r, INIT_THIS, 0x20);
            noise(c, r, INIT_CFG, 0x20);
            args(c, &[INIT_THIS, INIT_CFG]);
        });
    }

    #[test]
    fn dec_pcm16_init_loop_boundary() {
        run(a_dec_pcm16_init_loop, 0x003c_9bc8, SEEDS, &|c, r, _| {
            noise(c, r, INIT_THIS, 0x20);
            noise(c, r, INIT_CFG, 0x20);
            args(c, &[INIT_THIS, INIT_CFG]);
        });
    }

    /// The real voice lookups (the library state is clear here) as for the other two stream
    /// initialisers; the 16-bit flag byte is random.
    #[test]
    fn dec_pcm16_init_stream_boundary() {
        run(a_dec_pcm16_init_stream, 0x003c_9d28, HEAVY, &|c, r, _| {
            stream_desc(c, r);
            word(c, INIT_CFG + 0x18, r.next_u32());
            args(c, &[INIT_THIS, INIT_CFG]);
        });
    }

    /// Runs that stay inside the loop, runs that reach its last frame and wrap (one or more
    /// times: short loops, long counts), with and without the 16-bit flag; `n` zero and
    /// negative (nothing). The real converter runs. Not reached: a position past the loop end
    /// (the old body would loop on a non-positive run).
    #[test]
    fn dec_pcm16_decode_loop_boundary() {
        run(new_dec_pcm16_decode_loop, 0x003c_9b10, HEAVY, &|c, r, _| {
            bytes(c, r, IN, 0x2000);
            let end = pick(r, &[0, 3, 10, 40, 150]);
            word(c, OBJ + DP_SAMPLES, IN);
            word(c, OBJ + DP_POS, r.next_u32() % (end + 1));
            word(c, OBJ + PL_START, r.next_u32() % (end + 1));
            word(c, OBJ + PL_END, end);
            word(c, OBJ + PL_BITS16, pick(r, &[0, 1, 1]));
            let n = pick(r, &[0, 1, 3, 5, 16, 17, 40, 100, 0xffff_ffff]);
            let junk = r.next_u32();
            let buf = OUT + pick(r, &[0, 0, 16, 4]);
            args(c, &[OBJ, n, junk, buf]);
        });
    }

    /// The pop, release and conversion calls: the pop and release are faked (the pop answers
    /// scripted blocks and frame counts, a null block ends the stream), `SND_Pcm16ToFloat` and
    /// `memset` run for real. Reached: nothing handed out or something (release); a fresh object
    /// (frame count -1, so the first call pops); the rest of the current block; blocks popped
    /// until `n` is served or the stream ends (cleared remainder only when something was handed
    /// out since the last release); the 16-bit flag on and off; `n` zero and negative.
    #[test]
    fn dec_pcm16_decode_stream_boundary() {
        install_stream();
        run(
            new_dec_pcm16_decode_stream,
            0x003c_9c08,
            HEAVY,
            &|c, r, _| {
                bytes(c, r, IN, 0x2000);
                word(c, GATE2, MAGIC2);
                for i in 0..4 {
                    let block = if r.next_u32() % 3 == 0 {
                        0
                    } else {
                        IN + 0x100 * (i + 1)
                    };
                    word(c, SCRIPT_POP + 8 * i, block);
                    word(c, SCRIPT_POP + 8 * i + 4, pick(r, &[5, 28, 100]));
                }
                let total = pick(r, &[0, 5, 28, 100, 0xffff_ffff]);
                let current = if total == 0xffff_ffff {
                    0
                } else {
                    r.next_u32() % (total + 1)
                };
                word(c, OBJ2 + PS_SAMPLE, IN + 0x40);
                word(c, OBJ2 + PS_TOTAL, total);
                word(c, OBJ2 + PS_CURRENT, current);
                word(c, OBJ2 + PS_STREAM, r.next_u32() | 0x10);
                word(c, OBJ2 + PS_HANDED, pick(r, &[0, 0, 17]));
                c.bus.write8(OBJ2 + PS_BITS16, pick(r, &[0, 1, 1]) as u8);
                c.bus.write8(OBJ2 + PS_CHANNEL, r.next_u32() as u8);
                let n = pick(r, &[0, 1, 5, 40, 100, 0xffff_ffff]);
                let junk = r.next_u32();
                args(c, &[OBJ2, n, junk, OUT]);
            },
        );
    }

    /// Past the end (-1); a decode that fills the request (the scripted count equals or exceeds
    /// it) and one that falls short (the remainder cleared by the real `memset`); `n` zero and
    /// negative. `SND_EaxaDecode` is faked.
    #[test]
    fn dec_eaxa_decode_mem_boundary() {
        run(new_dec_eaxa_decode_mem, 0x003c_9f58, SEEDS, &|c, r, _| {
            word(c, GATE, MAGIC);
            let n = pick(r, &[0, 1, 5, 40, 100, 0xffff_ffff]);
            for i in 0..8 {
                let k = pick(r, &[0, 0, 1, 7, n, n.wrapping_add(3)]);
                word(c, SCRIPT + 4 * i, k);
            }
            let total = pick(r, &[0, 10, 100]);
            word(c, OBJ + EM_DECODER, ST);
            word(c, OBJ + EM_TOTAL, total);
            word(c, OBJ + EM_POS, r.next_u32() % 130);
            word(c, OBJ + EM_SAMPLES, IN);
            let junk = r.next_u32();
            let buf = OUT + pick(r, &[0, 0, 16, 4]);
            args(c, &[OBJ, n, junk, buf]);
        });
    }

    /// No decoder (nothing called) and a decoder (`SND_EaxaFree`, then the faked deallocator).
    #[test]
    fn dec_eaxa_free_mem_boundary() {
        run(a_dec_eaxa_free_mem, 0x003c_a000, SEEDS, &|c, r, seed| {
            free_fixture(c, r, seed, EM_DECODER)
        });
    }

    /// The real allocator hook answering a block the real reset and input functions work on; a
    /// zero and a non-zero frame count.
    #[test]
    fn dec_eaxa_init_mem_boundary() {
        run(new_dec_eaxa_init_mem, 0x003c_a028, HEAVY, &|c, r, _| {
            bytes(c, r, INIT_IN, 0x400);
            word(c, CODA_NEW, NOWHERE);
            word(c, INIT_CFG, INIT_IN);
            word(c, INIT_CFG + 0xc, pick(r, &[0, 1, 5, 100]));
            noise(c, r, INIT_THIS, 0x20);
            args(c, &[INIT_THIS, INIT_CFG]);
        });
    }

    /// Both codec generations (the version is `seed % 5`). `SND_EaxaDecode` is faked (capped at
    /// the request, so the loops end); the input, history and reset calls run for real on a
    /// random decoder state. Version below 3: the first feed (done already or not), a decode
    /// that serves the request, a short decode (the refeed from the sustain start's block) with
    /// the start of the loop met already (history restored, the lead-in decoded into scratch)
    /// or not (history saved, decoding on), `n` zero. Version 3 and up: a decode that serves
    /// the request, a short one (refeed of the loop), `n` zero and negative. Not reached: a
    /// negative `n` below version 3 (the old body, and so the typed one, never ends) and a
    /// negative sustain start.
    #[test]
    fn dec_eaxa_decode_loop_boundary() {
        install();
        hook(EAXA_DECODE, fake_eaxa_decode_capped);
        run(
            new_dec_eaxa_decode_loop,
            EAXA_LOOP_DECODE,
            HEAVY,
            &|c, r, seed| {
                bytes(c, r, IN, 0x2000);
                noise(c, r, ST, 0x40);
                word(c, ST + eaxa::REMAINING, pick(r, &[0, 0, 5]));
                word(c, GATE3, MAGIC3);
                let version = seed % 5;
                let n = if version < 3 {
                    pick(r, &[0, 1, 5, 40, 100])
                } else {
                    pick(r, &[0, 1, 5, 40, 100, 0xffff_ffff])
                };
                let cap = n.max(1);
                for i in 0..8 {
                    let k = if i % 2 == 0 {
                        pick(r, &[1, 1, 2, 3, 7, 28, 50, cap])
                    } else {
                        pick(r, &[0, 0, 1, 3, 7, 28, 50, cap])
                    };
                    word(c, SCRIPT3 + 4 * i, k);
                }
                word(c, OBJ + DU_DECODER, ST);
                word(c, OBJ + DU_POS, r.next_u32() % 50);
                let start = pick(r, &[0, 3, 28, 40]);
                word(c, OBJ + DU_LOOP_START, start);
                word(c, OBJ + DU_LOOP_END, start + r.next_u32() % 100);
                word(c, OBJ + DU_DATA, IN + 0x400);
                word(c, OBJ + DX_VERSION_LOOP, version);
                word(c, OBJ + XL_SAMPLE, IN);
                word(c, OBJ + XL_START_MET, pick(r, &[0, 1]));
                word(c, OBJ + XL_FED, pick(r, &[0, 1]));
                let sustain = pick(r, &[0, 5, 28, 30, 56, 100]);
                word(c, OBJ + XL_SUSTAIN_START, sustain);
                word(c, OBJ + XL_SUSTAIN_END, sustain + r.next_u32() % 100);
                word(c, OBJ + XL_HIST1, r.next_u32());
                word(c, OBJ + XL_HIST2, r.next_u32());
                let junk = r.next_u32();
                args(c, &[OBJ, n, junk, OUT]);
            },
        );
    }

    /// A raw block (header 0xee: the history and the 28 samples converted, the input and output
    /// moved) and other headers (nothing touched); the halfwords are random, so both signs and
    /// every byte pair occur.
    #[test]
    fn eaxa_decode_raw_block_boundary() {
        run(
            a_eaxa_decode_raw_block,
            EAXA_DECODE_RAW,
            SEEDS,
            &|c, r, _| {
                bytes(c, r, IN, 0x100);
                let header = if r.next_u32() % 3 == 0 {
                    r.next_u32() as u8
                } else {
                    0xee
                };
                c.bus.write8(IN, header);
                noise(c, r, ST, 8);
                word(c, ST + eaxa::ST_INPUT, IN);
                word(c, ST + eaxa::ST_OUTPUT, OUT + pick(r, &[0, 4, 16]));
                args(c, &[ST]);
            },
        );
    }
}
