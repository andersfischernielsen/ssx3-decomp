//! The SND library's core API, native (`docs/plans/single-loop.md`, cluster n5, list
//! `list-n5-snd-1`): the driver tick and its channel stepping, the voice release scan, the
//! per-channel pitch / volume / pan application, the SPU reverb and memory setup, the callback
//! tables, the small allocator and random generator, and the 32/64-bit helpers.
//!
//! Every function is a typed Rust function over guest memory; the `a_*` functions are the thin
//! register adapters of [`TYPED`]. The driver state stays in guest RAM where the register-level
//! sound code still reads it: the state block at `0x50a8e8` ([`STATE`]), the second block at
//! `0x50ad00` ([`SYNC`]: its voice parameter table pointer, the SPU window words, the per-voice
//! gain table), and the channel table (`0x8c` bytes per channel), all through named offsets.
//! The settings at the start of the state block (the options record and the saved settings) are
//! typed state ([`crate::snd_state`]), adopted by the first `SND_GetConfig` or by `SND_Init`.
//!
//! Calls into code that is still register-level stay `gcall`s by address (the per-channel
//! helpers, `SND_ChannelRelease`, the pan lookups, `SND_EeVoiceSet*`, `__muldi3`, the tick
//! callbacks, and the functions of this unit that call each other), so the call logs match the
//! old bodies'. Buffers a register-level callee fills (the cursor of `SND_NextHandleChannel`, the
//! pan gain pair) are lent below `sp` (`scratch::lend`) for the duration of the call.
//!
//! Audio arithmetic: floats go through [`FpuF32`] (PS2 rounding) wherever the result reaches
//! guest memory, integers exactly as the old bodies did (including the signed/unsigned byte
//! loads: `lb` for the callback index and the segment counts, `lbu` elsewhere).
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames and
//! register garbage (the scratch values the old bodies left in `v0`, `a1`.. and `f0`..). The
//! values the old bodies left in argument registers for their callees are not passed on either
//! (`gcall` zeroes them; the boundary oracle ignores trailing zero arguments).

use crate::abi::{ret, set_ret};
use crate::call::{Unwound, gcall};
use crate::guest::Addr;
use crate::ps2f::{FpuF32, Vec4, vu0_scratch};
use crate::snd_state::{
    output_channels, output_lfe, output_rate, route_main_fx_to_iop, spdif_mode,
};
use crate::waits::{At, pass_scanline};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::{SifRpc, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// The native EE mixer, DSP node graph and decoders (`docs/porting/sound-native.md`): one
// [`mixer::Mixer`] in `c.state`, a node arena ([`graph::Graph`]) with an enum of node kinds
// instead of guest function pointers, and owned buffers instead of driver heap blocks.
pub mod banks;
pub mod channels;
pub mod driver;
pub mod eaxa;
pub mod filters;
pub mod graph;
pub mod mixer;
pub mod pcm16;
pub mod play;
pub mod state;
pub mod stream;
pub mod stretch;
pub mod utk;
pub mod voice_out;

// The channel layer's functions moved into responsibility modules; their old paths stay.
pub use banks::*;
pub use driver::*;
pub use play::*;
pub use voice_out::*;

/// A sample buffer of the chain (floats as the PS2 FPU holds them).
pub type Buf = [FpuF32];

/// The C++ `UNPACKINITPARAMS` block `SND_EeVoiceStart` hands a decoder's start function, by
/// offset (the meaning of each word depends on the format; see the decoders).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DecoderParams {
    pub w00: u32,
    pub w04: u32,
    pub w08: u32,
    pub w0c: u32,
    pub w10: u32,
    pub w14: u32,
    /// +0x18: 1 (16-bit output).
    pub out16: u32,
    /// +0x1c: the mixer voice.
    pub voice: u32,
    /// +0x20: the resampler mode byte.
    pub resample_mode: u32,
    /// +0x24: the platform version (and the order byte of every node).
    pub version: u32,
}

/// Which of a format's three decoders: a one-shot sample, a looped sample or a stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    Mem,
    Loop,
    Stream,
}

/// A voice's decoder, the first node of its chain.
pub enum Decoder {
    Utk(Box<utk::UtkVoice>),
    Eaxa(Box<eaxa::EaxaVoice>),
    Pcm16(pcm16::Pcm16Voice),
}

// --- Guest functions still called by address. ------------------------------------------------

// --- Guest data. -------------------------------------------------------------------------------

/// The driver state block (`SNDGLOBALSTATE`, `0x510000 - 0x5718`).
#[cfg(test)]
const STATE: u32 = 0x0050_a8e8;
/// The second block (`SNDDRV_state`, `0x510000 - 0x5300`).
const SYNC: u32 = 0x0050_ad00;

// State block fields.
#[cfg(test)]
const ST_EE_RATE: u32 = 0x2a;
#[cfg(test)]
const ST_SPEAKERS: u32 = 0x47;
#[cfg(test)]
const ST_AUX_SENDS: u32 = 0x48;

// Second block fields.
const SY_SPU_START: u32 = 0x1a9a;
const SY_SPU_END: u32 = 0x1a9c;

// Channel fields (`CHANPUB`, 0x8c bytes).

// --- Helpers. ----------------------------------------------------------------------------------

fn rd8(c: &mut Cpu, a: u32) -> u32 {
    c.lbu(a) as u32
}

fn rd16(c: &mut Cpu, a: u32) -> u32 {
    c.lhu(a) as u32
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr8(c: &mut Cpu, a: u32, v: u32) {
    c.sb(a, v as u64);
}

fn wr16(c: &mut Cpu, a: u32, v: u32) {
    c.sh(a, v as u64);
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// `div` on 32-bit values as the hardware answers (a zero divisor gives `n < 0 ? 1 : -1`).
fn div_i32(n: i32, d: i32) -> i32 {
    if d == 0 {
        if n < 0 { 1 } else { -1 }
    } else if n == i32::MIN && d == -1 {
        i32::MIN
    } else {
        n / d
    }
}

// --- Callback tables. --------------------------------------------------------------------------

// --- Sound heap. -------------------------------------------------------------------------------

// --- Random numbers. ---------------------------------------------------------------------------

// --- Voice ranges. -----------------------------------------------------------------------------

/// `void SND_TickStub(void)` (0x3c2438): the audio system's per-frame tick when no sequencer
/// is installed; nothing to do.
pub fn tick_stub() {}

// --- Pitch. ------------------------------------------------------------------------------------

// --- Volume. -----------------------------------------------------------------------------------

// --- Pan. --------------------------------------------------------------------------------------

// --- SPU reverb and memory. --------------------------------------------------------------------

/// `int SNDI_SpuMemSetBase(int base, int end)` (0x3c4e50): set the SPU memory window (in 64
/// byte units, rounded up): `-1` means the default (units 321 and 0x8000); a start below 321 or
/// an end above 0x8000 units answers -8 (the start is already stored then). Returns 0.
pub fn spu_mem_set_base(c: &mut Cpu, base: i32, end: i32) -> i32 {
    let start = if base == -1 {
        0x141
    } else {
        let units = base.wrapping_add(0x3f) >> 6;
        if units < 321 {
            return -8;
        }
        units
    };
    wr16(c, SYNC + SY_SPU_START, start as u32);
    if end == -1 {
        wr16(c, SYNC + SY_SPU_END, 0x8000);
    } else {
        let units = end.wrapping_add(0x3f) >> 6;
        if 0x8000 < units {
            return -8;
        }
        wr16(c, SYNC + SY_SPU_END, units as u32);
    }
    0
}

// --- The driver tick. --------------------------------------------------------------------------

// --- Voice release. ----------------------------------------------------------------------------

// --- Integer helpers. --------------------------------------------------------------------------

/// One partial product of [`umul32x32`]: `__muldi3(x, y)`, its whole 64-bit `v0`.
fn muldi3(c: &mut Cpu, x: u32, y: u32) -> R<u64> {
    crate::int64_multiply::call_muldi3(c, x, y)?;
    Ok(c.g[V0][0])
}

/// `u64 SND_UMul32x32(u32 a, u32 b)` (0x3c6380): the full 64-bit product of two 32-bit values
/// from four 16x16 partial products (each through `__muldi3`): `lo = al*bl`, `m1 = al*bh`,
/// `m2 = ah*bl`, `hi = ah*bh`; the low word `lo + (m1 << 16) + (m2 << 16)`, the high word
/// `hi + (m1 >> 16) + (m2 >> 16)` plus the carry out of the middle 16 bits. The partial
/// products are taken from `v0` whole (the callee's 64-bit answer), as the old body did.
pub fn umul32x32(c: &mut Cpu, a: u32, b: u32) -> R<u64> {
    let (al, ah) = (a & 0xffff, a >> 16);
    let (bl, bh) = (b & 0xffff, b >> 16);
    let lo = muldi3(c, al, bl)?;
    let m1 = muldi3(c, al, bh)?;
    let m2 = muldi3(c, ah, bl)?;
    let hi = muldi3(c, ah, bh)?;
    let carry = (lo >> 16)
        .wrapping_add(m1 & 0xffff)
        .wrapping_add(m2 & 0xffff)
        >> 16;
    let high = (m1 >> 16)
        .wrapping_add(m2 >> 16)
        .wrapping_add(hi)
        .wrapping_add(carry);
    let low = lo.wrapping_add(m1 << 16).wrapping_add(m2 << 16);
    Ok(((high as u32 as u64) << 32) | (low as u32 as u64))
}

/// `u32 SND_UDiv64by32(u64 x, u32 d)` (0x3c64a8): the quotient of `x / d` by 32 steps of shift
/// and subtract (the running remainder is a 32-bit register, as in the original: it wraps for
/// a divisor above 2^31).
pub fn udiv64by32(x: u64, d: u32) -> u32 {
    let mut lo = x as u32;
    let mut hi = (x >> 32) as u32;
    let mut quotient = 0u32;
    for _ in 0..32 {
        hi = (hi << 1).wrapping_add(lo >> 31);
        quotient <<= 1;
        lo <<= 1;
        if hi >= d {
            hi = hi.wrapping_sub(d);
            quotient = quotient.wrapping_add(1);
        }
    }
    quotient
}

// --- VU0 flags. --------------------------------------------------------------------------------

/// `void SND_RestoreVu0Flags(int status)` (0x3c07a8): rebuilt the VU0 MAC / status flags the
/// sound mixer saved, by a `vmul` of two vectors built from `status` (VF1 and VF2 kept across
/// it). The flags were its only effect, and nothing reads them: its only caller is
/// `SND_RestoreVu0Context`, which nothing in the game calls (the mixer no longer saves the VU0
/// context, `snd_ee::ee_thread_pass`). Kept as a no-op for its override slot: it writes no
/// register and no memory.
pub fn restore_vu0_flags(_c: &mut Cpu, _status: u32) {}

// --- List `list-n5-snd-2`: more of the core API. -----------------------------------------------

const PARSE_PT_HEADER: u32 = 0x003b_bda0;

/// Tag stream fields (`SND_ParseNextTag`): the read pointer, the tag, its value (payloads up to
/// 4 bytes), the payload pointer and length.
const TG_P: u32 = 0x0;
const TG_TAG: u32 = 0x4;
const TG_VALUE: u32 = 0x8;
const TG_PAYLOAD: u32 = 0xc;
const TG_LEN: u32 = 0x10;

/// Stream header (`hdr`), patch parameters (`out`) and extra info (`extra`) fields.
const HDR_RATE: u32 = 0x0;
const HDR_CHANNELS: u32 = 0x2;
const HDR_CODEC: u32 = 0x3;
const OUT_FLAGS: u32 = 0x8;
const OUT_CHAN_OFF: u32 = 0xc;
const OUT_MARKER_DATA: u32 = 0x48;
const OUT_MARKER_SIZE: u32 = 0x58;
const EX_OFFS: u32 = 0x4;

/// A halt: the machine stops with a message; the caller returns at once.
fn halt(c: &mut Cpu, what: &str) -> Unwound {
    let pc = c.pc;
    (c.hooks.fatal)(c, pc, what);
    Unwound
}

// --- VU0 context. ------------------------------------------------------------------------------

/// `void SND_RestoreVu0Context(Vu0Context* ctx)` (0x3c08f8): the inverse of
/// `SND_SaveVu0Context`: ACC from the saved slot (`+0x1f0`, through `ACC = vf1 + vf0.x`), vf1 to
/// vf6, the MAC / status flags (`+0x200`, rebuilt by `SND_RestoreVu0Flags`), vf7 to vf31 and the
/// control register vi16 (`+0x204`).
///
/// A context saver: it writes the register file itself. ACC is the saved slot plus vf0.x, one
/// ADD per lane (the old `vadda` read the slot through vf1, which the load of `+0` then
/// overwrites); vf1 to vf6 hold their saved values at the `SND_RestoreVu0Flags` call, vf7 to
/// vf31 after it, vi16 is the saved status word. The MAC and status flags (the `vadda`'s, and
/// the ones `SND_RestoreVu0Flags` rebuilt) are not reproduced: nothing in the game calls this
/// function any more.
pub fn restore_vu0_context(c: &mut Cpu, ctx: u32) -> R<()> {
    let slot = |vf: u32| Addr(ctx.wrapping_add((vf - 1) * 0x10));
    let saved = Addr(ctx.wrapping_add(0x1f0)).read_vec4(c);
    let bc = vu0_scratch::vf(c, 0).x;
    let acc = Vec4 {
        x: saved.x + bc,
        y: saved.y + bc,
        z: saved.z + bc,
        w: saved.w + bc,
    };
    vu0_scratch::set_acc(c, 0b1111, acc);
    for vf in 1..=6u32 {
        let v = slot(vf).read_vec4(c);
        vu0_scratch::set_vf(c, vf as usize, 0b1111, v);
    }
    let flags = rd32(c, ctx.wrapping_add(0x200));
    call_restore_vu0_flags(c, flags)?;
    for vf in 7..=14u32 {
        let v = slot(vf).read_vec4(c);
        vu0_scratch::set_vf(c, vf as usize, 0b1111, v);
    }
    let status = rd32(c, ctx.wrapping_add(0x204));
    vu0_scratch::set_vi(c, 16, status);
    for vf in 15..=31u32 {
        let v = slot(vf).read_vec4(c);
        vu0_scratch::set_vf(c, vf as usize, 0b1111, v);
    }
    Ok(())
}

// --- Tag streams. ------------------------------------------------------------------------------

/// `u32 SND_ReadBigEndian(const u8* p, int n)` (0x3c72f8): an `n`-byte big-endian integer; 1, 2
/// and 3 byte fields are sign-extended, wider ones taken as they are (shifted out past 4). A
/// negative length ran (almost) forever: it halts.
pub fn read_big_endian(c: &mut Cpu, p: u32, n: i32) -> R<u32> {
    if n < 0 {
        return Err(halt(c, "SND_ReadBigEndian: negative length"));
    }
    let mut acc = 0u32;
    for k in 0..n as u32 {
        acc = (acc << 8).wrapping_add(rd8(c, p.wrapping_add(k)));
    }
    Ok(match n {
        1 if acc >= 0x80 => acc.wrapping_sub(0x100),
        2 if acc > 0x7fff => acc.wrapping_add(0xffff_0000),
        3 if acc > 0x7f_ffff => acc.wrapping_add(0xff00_0000),
        _ => acc,
    })
}

/// `int SND_ParseNextTag(TagStream* s)` (0x3c7388): skip 0xfc padding, read the next tag byte
/// (stored at `+4`); 0xff ends the stream (0); 0xfd and 0xfe are bare markers; otherwise the
/// length byte (0xff: a 4-byte big-endian length follows), the payload pointer and length are
/// noted, payloads of up to 4 bytes are decoded as a big-endian value, and the read pointer
/// moves past the payload. Returns 1.
pub fn parse_next_tag(c: &mut Cpu, s: u32) -> R<u32> {
    let mut p = rd32(c, s + TG_P);
    if rd8(c, p) == 0xfc {
        loop {
            p = p.wrapping_add(1);
            wr32(c, s + TG_P, p);
            if rd8(c, p) != 0xfc {
                break;
            }
        }
    }
    let p = rd32(c, s + TG_P);
    let tag = rd8(c, p);
    wr32(c, s + TG_TAG, tag);
    if tag == 0xff {
        return Ok(0);
    }
    wr32(c, s + TG_P, p.wrapping_add(1));
    if tag == 0xfd || tag == 0xfe {
        return Ok(1);
    }
    let len = rd8(c, p.wrapping_add(1));
    wr32(c, s + TG_LEN, len);
    if len == 0xff {
        let long = call_read_big_endian(c, p.wrapping_add(2), 4)?;
        let at = rd32(c, s + TG_P);
        wr32(c, s + TG_LEN, long);
        wr32(c, s + TG_P, at.wrapping_add(4));
    }
    let at = rd32(c, s + TG_P);
    let len = rd32(c, s + TG_LEN);
    let payload = at.wrapping_add(1);
    wr32(c, s + TG_P, payload);
    wr32(c, s + TG_PAYLOAD, payload);
    if len < 5 {
        let value = call_read_big_endian(c, payload, len)?;
        wr32(c, s + TG_VALUE, value);
    }
    let at = rd32(c, s + TG_P);
    let len = rd32(c, s + TG_LEN);
    wr32(c, s + TG_P, at.wrapping_add(len));
    Ok(1)
}

/// `void SND_ParseStreamHeader(int base, const u8* src, StreamHdr* hdr, PatchParams* out,
/// StreamExtra* extra, u8* isGstr)` (0x3bb820): parse an EA stream header (a tag list after a
/// 4-byte magic) into the header, the patch parameters and the extra info. A "GSTR" header goes
/// to `SND_ParsePtHeader` and sets `*isGstr`. After the tags every channel gets its output
/// offset from the layout table, and its data offset made absolute (`base +`) or relative to the
/// reference offset, by the output flags. The tag record and the six per-channel base values
/// are lent guest memory (`SND_ParseNextTag` fills the record).
pub fn parse_stream_header(
    c: &mut Cpu,
    base: u32,
    src: u32,
    hdr: u32,
    out: u32,
    extra: u32,
    is_gstr: u32,
) -> R<()> {
    lend(c, 0x40, |c, rec| {
        let vals = rec + 0x20;
        ssx3_game_libc::mem::call_memset(c, vals, 0, 0x18)?;
        ssx3_game_libc::mem::call_memset(c, hdr, 0, 4)?;
        ssx3_game_libc::mem::call_memset(c, out, 0, 0x68)?;
        ssx3_game_libc::mem::call_memset(c, extra, 0, 0x1c)?;
        // "PT" is a stream header, "GSTR" a PT header.
        let b: [u32; 4] = [
            rd8(c, src),
            rd8(c, src + 1),
            rd8(c, src + 2),
            rd8(c, src + 3),
        ];
        let pt = b[0] == b'P' as u32 && b[1] == b'T' as u32;
        let gstr = !pt && b == [b'G' as u32, b'S' as u32, b'T' as u32, b'R' as u32];
        if gstr {
            c.g[T0][0] = sx(extra);
            gcall(c, PARSE_PT_HEADER, [0, src, hdr, out])?;
            if is_gstr != 0 {
                wr8(c, is_gstr, 1);
            }
            return Ok(());
        }
        if is_gstr != 0 {
            wr8(c, is_gstr, 0);
        }
        call_init_patch_params(c, out)?;
        // Defaults: 22050 Hz, mono, codec 5; the tag reader starts after the magic.
        wr16(c, hdr + HDR_RATE, 0x5622);
        wr8(c, hdr + HDR_CHANNELS, 1);
        wr8(c, hdr + HDR_CODEC, 5);
        wr32(c, rec + TG_P, src.wrapping_add(4));
        wr32(c, extra, 0);
        let mut markers = 0u32;
        let mut flags = 8u32;
        let mut reference = 0u32;
        while call_parse_next_tag(c, rec)? != 0 {
            let id = rd32(c, rec + TG_TAG);
            let value = rec + TG_VALUE;
            let byte = |c: &mut Cpu, to: u32| {
                let v = rd8(c, value);
                wr8(c, to, v);
            };
            let word = |c: &mut Cpu, to: u32| {
                let v = rd32(c, value);
                wr32(c, to, v);
            };
            match id {
                0xa0 => byte(c, hdr + HDR_CODEC),
                0x9c..=0x9f => word(c, vals + 4 * (id - 0x9c)),
                0xa6 => word(c, vals + 0x10),
                0xa7 => word(c, vals + 0x14),
                0x98 | 0x99 | 0x9a | 0x9b | 0xa4 | 0xa5 => {
                    let (data, size) = match id {
                        0x98 => (0x18, 0x30),
                        0x99 => (0x1c, 0x34),
                        0x9a => (0x20, 0x38),
                        0x9b => (0x24, 0x3c),
                        0xa4 => (0x28, 0x40),
                        _ => (0x2c, 0x44),
                    };
                    let len = rd32(c, rec + TG_LEN);
                    let mem = crate::snd_memory::call_mem_alloc(c, len)?;
                    let payload = rd32(c, rec + TG_PAYLOAD);
                    let len = rd32(c, rec + TG_LEN);
                    wr32(c, out + data, mem);
                    crate::snd_memory::call_mem_copy(c, mem, payload, len)?;
                    let len = rd32(c, rec + TG_LEN);
                    wr32(c, out + size, len);
                }
                0x80 => byte(c, out + 7),
                0x82 => byte(c, hdr + HDR_CHANNELS),
                0x84 => {
                    let v = rd16(c, value);
                    wr16(c, hdr + HDR_RATE, v);
                }
                0x85 => word(c, extra),
                0x8a => reference = rd32(c, rec + TG_PAYLOAD),
                0x13 => byte(c, out + 5),
                0x0a => byte(c, out + 6),
                0x06 => byte(c, out + 2),
                0x8c => flags = rd32(c, value),
                0x88 => word(c, extra + EX_OFFS),
                0x89 => word(c, extra + EX_OFFS + 0x4),
                0x94 => word(c, extra + EX_OFFS + 0x8),
                0x95 => word(c, extra + EX_OFFS + 0xc),
                0xa2 => word(c, extra + EX_OFFS + 0x10),
                0xa3 => word(c, extra + EX_OFFS + 0x14),
                0x14 => {
                    let data = rd32(c, rec + TG_PAYLOAD);
                    let entry = out.wrapping_add(markers << 2);
                    let size = rd32(c, rec + TG_LEN);
                    wr32(c, entry + OUT_MARKER_DATA, data);
                    wr32(c, entry + OUT_MARKER_SIZE, size);
                    markers = markers.wrapping_add(1);
                }
                _ => {}
            }
        }
        wr16(c, out + OUT_FLAGS, flags);
        let mut ch = rd8(c, hdr + HDR_CHANNELS) as i32 - 1;
        while ch >= 0 {
            let n = ch as u32;
            let val_at = vals + 4 * n;
            if output_channels(c) == 2 && rd8(c, hdr + HDR_CHANNELS) == 2 {
                wr32(c, val_at, 0);
            }
            // out->chanOff[ch] = table[channels - 1][ch] + (u16)vals[ch]
            let channels = rd8(c, hdr + HDR_CHANNELS);
            let own = rd16(c, val_at);
            // The azimuth table of the driver state, row `channels - 1`.
            let flat = channels.wrapping_sub(1).wrapping_mul(6).wrapping_add(n) as usize;
            let table = u32::from(
                *crate::snd::state::snd(c)
                    .driver
                    .azimuths
                    .as_flattened()
                    .get(flat)
                    .expect("SND_ParseStreamHeader: a channel past the azimuth table"),
            );
            wr16(c, out + OUT_CHAN_OFF + 2 * n, table.wrapping_add(own));
            let flags = rd16(c, out + OUT_FLAGS);
            let slot = extra + EX_OFFS + 4 * n;
            // Absolute offsets (flags & 0x14, or no flags): offs[ch] += base.
            if flags & 0x14 != 0 || flags == 0 {
                let v = base.wrapping_add(rd32(c, slot));
                wr32(c, slot, v);
            }
            // Relative to the reference (flags & 0x308, a reference set).
            if flags & 0x308 != 0 && reference != 0 {
                if n != 0 {
                    let own = rd32(c, slot);
                    let first = rd32(c, extra + EX_OFFS);
                    let at = rd32(c, reference);
                    wr32(c, slot, at.wrapping_add(own.wrapping_sub(first)));
                } else {
                    let at = rd32(c, reference);
                    wr32(c, extra + EX_OFFS, at);
                }
            }
            ch -= 1;
        }
        Ok(())
    })
}

// --- Callback lists. ---------------------------------------------------------------------------

// --- Small queries. ----------------------------------------------------------------------------

// --- Play, fades, sends. -----------------------------------------------------------------------

// --- Voices. -----------------------------------------------------------------------------------

// --- Register adapters. ------------------------------------------------------------------------

/// Leave with `r` as the result, returning to `ra`; nothing when a callee unwound.
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// As [`done`] for a function with no result.
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_tick_stub(c: &mut Cpu) {
    tick_stub();
    ret(c);
}

fn a_spu_mem_set_base(c: &mut Cpu) {
    adapt(c, e_spu_mem_set_base)
}

fn e_spu_mem_set_base(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(
        spu_mem_set_base(c, a.w(0) as i32, a.w(1) as i32) as u32
    ))
}

fn a_umul32x32(c: &mut Cpu) {
    adapt(c, e_umul32x32)
}

fn e_umul32x32(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(umul32x32(c, a.w(0), a.w(1))?))
}

fn a_udiv64by32(c: &mut Cpu) {
    adapt(c, e_udiv64by32)
}

fn e_udiv64by32(c: &mut Cpu, a: &Args) -> Done {
    let v = udiv64by32(a.d(0), a.w(1));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_restore_vu0_flags(c: &mut Cpu) {
    adapt(c, e_restore_vu0_flags)
}

fn e_restore_vu0_flags(c: &mut Cpu, a: &Args) -> Done {
    restore_vu0_flags(c, a.w(0));
    Ok(Out::VOID)
}

fn a_restore_vu0_context(c: &mut Cpu) {
    adapt(c, e_restore_vu0_context)
}

fn e_restore_vu0_context(c: &mut Cpu, a: &Args) -> Done {
    restore_vu0_context(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_read_big_endian(c: &mut Cpu) {
    adapt(c, e_read_big_endian)
}

fn e_read_big_endian(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(read_big_endian(c, a.w(0), a.w(1) as i32)?))
}

fn a_parse_next_tag(c: &mut Cpu) {
    adapt(c, e_parse_next_tag)
}

fn e_parse_next_tag(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(parse_next_tag(c, a.w(0))?))
}

fn a_parse_stream_header(c: &mut Cpu) {
    adapt(c, e_parse_stream_header)
}

fn e_parse_stream_header(c: &mut Cpu, a: &Args) -> Done {
    parse_stream_header(c, a.w(0), a.w(1), a.w(2), a.w(3), a.w(4), a.w(5))?;
    Ok(Out::VOID)
}

// --- List n5-snd-3: voice allocation, patch playing, configuration, bank upload. --------------

/// Callees, fields and data of the functions below (list `n5-snd-3`).
mod k {
    // Callees still register-level (or typed in this unit and called by address).

    // Guest data.

    /// The rounds of a bounded wait (about a second of scanlines).
    pub const WAIT_ROUNDS: u32 = 0x4000;

    // State block (`SNDGLOBALSTATE`) fields not named at the top of the file.

    // Channel record (`CHANPUB`) fields not named at the top of the file.

    // Patch header (`SNDIPATCHHEADER`) fields.

    // Play options (`SNDPLAYOPTS`).

    // Bank header and entry.
}

/// The bytes of the options record (`SndOptions`).
pub const CONFIG_SIZE: usize = 0xd4;

/// One round of a bounded wait for something the machine finishes over time (an IOP upload): a
/// scanline passes and what is due is delivered; `false` after about a second (the wait halts).
fn wait_round(c: &mut Cpu, round: &mut u32, what: &str) -> bool {
    *round += 1;
    if *round > k::WAIT_ROUNDS {
        halt(c, what);
        return false;
    }
    pass_scanline(c, At::Here);
    true
}

// Register adapters of list n5-snd-3.

// --- List n5-snd-4: banks, pan tables, configuration, the IOP command buffer, the SIF DMA queue. --

/// Callees, fields and data of the functions below (list `n5-snd-4`).
mod k4 {
    // Callees still register-level (or typed in this unit and called by address).
    pub const SIF_DMA_UPLOAD: u32 = 0x003c_4788;
    /// libkernel / libsif stubs: `FlushCache`, `iFlushCache`, `sceSifDmaStat`, `isceSifDmaStat`,
    /// `sceSifSetDma`, `isceSifSetDma`.
    pub const FLUSH_CACHE: u32 = 0x0042_4020;
    pub const I_FLUSH_CACHE: u32 = 0x0042_4050;
    pub const SIF_DMA_STAT: u32 = 0x0042_4140;
    pub const I_SIF_DMA_STAT: u32 = 0x0042_4150;
    pub const SIF_SET_DMA: u32 = 0x0042_4160;
    pub const I_SIF_SET_DMA: u32 = 0x0042_4170;

    // Guest data.
    /// The last SIF DMA id `SND_SifSetDma` started.
    pub const SIF_LAST_ID: u32 = 0x0044_e178;
    /// The IOP command buffer (cached address) and its uncached mirror.
    pub const CMD_BUFFER: u32 = 0x0051_2b80;
    pub const CMD_BUFFER_UNCACHED: u32 = 0x2051_2b80;
    pub const CMD_BUFFER_LEN: u32 = 0x2c00;

    // State block (`SNDGLOBALSTATE`) fields.
    #[cfg(test)]
    pub const S_ROUTE_FX: u32 = 0x42;
    #[cfg(test)]
    pub const S_SPDIF_MODE: u32 = 0x49;

    // Second block fields (`SNDDRV_state`).
    pub const Y_CB0: u32 = 0xcb0;
    pub const Y_CB4: u32 = 0xcb4;
    pub const Y_CB8: u32 = 0xcb8;
    pub const Y_QUEUED: u32 = 0xcc0;
    pub const Y_BUSY: u32 = 0xcc2;
    pub const Y_STARTED: u32 = 0xcc4;
    pub const Y_ENTRIES: u32 = 0xcc8;
    pub const Y_ENTRY_COUNT: u32 = 28;
    pub const Y_CMD_POS: u32 = 0x1ab2;
    pub const Y_CMD_BUF: u32 = 0x1ab4;
    pub const Y_CMD_CHANNELS: u32 = 0x1abc;
    pub const Y_CMD_SPDIF: u32 = 0x1af4;
    pub const Y_CMD_ADDR: u32 = 0x1b00;
    pub const Y_CMD_LEN: u32 = 0x1b08;
    pub const Y_CMD_1B0C: u32 = 0x1b0c;
}

/// `void SND_InitIopCmdBuffer(void)` (0x3c1638): lay out the command buffer sent to the IOP
/// sound driver in uncached RAM (`0x20512b80`, 0x2c00 bytes, cleared) as tagged blocks, the
/// fill offset kept in the halfword `SYNC + 0x1ab2`: tag 0 with the 0xc-byte header block
/// (`+0xcb4`), tag 3 with the 672-byte voice block (`+0xcb0`, padded to 16, its size word
/// counting the padding), tag 2 with the EE effect output buffer (`SND_EeSetOutputBuffer`,
/// `rate * 4` bytes) when the main CPU effects route to the IOP, tag 1 with the PCM block (one
/// buffer of `rate = outputrate * 512 / 48000` samples of 2 bytes per output channel plus LFE,
/// pointers at `+0x1abc`; a second buffer for mono), tag 4 with the 0x800-byte S/PDIF buffer
/// (`+0x1af4`) for S/PDIF mode bit 2, tag 5 with the 0xc-byte block (`+0xcb8`) and the closing
/// tag 6; the total length goes to the header, `+0x1b08`, and the cached address to `+0x1b00`.
pub fn init_iop_cmd_buffer(c: &mut Cpu) -> R<()> {
    let b = SYNC;
    let buf = k4::CMD_BUFFER_UNCACHED;
    wr32(c, b + k4::Y_CMD_BUF, buf);
    ssx3_game_libc::mem::call_memset(c, buf, 0, k4::CMD_BUFFER_LEN)?;
    let rate = div_i32((output_rate(c) << 9) as i32, 48000) as u32;
    let set = |c: &mut Cpu, pos: u32| wr16(c, b + k4::Y_CMD_POS, pos);
    // Tag 0 and its 0xc-byte block.
    set(c, 0);
    wr32(c, buf, 0);
    let mut pos = 4u32;
    set(c, pos);
    pos += 0xc;
    set(c, pos);
    wr32(c, b + k4::Y_CB4, buf + 4);
    // Tag 3: the voice block.
    wr32(c, buf + pos, 3);
    pos += 4;
    set(c, pos);
    let size_field = buf + pos;
    pos += 4;
    set(c, pos);
    wr32(c, b + k4::Y_CB0, buf + pos);
    wr32(c, size_field, 0x2a0);
    pos = (pos + 0x2a0) & 0xffff;
    set(c, pos);
    while pos & 0xf != 0 {
        pos = (pos + 1) & 0xffff;
        set(c, pos);
        let size = rd32(c, size_field).wrapping_add(1);
        wr32(c, size_field, size);
    }
    // Tag 2: the effect output.
    if route_main_fx_to_iop(c) != 0 {
        wr32(c, buf + pos, 2);
        pos = (pos + 0x10) & 0xffff;
        set(c, pos);
        crate::snd_ee::call_set_output_buffer(c, buf + pos)?;
        pos = (rd16(c, b + k4::Y_CMD_POS) + (rate << 2)) & 0xffff;
        set(c, pos);
    }
    // Tag 1: the PCM buffers.
    wr32(c, buf + pos, 1);
    let lfe = output_lfe(c);
    pos = (pos + 4) & 0xffff;
    set(c, pos);
    let size_at = buf + pos;
    let channels = output_channels(c).wrapping_add(lfe);
    pos = (pos + 0xc) & 0xffff;
    set(c, pos);
    for i in 0..channels {
        let at = buf + rd16(c, b + k4::Y_CMD_POS) + i.wrapping_mul(rate << 1);
        wr32(c, b + k4::Y_CMD_CHANNELS + 4 * i, at);
    }
    let both = output_channels(c).wrapping_add(output_lfe(c));
    wr16(c, size_at, (both << 1).wrapping_mul(rate));
    if output_channels(c) == 1 {
        let at = buf + rd16(c, b + k4::Y_CMD_POS) + (rate << 1);
        wr32(c, b + k4::Y_CMD_CHANNELS + 4, at);
        let size = rd16(c, size_at) + (rate << 1);
        wr16(c, size_at, size);
    }
    pos = (rd16(c, b + k4::Y_CMD_POS) + rd16(c, size_at)) & 0xffff;
    set(c, pos);
    // Tag 4: the S/PDIF buffer.
    if spdif_mode(c) & 2 != 0 {
        wr32(c, buf + pos, 4);
        pos = (pos + 4) & 0xffff;
        wr32(c, b + k4::Y_CMD_SPDIF, buf + ((pos + 0xc) & 0xffff));
        pos = (pos + 0x80c) & 0xffff;
        set(c, pos);
    }
    // Tags 5 and 6, and the totals.
    wr32(c, buf + pos, 5);
    wr32(c, b + k4::Y_CB8, buf + ((pos + 4) & 0xffff));
    wr32(c, buf + ((pos + 0x10) & 0xffff), 6);
    pos = (pos + 0x20) & 0xffff;
    set(c, pos);
    let header = rd32(c, b + k4::Y_CB4);
    wr32(c, header + 4, pos);
    wr32(c, b + k4::Y_CMD_ADDR, k4::CMD_BUFFER);
    wr32(c, b + k4::Y_CMD_1B0C, 0);
    wr32(c, b + k4::Y_CMD_LEN, pos);
    Ok(())
}

/// `int SND_IopUpload(a0, a1, a2, a3)` (0x3c42d8): `SND_SifDmaUpload` with queue id 10.
pub fn iop_upload(c: &mut Cpu, kind: u32, src: u32, dst: u32, len: u32) -> R<u32> {
    // `gcall` sets a0..a3; the queue id is the fifth argument (t0).
    c.g[T0][0] = 10;
    gcall(c, k4::SIF_DMA_UPLOAD, [kind, src, dst, len])
}

/// `int SND_IopUploadWait(int handle)` (0x3c42f8): `SND_SifDmaPoll(handle)`.
pub fn iop_upload_wait(c: &mut Cpu, handle: u32) -> R<u32> {
    call_sif_dma_poll(c, handle)
}

/// `void SND_SifSetDma(void* src, void* dst, int size, int nonblocking)` (0x3c43c0): start one
/// SIF DMA transfer `{src, dst, size, attr 0}` (built in a small frame). Flush the cache, wait
/// until the previous transfer (`0x44e178`) is no longer pending (`sceSifDmaStat` negative; one
/// scanline of machine time per round, a halt after about a second) and start it
/// (`sceSifSetDma`), keeping the new id. `nonblocking` takes the interrupt-context stubs.
pub fn sif_set_dma(c: &mut Cpu, src: u32, dst: u32, size: u32, nonblocking: u32) -> R<()> {
    // The native sound driver takes the transfer at once (no cache flush, no wait for the
    // previous one, no SIF stub); the stubs below are for a machine without it (the tests).
    if let Some([id, ..]) = (c.hooks.sif_rpc)(c, SifRpc::Dma { src, dst, size }) {
        wr32(c, k4::SIF_LAST_ID, id);
        return Ok(());
    }
    lend(c, 0x10, |c, t| {
        wr32(c, t, src);
        wr32(c, t + 8, size);
        wr32(c, t + 4, dst);
        wr32(c, t + 0xc, 0);
        let (flush, stat, set) = if nonblocking != 0 {
            (k4::I_FLUSH_CACHE, k4::I_SIF_DMA_STAT, k4::I_SIF_SET_DMA)
        } else {
            (k4::FLUSH_CACHE, k4::SIF_DMA_STAT, k4::SIF_SET_DMA)
        };
        gcall(c, flush, [0u32])?;
        let mut round = 0u32;
        loop {
            let last = rd32(c, k4::SIF_LAST_ID);
            if (gcall(c, stat, [last])? as i32) < 0 {
                break;
            }
            if !wait_round(
                c,
                &mut round,
                "SND_SifSetDma: the previous DMA never completes",
            ) {
                return Ok(());
            }
        }
        let id = gcall(c, set, [t, 1])?;
        wr32(c, k4::SIF_LAST_ID, id);
        Ok(())
    })
}

/// `void SND_SifDmaKick(int nested)` (0x3c45e8): start the next queued DMA when none runs (busy
/// flag `+0xcc2` clear and a positive queued count `+0xcc0`): `SND_SifDmaStartNext(nested)`.
/// With `nested == 0` interrupts are disabled around it (and enabled again after), as the old
/// body did.
pub fn sif_dma_kick(c: &mut Cpu, nested: u32) -> R<()> {
    if nested == 0 {
        let mut round = 0u32;
        loop {
            c.di();
            if c.cop0[12] & 0x1_0000 == 0 {
                break;
            }
            if !wait_round(c, &mut round, "SND_SifDmaKick: interrupts stay enabled") {
                return Ok(());
            }
        }
    }
    if rd8(c, SYNC + k4::Y_BUSY) == 0 && (rd8(c, SYNC + k4::Y_QUEUED) as u8 as i8) > 0 {
        crate::snd_fx::call_sif_dma_start_next(c, nested)?;
    }
    if nested == 0 {
        c.ei();
    }
    Ok(())
}

/// `int SND_SifDmaPoll(int key)` (0x3c4898): 1 when no transfer is queued or `key` is not in the
/// queue; 0 when it still is. A transfer pending for more than 500 audio ticks restarts the
/// queue (`SND_SifDmaStartNext(0)`).
pub fn sif_dma_poll(c: &mut Cpu, key: u32) -> R<u32> {
    if (rd8(c, SYNC + k4::Y_QUEUED) as u8 as i8) <= 0 {
        return Ok(1);
    }
    let mut entry = SYNC + k4::Y_ENTRIES;
    let mut i = 0u32;
    loop {
        if rd32(c, entry) == key {
            let started = rd32(c, SYNC + k4::Y_STARTED);
            let tick = crate::snd::state::snd(c).driver.audio_tick;
            if started.wrapping_add(0x1f4) < tick {
                crate::snd_fx::call_sif_dma_start_next(c, 0u32)?;
            }
            return Ok(0);
        }
        i += 1;
        entry += 0x10;
        if i >= k4::Y_ENTRY_COUNT {
            return Ok(1);
        }
    }
}

/// `void SND_SifDmaComplete(int key)` (0x3c4918): a transfer finished. Find the queue entry with
/// `key`, clear the busy flag, drop the queued count, free the entry and kick the next transfer
/// (`SND_SifDmaKick(1)`).
pub fn sif_dma_complete(c: &mut Cpu, key: u32) -> R<()> {
    let mut entry = SYNC + k4::Y_ENTRIES;
    let mut i = 0u32;
    loop {
        let found = rd32(c, entry) == key;
        i += 1;
        if found {
            wr8(c, SYNC + k4::Y_BUSY, 0);
            let queued = rd8(c, SYNC + k4::Y_QUEUED).wrapping_sub(1);
            wr8(c, SYNC + k4::Y_QUEUED, queued);
            wr32(c, entry, 0);
            call_sif_dma_kick(c, 1u32)?;
            return Ok(());
        }
        entry += 0x10;
        if i >= k4::Y_ENTRY_COUNT {
            return Ok(());
        }
    }
}

// Register adapters of list n5-snd-4.

fn a_init_iop_cmd_buffer(c: &mut Cpu) {
    adapt(c, e_init_iop_cmd_buffer)
}

fn e_init_iop_cmd_buffer(c: &mut Cpu, _: &Args) -> Done {
    init_iop_cmd_buffer(c)?;
    Ok(Out::VOID)
}

fn a_iop_upload(c: &mut Cpu) {
    adapt(c, e_iop_upload)
}

fn e_iop_upload(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(iop_upload(c, a.w(0), a.w(1), a.w(2), a.w(3))?))
}

fn a_iop_upload_wait(c: &mut Cpu) {
    adapt(c, e_iop_upload_wait)
}

fn e_iop_upload_wait(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(iop_upload_wait(c, a.w(0))?))
}

fn a_sif_set_dma(c: &mut Cpu) {
    adapt(c, e_sif_set_dma)
}

fn e_sif_set_dma(c: &mut Cpu, a: &Args) -> Done {
    sif_set_dma(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_sif_dma_kick(c: &mut Cpu) {
    adapt(c, e_sif_dma_kick)
}

fn e_sif_dma_kick(c: &mut Cpu, a: &Args) -> Done {
    sif_dma_kick(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_sif_dma_poll(c: &mut Cpu) {
    adapt(c, e_sif_dma_poll)
}

fn e_sif_dma_poll(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(sif_dma_poll(c, a.w(0))?))
}

fn a_sif_dma_complete(c: &mut Cpu) {
    adapt(c, e_sif_dma_complete)
}

fn e_sif_dma_complete(c: &mut Cpu, a: &Args) -> Done {
    sif_dma_complete(c, a.w(0))?;
    Ok(Out::VOID)
}

/// SND_SifDmaKick called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sif_dma_kick(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c45e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sif_dma_kick)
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
        let r = sif_dma_kick(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SNDI_SpuMemSetBase called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_spu_mem_set_base(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c4e50;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_spu_mem_set_base)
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
        let v = spu_mem_set_base(c, x0 as i32, x1 as i32);
        set_ret(c, v as u32);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_RestoreVu0Flags called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_restore_vu0_flags(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c07a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_restore_vu0_flags)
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
        restore_vu0_flags(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_IopUploadWait called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_iop_upload_wait(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c42f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_iop_upload_wait)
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
        let r = iop_upload_wait(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_SifSetDma called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sif_set_dma(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c43c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sif_set_dma)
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
        let r = sif_set_dma(c, x0, x1, x2, x3);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_SifDmaPoll called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sif_dma_poll(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c4898;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sif_dma_poll)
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
        let r = sif_dma_poll(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ReadBigEndian called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_read_big_endian(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c72f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_read_big_endian)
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
        let ra = c.g[RA][0];
        let r = read_big_endian(c, x0, x1 as i32);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ParseNextTag called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_parse_next_tag(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c7388;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_parse_next_tag)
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
        let r = parse_next_tag(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ParseStreamHeader called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_parse_stream_header(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
    x5: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003bb820;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_parse_stream_header)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4, x5]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, x5 as u64, 0, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::T1][0] = ssx3_ee_rt::cpu::sx(x5);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = parse_stream_header(c, x0, x1, x2, x3, x4, x5);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_IopUpload called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_iop_upload(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c42d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_iop_upload)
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
        let r = iop_upload(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003c_2438, a_tick_stub, "SND_TickStub"),
    (0x003c_4e50, a_spu_mem_set_base, "SNDI_SpuMemSetBase"),
    (0x003c_6380, a_umul32x32, "SND_UMul32x32"),
    (0x003c_64a8, a_udiv64by32, "SND_UDiv64by32"),
    (0x003c_07a8, a_restore_vu0_flags, "SND_RestoreVu0Flags"),
    (0x003c_08f8, a_restore_vu0_context, "SND_RestoreVu0Context"),
    (0x003c_7388, a_parse_next_tag, "SND_ParseNextTag"),
    (0x003c_72f8, a_read_big_endian, "SND_ReadBigEndian"),
    (0x003b_b820, a_parse_stream_header, "SND_ParseStreamHeader"),
    (0x003c_1638, a_init_iop_cmd_buffer, "SND_InitIopCmdBuffer"),
    (0x003c_42d8, a_iop_upload, "SND_IopUpload"),
    (0x003c_42f8, a_iop_upload_wait, "SND_IopUploadWait"),
    (0x003c_43c0, a_sif_set_dma, "SND_SifSetDma"),
    (0x003c_45e8, a_sif_dma_kick, "SND_SifDmaKick"),
    (0x003c_4898, a_sif_dma_poll, "SND_SifDmaPoll"),
    (0x003c_4918, a_sif_dma_complete, "SND_SifDmaComplete"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng};

    const SEEDS: u32 = 300;
    /// Where the wrappers store `v0` (and the VU0 state of the flags test).
    const RES: u32 = DATA + 0x3000;
    /// Gate, default answer and script of the fake callees.
    const GATE: u32 = DATA + 0x5000;
    const ANSWER: u32 = DATA + 0x5004;
    const NEXT_N: u32 = DATA + 0x5008;
    const NEXT_K: u32 = DATA + 0x500c;
    const NEXT_IDX: u32 = DATA + 0x5010;
    const MAGIC: u32 = 0x5d00_0001;

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    macro_rules! store_v0_64 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
            }
        };
    }

    fn put8(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write8(a, v as u8);
    }

    fn put16(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write16(a, v as u16);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5d00_0000 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    macro_rules! fake_callee {
        ($name:ident, $gen:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                c.g[V0][0] = sx(c.bus.read32(ANSWER));
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    fake_callee!(
        fake_calc_pitch,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_apply_pitch,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(fake_stop, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(
        fake_calc_volume,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_apply_volume,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_apply_send,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(fake_release, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(fake_handle, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(fake_ee_pitch, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(
        fake_ee_volume,
        ssx3_game_base::difftest::fakes::deleted_body
    );

    /// `SND_NextHandleChannel(first, cursor)`: the first `NEXT_K` calls store the next index of
    /// the script at `NEXT_IDX` into `*cursor` and answer 1, then 0.
    fn fake_next(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(NEXT_N);
        c.bus.write32(NEXT_N, n + 1);
        if n < c.bus.read32(NEXT_K) {
            let cursor = c.g[A1][0] as u32;
            let idx = c.bus.read32(NEXT_IDX + 4 * (n % 8));
            c.bus.write32(cursor, idx);
            c.g[V0][0] = 1;
        } else {
            c.g[V0][0] = 0;
        }
        c.pc = c.g[RA][0] as u32;
    }

    /// Hook the fakes into the override slots (once per process) and gate them on for this
    /// machine, answering 0.
    fn arm(c: &mut Cpu) {
        let slots: [(u32, fn(&mut Cpu)); 11] = [
            (0x003b_a938, fake_calc_pitch),
            (0x003c_25e0, fake_apply_pitch),
            (0x003b_89e0, fake_stop),
            (0x003b_a7b0, fake_calc_volume),
            (0x003c_2a50, fake_apply_volume),
            (0x003c_27e0, fake_apply_send),
            (0x003b_a550, fake_release),
            (0x003b_a6e8, fake_handle),
            (0x003b_aa00, fake_next),
            (0x003c_8a88, fake_ee_pitch),
            (0x003c_8560, fake_ee_volume),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(ANSWER, 0);
    }

    // --- Callback tables, heap, random, ranges. ---------------------------------------------------

    #[test]
    fn tick_stub_boundary() {
        run(a_tick_stub, 0x003c_2438, 8, &|_, _, _| {});
    }

    // --- Pitch. -----------------------------------------------------------------------------------

    // --- Volume. ----------------------------------------------------------------------------------

    // --- Pan. -------------------------------------------------------------------------------------

    // --- SPU reverb and memory. -------------------------------------------------------------------

    /// Defaults (-1) and explicit bases and ends around every limit: the start below 321 units
    /// (-8, nothing stored), the end above 0x8000 units (-8, the start stored), exact edges.
    #[test]
    fn spu_mem_set_base_boundary() {
        store_v0!(t, a_spu_mem_set_base);
        let bases: [u32; 12] = [
            0xffff_ffff,
            0,
            0x3f,
            20479,
            20480,
            20543,
            0x5000,
            0x20_0000,
            0x1ff_ffff,
            0x8000_0000,
            0xffff_fff0,
            64,
        ];
        let ends: [u32; 12] = [
            0xffff_ffff,
            0,
            0x3f,
            0x20_0000,
            0x20_0001,
            0x1f_ffc1,
            0x1f_ffc0,
            0x7fff_ffff,
            0x8000_0000,
            0xffff_fff0,
            0x10_0000,
            64,
        ];
        run(t, 0x003c_4e50, SEEDS, &|c, r, _| {
            let base = pick(r, &bases);
            let end = pick(r, &ends);
            put16(c, SYNC + SY_SPU_START, 0x5a5a);
            put16(c, SYNC + SY_SPU_END, 0xa5a5);
            args(c, &[base, end]);
        });
    }

    // --- The driver tick. -------------------------------------------------------------------------

    // --- Voice release. ---------------------------------------------------------------------------

    // --- Integer helpers. -------------------------------------------------------------------------

    /// Zero, all-ones, 16-bit edges and random operands; the partial products come from the real
    /// `__muldi3`.
    #[test]
    fn umul32x32_boundary() {
        store_v0_64!(t, a_umul32x32);
        const V: [u32; 8] = [
            0,
            1,
            0xffff,
            0x1_0000,
            0xffff_ffff,
            0x8000_0000,
            0x7fff_ffff,
            0xabcd,
        ];
        run(t, 0x003c_6380, SEEDS, &|c, r, seed| {
            let a = if seed % 3 == 0 {
                r.next_u32()
            } else {
                V[(seed / 3) as usize % 8]
            };
            let b = if seed % 4 == 0 {
                r.next_u32()
            } else {
                V[r.next_u32() as usize % 8]
            };
            args(c, &[a, b]);
        });
    }

    /// Zero, one, small, 2^31 and above divisors (the 32-bit running remainder wraps), full
    /// 64-bit dividends.
    #[test]
    fn udiv64by32_boundary() {
        store_v0!(t, a_udiv64by32);
        run(t, 0x003c_64a8, 600, &|c, r, _| {
            let x = match r.next_u32() % 4 {
                0 => r.next_u32() as u64,
                1 => (r.next_u32() as u64) << 32 | r.next_u32() as u64,
                2 => (r.next_u32() as u64) << 32,
                _ => u64::MAX,
            };
            let d = pick(
                r,
                &[
                    0,
                    1,
                    2,
                    3,
                    10,
                    0x1234_5678,
                    0x7fff_ffff,
                    0x8000_0000,
                    0x8000_0001,
                    0xffff_ffff,
                ],
            );
            c.g[A0][0] = x;
            c.g[A1][0] = sx(d);
        });
    }

    // --- VU0 flags. -------------------------------------------------------------------------------

    /// VF1 and VF2, in RAM (the flags are not reproduced).
    fn store_vu(c: &mut Cpu) {
        for (n, reg) in [1usize, 2].into_iter().enumerate() {
            let v = c.vu0().vf(reg);
            for (k, w) in v.into_iter().enumerate() {
                c.bus.write32(RES + 16 * n as u32 + 4 * k as u32, w);
            }
        }
    }

    macro_rules! with_vu {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                store_vu(c);
            }
        };
    }

    /// Every combination of the bits that pick the lane values (0x8800, 0x8, 0x80), shifted
    /// through the four lanes; the two kept registers are compared (the flags the old multiply
    /// leaves are not reproduced).
    #[test]
    fn restore_vu0_flags_boundary() {
        with_vu!(t, a_restore_vu0_flags);
        run(t, 0x003c_07a8, 600, &|c, r, seed| {
            let status = match seed % 3 {
                0 => r.next_u32(),
                1 => pick(
                    r,
                    &[
                        0, 0x8, 0x80, 0x88, 0x800, 0x8000, 0x8800, 0x8888, 0x888, 0xffff,
                    ],
                ),
                _ => r.next_u32() & 0x8888,
            };
            args(c, &[status]);
        });
    }

    // --- List snd-2: the core API, continued. -----------------------------------------------------

    /// Scratch area of the fixtures of this list (descriptors, streams, tables).
    const BLOB: u32 = DATA + 0x8000;

    fake_callee!(
        fake_apply_pan,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(fake_apply_fx, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(
        fake_time_stretch,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_distortion,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(fake_lowpass, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(fake_highpass, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(
        fake_run_service,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(fake_validate, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(
        fake_get_patch,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_play_patch,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_pt_header,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_mem_alloc,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(fake_mem_copy, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(
        fake_init_patch,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(fake_ee_start, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(
        fake_ee_activate,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(fake_ee_stop, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(fake_ee_aux, ssx3_game_base::difftest::fakes::deleted_body);

    /// The fakes of this list, hooked into their override slots (once per process; gated by
    /// the same word as [`arm`]'s). Call it after [`arm`].
    fn arm2(_c: &mut Cpu) {
        let slots: [(u32, fn(&mut Cpu)); 18] = [
            (0x003c_38e0, fake_apply_pan),
            (0x003c_2ec8, fake_apply_fx),
            (0x003c_3010, fake_time_stretch),
            (0x003c_30c8, fake_distortion),
            (0x003c_3178, fake_lowpass),
            (0x003c_3250, fake_highpass),
            (0x003c_60e0, fake_run_service),
            (0x003b_64d8, fake_validate),
            (0x003c_6540, fake_get_patch),
            (0x003b_b588, fake_play_patch),
            (0x003b_bda0, fake_pt_header),
            (0x003b_5c60, fake_mem_alloc),
            (0x003c_51e8, fake_mem_copy),
            (0x003c_7218, fake_init_patch),
            (0x003c_8158, fake_ee_start),
            (0x003c_83a0, fake_ee_activate),
            (0x003c_8468, fake_ee_stop),
            (0x003c_8598, fake_ee_aux),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
    }

    /// Random words from `at`.
    fn fill32(c: &mut Cpu, r: &mut Rng, at: u32, words: u32) {
        for w in 0..words {
            let v = r.next_u32();
            put32(c, at + 4 * w, v);
        }
    }

    // --- VU0 context. -----------------------------------------------------------------------------

    /// VF1 to VF31 and ACC, in RAM (the flags are not reproduced).
    fn store_vu_all(c: &mut Cpu) {
        for reg in 1..32usize {
            let v = c.vu0().vf(reg);
            for (k, w) in v.into_iter().enumerate() {
                c.bus.write32(RES + 16 * (reg as u32 - 1) + 4 * k as u32, w);
            }
        }
        let acc = c.vu0().acc();
        for (k, w) in acc.into_iter().enumerate() {
            c.bus.write32(RES + 0x1f0 + 4 * k as u32, w);
        }
    }

    macro_rules! with_vu_all {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                store_vu_all(c);
            }
        };
    }

    /// Random context words; the flag word the way the flags test picks them (random, the bit
    /// combinations that choose the lane values, only those bits). The real
    /// `SND_RestoreVu0Flags` runs. VF1 to VF31 and ACC are compared (not the flags).
    #[test]
    fn restore_vu0_context_boundary() {
        with_vu_all!(t, a_restore_vu0_context);
        run(t, 0x003c_08f8, 200, &|c, r, seed| {
            fill32(c, r, BLOB, 0x82);
            let flags = match seed % 3 {
                0 => r.next_u32(),
                1 => pick(r, &[0, 0x8, 0x80, 0x88, 0x800, 0x8000, 0x8800, 0x8888]),
                _ => r.next_u32() & 0x8888,
            };
            put32(c, BLOB + 0x200, flags);
            args(c, &[BLOB]);
        });
    }

    // --- Tag streams. -----------------------------------------------------------------------------

    /// Zero to three 0xfc paddings, then each kind of tag (end 0xff, markers 0xfd and 0xfe, a
    /// value tag), with lengths 0..5 and 9 and the long form (the 4-byte length: 0..5, 0x20,
    /// 0x80000000, 0xfffffff0); the stream state's words start random. The real
    /// `SND_ReadBigEndian` runs.
    #[test]
    fn parse_next_tag_boundary() {
        store_v0!(t, a_parse_next_tag);
        run(t, 0x003c_7388, 600, &|c, r, _| {
            fill32(c, r, BLOB, 5);
            let mut p = BLOB + 0x100;
            put32(c, BLOB + TG_P, p);
            for _ in 0..pick(r, &[0, 0, 1, 3]) {
                put8(c, p, 0xfc);
                p += 1;
            }
            let tag = pick(r, &[0xff, 0xfd, 0xfe, 0x80, 0x84, 0x88, 0x13, 0xa0]);
            put8(c, p, tag);
            p += 1;
            let len = pick(r, &[0, 1, 2, 3, 4, 5, 9, 0xff]);
            put8(c, p, len);
            p += 1;
            if len == 0xff {
                let n = pick(r, &[0, 1, 2, 3, 4, 5, 0x20, 0x8000_0000, 0xffff_fff0]);
                for b in n.to_be_bytes() {
                    put8(c, p, b as u32);
                    p += 1;
                }
            }
            for k in 0..16 {
                put8(c, p + k, r.next_u32());
            }
            args(c, &[BLOB]);
        });
    }

    // --- Callback lists. --------------------------------------------------------------------------

    // --- Queries. ---------------------------------------------------------------------------------

    // --- Play, fade, sends. -----------------------------------------------------------------------

    // --- Voices. ----------------------------------------------------------------------------------

    // --- List n5-snd-3. ----------------------------------------------------------------------------

    /// Words and tables of the fakes below (gated like the others: the gate is `GATE`).
    const RR_ANS: u32 = DATA + 0x5100;
    const RND_ANS: u32 = DATA + 0x5104;
    const MIDI_ANS: u32 = DATA + 0x5108;
    const START_ANS: u32 = DATA + 0x510c;
    const HANDLE_ANS: u32 = DATA + 0x5110;
    const RANGE_LO: u32 = DATA + 0x5114;
    const RANGE_HI: u32 = DATA + 0x5118;
    const GROUPS_N: u32 = DATA + 0x511c;
    const GROUPS: u32 = DATA + 0x5120;
    const ALLOC_N: u32 = DATA + 0x5130;
    const ALLOCS: u32 = DATA + 0x5134;
    const PPV_N: u32 = DATA + 0x5144;
    const PPV: u32 = DATA + 0x5148;
    const PARSE_N: u32 = DATA + 0x5158;
    const PARSE_K: u32 = DATA + 0x515c;
    const DONE_N: u32 = DATA + 0x5160;
    const DONE_BITS: u32 = DATA + 0x5164;
    const WAIT_N: u32 = DATA + 0x5168;
    const IOP_ANS: u32 = DATA + 0x516c;
    const GETCFG_ANS: u32 = DATA + 0x5170;
    const DEFCFG_ANS: u32 = DATA + 0x5174;
    const SLOT_ANS: u32 = DATA + 0x5178;
    const UPLOAD_ANS: u32 = DATA + 0x517c;
    const IOPMEM_ANS: u32 = DATA + 0x5180;
    const SPUMEM_ANS: u32 = DATA + 0x5184;
    /// Four timbre headers (0xd0 bytes each) `SND_ParsePatch` is faked to write.
    const PP_REC: u32 = DATA + 0x5400;

    /// A gated fake answering the word at `$word`.
    macro_rules! fake_word {
        ($name:ident, $gen:path, $word:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                c.g[V0][0] = sx(c.bus.read32($word));
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    fake_callee!(fake_set_ts, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(fake_set_dist, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(fake_set_lp, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(fake_set_hp, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(
        fake_synctask_add,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_real_addexit,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_calc_send,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_next_serial,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_fire_events,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_random_seed,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_mutex_init,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(
        fake_mutex_delete,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(fake_lock, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(fake_unlock, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(
        fake_iop_shutdown,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(fake_init_pan, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(
        fake_apply_config,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee!(fake_relocate, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee!(
        fake_set_config,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_word!(
        fake_random_range,
        ssx3_game_base::difftest::fakes::deleted_body,
        RR_ANS
    );
    fake_word!(
        fake_random,
        ssx3_game_base::difftest::fakes::deleted_body,
        RND_ANS
    );
    fake_word!(
        fake_midi,
        ssx3_game_base::difftest::fakes::deleted_body,
        MIDI_ANS
    );
    fake_word!(
        fake_start_voices,
        ssx3_game_base::difftest::fakes::deleted_body,
        START_ANS
    );
    fake_word!(
        fake_iop_init,
        ssx3_game_base::difftest::fakes::deleted_body,
        IOP_ANS
    );
    fake_word!(
        fake_get_config,
        ssx3_game_base::difftest::fakes::deleted_body,
        GETCFG_ANS
    );
    fake_word!(
        fake_default_cfg,
        ssx3_game_base::difftest::fakes::deleted_body,
        DEFCFG_ANS
    );
    fake_word!(
        fake_find_slot,
        ssx3_game_base::difftest::fakes::deleted_body,
        SLOT_ANS
    );
    fake_word!(
        fake_upload,
        ssx3_game_base::difftest::fakes::deleted_body,
        UPLOAD_ANS
    );

    /// `SND_NextVoiceGroup(cursor, patch)`: the first `GROUPS_N` calls answer the next word of
    /// `GROUPS` and step the cursor, then 0.
    fn fake_next_group(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let cursor = c.g[A0][0] as u32;
        let i = c.bus.read32(cursor);
        if i < c.bus.read32(GROUPS_N) {
            c.bus.write32(cursor, i + 1);
            c.g[V0][0] = sx(c.bus.read32(GROUPS + 4 * (i % 4)));
        } else {
            c.g[V0][0] = 0;
        }
        c.pc = c.g[RA][0] as u32;
    }

    /// `SND_GetGroupVoiceRange(group, lo, hi)`: stores the two scripted words.
    fn fake_range(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let (lo, hi) = (c.g[A1][0] as u32, c.g[A2][0] as u32);
        let (a, b) = (c.bus.read32(RANGE_LO), c.bus.read32(RANGE_HI));
        c.bus.write32(lo, a);
        c.bus.write32(hi, b);
        c.pc = c.g[RA][0] as u32;
    }

    /// `SND_AllocVoices(..., handle, ...)`: answers the next word of `ALLOCS`; when it is not
    /// negative the handle word is stored.
    fn fake_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(ALLOC_N);
        c.bus.write32(ALLOC_N, n + 1);
        let v = c.bus.read32(ALLOCS + 4 * (n % 4));
        if (v as i32) >= 0 {
            let out = c.g[A2][0] as u32;
            let h = c.bus.read32(HANDLE_ANS);
            c.bus.write32(out, h);
        }
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// `SND_ParsePatch(cursor, rec)`: copies timbre `n` (at most 3) of `PP_REC` to `rec`, answers
    /// 1 while there are more than `PARSE_K` timbres.
    fn fake_parse_patch(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(PARSE_N);
        c.bus.write32(PARSE_N, n + 1);
        let rec = c.g[A1][0] as u32;
        let from = PP_REC + 0xd0 * n.min(3);
        for k in 0..0xd0 {
            let b = c.bus.read8(from + k);
            c.bus.write8(rec + k, b);
        }
        c.g[V0][0] = (n + 1 < c.bus.read32(PARSE_K)) as u64;
        c.pc = c.g[RA][0] as u32;
    }

    /// `SND_PlayPatchVoices(...)`: answers the next word of `PPV`.
    fn fake_ppv(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(PPV_N);
        c.bus.write32(PPV_N, n + 1);
        c.g[V0][0] = sx(c.bus.read32(PPV + 4 * (n % 4)));
        c.pc = c.g[RA][0] as u32;
    }

    /// `SND_IsHandleDone(handle)`: bit `n` of `DONE_BITS`.
    fn fake_done(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(DONE_N);
        c.bus.write32(DONE_N, n + 1);
        c.g[V0][0] = ((c.bus.read32(DONE_BITS) >> (n % 32)) & 1) as u64;
        c.pc = c.g[RA][0] as u32;
    }

    /// `SND_IopUploadWait(handle)`: not done twice, then done, over and over.
    fn fake_wait(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(WAIT_N);
        c.bus.write32(WAIT_N, n + 1);
        c.g[V0][0] = (n % 3 == 2) as u64;
        c.pc = c.g[RA][0] as u32;
    }

    /// `SND_SpuMemAlloc(kind, size)`: one scripted answer per kind.
    fn fake_spu_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let word = if c.g[A0][0] as u32 == 0x100 {
            IOPMEM_ANS
        } else {
            SPUMEM_ANS
        };
        c.g[V0][0] = sx(c.bus.read32(word));
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! slots3 {
        ($(($shard:ident, $slot:ident, $fake:ident)),* $(,)?) => {
            vec![$((
                ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                $fake as fn(&mut Cpu),)),*]
        };
    }

    /// The fakes of this list, hooked into their override slots (once per process) and gated
    /// on for this machine (the gate word of [`arm`]). Slots no other fake uses.
    fn arm3(c: &mut Cpu) {
        let slots: Vec<(u32, fn(&mut Cpu))> = slots3![
            (s14, OVERRIDE_003C8B40, fake_set_ts),
            (s14, OVERRIDE_003C8B80, fake_set_dist),
            (s14, OVERRIDE_003C8D00, fake_set_lp),
            (s14, OVERRIDE_003C8C30, fake_set_hp),
            (s14, OVERRIDE_003E57F8, fake_synctask_add),
            (s14, OVERRIDE_003E4A30, fake_real_addexit),
            (s13, OVERRIDE_003C6158, fake_next_group),
            (s13, OVERRIDE_003C0C18, fake_range),
            (s13, OVERRIDE_003BA0B0, fake_alloc),
            (s13, OVERRIDE_003C72A0, fake_random_range),
            (s13, OVERRIDE_003BC570, fake_midi),
            (s13, OVERRIDE_003BC5C8, fake_random),
            (s13, OVERRIDE_003C3EE0, fake_start_voices),
            (s13, OVERRIDE_003BA740, fake_calc_send),
            (s13, OVERRIDE_003BAAC0, fake_parse_patch),
            (s13, OVERRIDE_003BB140, fake_ppv),
            (s13, OVERRIDE_003B8AB8, fake_done),
            (s13, OVERRIDE_003BB0C8, fake_next_serial),
            (s13, OVERRIDE_003B5F98, fake_fire_events),
            (s13, OVERRIDE_003BC588, fake_random_seed),
            (s13, OVERRIDE_003C3300, fake_mutex_init),
            (s13, OVERRIDE_003C3358, fake_mutex_delete),
            (s13, OVERRIDE_003B58A0, fake_lock),
            (s13, OVERRIDE_003B58D8, fake_unlock),
            (s13, OVERRIDE_003C1B80, fake_iop_init),
            (s13, OVERRIDE_003C2268, fake_iop_shutdown),
            (s13, OVERRIDE_003BC0B0, fake_init_pan),
            (s13, OVERRIDE_003B4DD8, fake_get_config),
            (s13, OVERRIDE_003B4FC0, fake_set_config),
            (s13, OVERRIDE_003C0C90, fake_default_cfg),
            (s13, OVERRIDE_003C0E28, fake_apply_config),
            (s13, OVERRIDE_003C6500, fake_find_slot),
            (s13, OVERRIDE_003C4B70, fake_spu_alloc),
            (s13, OVERRIDE_003C42D8, fake_upload),
            (s13, OVERRIDE_003C42F8, fake_wait),
            (s13, OVERRIDE_003B6788, fake_relocate),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
        c.bus.write32(GATE, MAGIC);
    }

    // --- Random range, MIDI table, patch parameters. ------------------------------------------------

    // --- Stream voices, voice search and allocation. -----------------------------------------------

    // --- Patch parsing and playing. -----------------------------------------------------------------

    // --- Configuration, start up, callbacks, banks. -------------------------------------------------

    // --- List n5-snd-4. ----------------------------------------------------------------------------

    /// Fixture words and tables of the fakes below (all gated by `GATE4`).
    const GATE4: u32 = DATA + 0x5198;
    const VAL_ANS: u32 = DATA + 0x5190;
    const GP_ANS: u32 = DATA + 0x5194;
    const SIZE_ANS: u32 = DATA + 0x519c;
    const PAN_N: u32 = DATA + 0x51a0;
    /// Four pairs of gain bits `SND_CalcPanGains` is faked to write.
    const PAN_OUT: u32 = DATA + 0x51a4;
    const STAT_N: u32 = DATA + 0x51c4;
    const STAT_K: u32 = DATA + 0x51c8;

    macro_rules! fake_callee4 {
        ($name:ident, $gen:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE4) != MAGIC {
                    return fall_back(c);
                }
                c.g[V0][0] = sx(c.bus.read32(ANSWER));
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    macro_rules! fake_word4 {
        ($name:ident, $gen:path, $word:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE4) != MAGIC {
                    return fall_back(c);
                }
                c.g[V0][0] = sx(c.bus.read32($word));
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    /// `sceSifDmaStat(id)`: pending (0) for the first `STAT_K` calls, then done (-1).
    macro_rules! fake_stat4 {
        ($name:ident, $gen:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE4) != MAGIC {
                    return fall_back(c);
                }
                let n = c.bus.read32(STAT_N);
                c.bus.write32(STAT_N, n + 1);
                c.g[V0][0] = if n < c.bus.read32(STAT_K) {
                    0
                } else {
                    u64::MAX
                };
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    // The two on slots of older fakes (`arm2`'s) answer from their own words; they are hooked after
    // those (`arm4` runs `arm2` first), so with `GATE4` on they win and with it off they defer.
    fake_word4!(
        fake_val4,
        ssx3_game_base::difftest::fakes::deleted_body,
        VAL_ANS
    );
    fake_word4!(
        fake_gp4,
        ssx3_game_base::difftest::fakes::deleted_body,
        GP_ANS
    );
    fake_word4!(
        fake_size4,
        ssx3_game_base::difftest::fakes::deleted_body,
        SIZE_ANS
    );
    fake_callee4!(
        fake_spu_free4,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee4!(
        fake_reloc_cb4,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee4!(
        fake_mixer_mode4,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee4!(fake_set_out4, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee4!(
        fake_reverb_mode4,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee4!(
        fake_iop_effect4,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee4!(fake_fx_load4, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee4!(
        fake_fx_disable4,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee4!(fake_upload4, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee4!(fake_poll4, ssx3_game_base::difftest::fakes::deleted_body);
    fake_callee4!(
        fake_start_next4,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_callee4!(fake_kick4, ssx3_game_base::difftest::fakes::deleted_body);
    fake_stat4!(fake_stat_a4, ssx3_game_base::difftest::fakes::deleted_body);
    fake_stat4!(fake_stat_b4, ssx3_game_base::difftest::fakes::deleted_body);

    /// `SND_CalcPanGains(out, a, b, pos)`: stores the next pair of `PAN_OUT` (by call index) at
    /// `out`.
    fn fake_pan_gains4(c: &mut Cpu) {
        if c.bus.read32(GATE4) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(PAN_N);
        c.bus.write32(PAN_N, n + 1);
        let out = c.g[A0][0] as u32;
        let at = PAN_OUT + 8 * (n % 4);
        let (x, y) = (c.bus.read32(at), c.bus.read32(at + 4));
        c.bus.write32(out, x);
        c.bus.write32(out + 4, y);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    /// The fakes of this list on top of the older ones (`arm`, `arm2`, `arm3` first, so the two
    /// shared slots end up chained under `GATE4`), gated on for this machine. Answers 0.
    fn arm4(c: &mut Cpu) {
        arm(c);
        arm2(c);
        arm3(c);
        let slots: Vec<(u32, fn(&mut Cpu))> = slots3![
            (s13, OVERRIDE_003B64D8, fake_val4),
            (s13, OVERRIDE_003C6540, fake_gp4),
            (s13, OVERRIDE_003B6528, fake_size4),
            (s13, OVERRIDE_003C4D78, fake_spu_free4),
            (s13, OVERRIDE_003C3EA8, fake_reloc_cb4),
            (s14, OVERRIDE_003C8148, fake_mixer_mode4),
            (s14, OVERRIDE_003CBC00, fake_set_out4),
            (s13, OVERRIDE_003C3500, fake_reverb_mode4),
            (s13, OVERRIDE_003C3450, fake_iop_effect4),
            (s14, OVERRIDE_003CC630, fake_fx_load4),
            (s14, OVERRIDE_003CC848, fake_fx_disable4),
            (s13, OVERRIDE_003C4788, fake_upload4),
            (s13, OVERRIDE_003C4898, fake_poll4),
            (s13, OVERRIDE_003C4450, fake_start_next4),
            (s13, OVERRIDE_003C45E8, fake_kick4),
            (s15, OVERRIDE_00424140, fake_stat_a4),
            (s15, OVERRIDE_00424150, fake_stat_b4),
            (s13, OVERRIDE_003BC000, fake_pan_gains4),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
        c.bus.write32(GATE4, MAGIC);
    }

    /// Output rates 0 to 0xffff (rate = rate * 512 / 48000 samples), the effect route to the IOP
    /// on and off, 0 to 6 channels and with and without the LFE (mono gets a second buffer),
    /// S/PDIF modes 0 to 3 (the 0x800 byte buffer for bit 2).
    #[test]
    fn init_iop_cmd_buffer_boundary() {
        run(a_init_iop_cmd_buffer, 0x003c_1638, 600, &|c, r, _| {
            arm4(c);
            put16(
                c,
                STATE + ST_EE_RATE,
                pick(r, &[48000, 24000, 36000, 0, 1000, 0xffff]),
            );
            put8(c, STATE + k4::S_ROUTE_FX, pick(r, &[0, 1]));
            put8(c, STATE + ST_SPEAKERS, pick(r, &[0, 1, 2, 2, 5, 6]));
            put8(c, STATE + ST_AUX_SENDS, pick(r, &[0, 1]));
            put8(c, STATE + k4::S_SPDIF_MODE, r.next_u32() % 4);
            put32(c, ANSWER, r.next_u32());
        });
    }

    /// The queue id 10 and the callee's answer.
    #[test]
    fn iop_upload_boundary() {
        store_v0!(t, a_iop_upload);
        run(t, 0x003c_42d8, 100, &|c, r, _| {
            arm4(c);
            put32(c, ANSWER, r.next_u32());
            args(c, &[r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()]);
        });
    }

    /// Both stub families (non-blocking 0 / 1 / 5), the previous transfer pending for 0, 1 or 3
    /// polls (the machine time passes), the new id kept.
    #[test]
    fn sif_set_dma_boundary() {
        run(a_sif_set_dma, 0x003c_43c0, 400, &|c, r, _| {
            arm4(c);
            // No native sound driver: the SIF stubs path.
            c.hooks.sif_rpc = |_, _| None;
            put32(c, STAT_N, 0);
            put32(c, STAT_K, pick(r, &[0, 1, 3]));
            put32(c, k4::SIF_LAST_ID, r.next_u32());
            args(
                c,
                &[
                    BLOB + 0x100,
                    BLOB + 0x200,
                    pick(r, &[0, 0x100, 0x1000]),
                    pick(r, &[0, 1, 5]),
                ],
            );
        });
    }

    /// With the native sound driver the transfer goes through the hook: its id is the last
    /// DMA id, and no stub is called.
    #[test]
    fn sif_set_dma_native_driver() {
        let mut c = crate::difftest::fresh();
        c.hooks.sif_rpc = |_, rpc| match rpc {
            SifRpc::Dma { src, dst, size } if (src, dst, size) == (0x1000, 0x2000, 0x40) => {
                Some([7, 0, 0])
            }
            _ => None,
        };
        sif_set_dma(&mut c, 0x1000, 0x2000, 0x40, 0).unwrap();
        assert_eq!(c.bus.read32(k4::SIF_LAST_ID), 7);
    }

    /// Nested and not; busy and idle; queued counts 0, 1, 0x7f and (negative) 0x80, 0xff.
    #[test]
    fn sif_dma_kick_boundary() {
        run(a_sif_dma_kick, 0x003c_45e8, 300, &|c, r, _| {
            arm4(c);
            put8(c, SYNC + k4::Y_BUSY, pick(r, &[0, 0, 1]));
            put8(c, SYNC + k4::Y_QUEUED, pick(r, &[0, 1, 0x7f, 0x80, 0xff]));
            args(c, &[pick(r, &[0, 1, 5])]);
        });
    }

    /// Fill the 28 queue entries from a small set of keys (and sometimes leave them).
    fn queue_fixture(c: &mut Cpu, r: &mut Rng) -> u32 {
        const KEYS: [u32; 5] = [0x11, 0x22, 0x33, 0x44, 0x55];
        for i in 0..k4::Y_ENTRY_COUNT {
            let key = pick(r, &KEYS);
            put32(c, SYNC + k4::Y_ENTRIES + 0x10 * i, key);
        }
        if r.next_u32() % 3 == 0 {
            // The key sits at the very end (the last entry only).
            for i in 0..k4::Y_ENTRY_COUNT - 1 {
                put32(c, SYNC + k4::Y_ENTRIES + 0x10 * i, 0x99);
            }
        }
        put8(c, SYNC + k4::Y_QUEUED, pick(r, &[0, 1, 5, 28, 0x80, 0xff]));
        pick(r, &[0x11, 0x22, 0x55, 0x66, 0])
    }

    /// The key found (busy cleared, count dropped, entry freed, the kick) or not.
    #[test]
    fn sif_dma_complete_boundary() {
        run(a_sif_dma_complete, 0x003c_4918, 400, &|c, r, _| {
            arm4(c);
            let key = queue_fixture(c, r);
            put8(c, SYNC + k4::Y_BUSY, pick(r, &[0, 1]));
            args(c, &[key]);
        });
    }

    /// A scanline a round, `pc` put back after an event, the halt after 0x4000 rounds.
    #[test]
    fn wait_round_lets_a_scanline_pass() {
        use crate::waits::testing::{LINE, NEVER, watch};
        let mut c = crate::difftest::fresh();
        c.pc = 0x1234;
        let w = watch(
            &mut c,
            40_000,
            |_, _| {},
            |c| {
                let mut rounds = 0;
                for _ in 0..6 {
                    assert!(wait_round(c, &mut rounds, "stuck"));
                }
            },
        );
        assert_eq!(w.events, [(3 * LINE, 0x1234), (6 * LINE, 0x1234)]);
        assert_eq!((w.halts.len(), w.end.1), (0, 0x1234));
        c.pc = 0x1234;
        let w = watch(
            &mut c,
            NEVER,
            |_, _| {},
            |c| {
                let mut rounds = 0;
                while wait_round(c, &mut rounds, "stuck") {}
            },
        );
        assert_eq!(w.halts, [(0x4000 * LINE, 0x1234, "stuck".into())]);
        assert_eq!(w.end, (0x4000 * LINE, 0x1234));
    }
}
