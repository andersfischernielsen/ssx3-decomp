//! `misc_19` (misc), native (cluster n32, list `list-n32-misc-misc-19`):
//! `HUFF_DecodeStream` (0x002c76c0), the EA HUFF block decompressor.
//!
//! The compressed input and the output buffer are guest memory reached through `src`/`out`; all
//! decoder tables (the canonical delta/compare tables, the leapfrog code table and the bit-buffer
//! state) are private to the call and are Rust values. The old body's 8-bit fast lookup tables
//! and its bit-count/refill bookkeeping only choose between two equivalent decodes; the native
//! body reads the same big-endian bit stream with a standard MSB-first bit reader and decodes
//! every symbol through the canonical `cmptbl`/`deltatbl`/`codetable` path (code lengths up to 8
//! and beyond, including the clue byte). The trailing byte-delta (0x32fb) and double-delta
//! (0x34fb) passes stay in place over `out[0..ulen]`; any other magic returns the decoded length
//! unchanged.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, the guest stack frame and saved
//! registers (tables and spills lived there), the old quick-table registers/leftovers, event
//! back-edge checks inside loops (native code charges none, so a 60 Hz boundary fixture never
//! makes an event due), and malformed-stream stack-table overflows. Kernel services: none. The
//! function is a leaf (it calls nothing) and is installed in `TYPED`.

use crate::abi::{arg, arg64, ret, set_ret};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;

// --- Format constants. -------------------------------------------------------------------------

/// Magic values (first big-endian 16-bit word of the stream), after clearing the 0x100 header bit.
const MAGIC_RAW: u32 = 0x30fb;
const MAGIC_DELTA: u32 = 0x32fb;
const MAGIC_DOUBLE_DELTA: u32 = 0x34fb;

/// Header bit (`0x100`): three extra (stored-length) bytes precede the unpacked length.
const LONG_HEADER_FLAG: u32 = 0x100;
const LONG_HEADER_SKIP: u32 = 3;

/// Code-table levels: the format's per-length tables have 16 possible lengths (1..=16).
const MAX_LEVELS: usize = 16;
const TABLE_LEN: usize = MAX_LEVELS + 1;
/// The canonical alphabet is one byte wide.
const ALPHABET: usize = 256;
/// The compare table's forced-match sentinel at the highest code length.
const CMP_SENTINEL: u32 = 0xffff_ffff;

// --- Bit reader. -------------------------------------------------------------------------------

/// Standard MSB-first bit reader over guest RAM; `acc` keeps the next `nbits` low bits.
struct BitReader {
    pos: u32,
    acc: u64,
    nbits: u32,
}

impl BitReader {
    fn new(pos: u32) -> Self {
        Self {
            pos,
            acc: 0,
            nbits: 0,
        }
    }

    fn fill(&mut self, c: &mut Cpu, need: u32) {
        while self.nbits < need {
            let byte = c.bus.read8(self.pos) as u64;
            self.pos = self.pos.wrapping_add(1);
            self.acc = (self.acc << 8) | byte;
            self.nbits += 8;
        }
    }

    fn peek(&mut self, c: &mut Cpu, n: u32) -> u32 {
        self.fill(c, n);
        let shift = self.nbits - n;
        let mask = (1u64 << n) - 1;
        ((self.acc >> shift) & mask) as u32
    }

    fn skip(&mut self, n: u32) {
        self.nbits -= n;
        self.acc &= if self.nbits == 0 {
            0
        } else {
            (1u64 << self.nbits) - 1
        };
    }

    fn read(&mut self, c: &mut Cpu, n: u32) -> u32 {
        if n == 0 {
            return 0;
        }
        let value = self.peek(c, n);
        self.skip(n);
        value
    }

    /// `HUFF_GETNUM_76C0`: the variable-length unsigned code. A leading 1 selects the 3-bit
    /// short form (0..=3); otherwise a unary-ish prefix gives `n`, followed by `n` value bits,
    /// with the result biased by `1 << n - 4`. When `n > 16` the `n` value bits are read as
    /// `n - 16` high bits then 16 low bits (the old macro's split).
    fn getnum(&mut self, c: &mut Cpu) -> i32 {
        if self.peek(c, 1) == 1 {
            return self.read(c, 3) as i32 - 4;
        }
        let mut n = 2u32;
        if self.peek(c, 16) != 0 {
            loop {
                self.skip(1);
                n += 1;
                if self.peek(c, 1) == 1 {
                    break;
                }
            }
            self.skip(1);
        } else {
            loop {
                n += 1;
                if self.read(c, 1) == 1 {
                    break;
                }
            }
        }
        let value = if n > 16 {
            let high = self.read(c, n - 16);
            let low = self.read(c, 16);
            (low | (high << 16)).wrapping_add((1u32 << n) - 4)
        } else {
            self.read(c, n).wrapping_add((1u32 << n) - 4)
        };
        value as i32
    }
}

// --- HUFF_DecodeStream (0x002c76c0). ------------------------------------------------------------

/// `int HUFF_DecodeStream(src, out)` (0x002c76c0): decode one EA HUFF block from the guest
/// stream at `src` into the guest buffer at `out`, returning the 24-bit header length (`ulen`).
/// A null `src` returns 0 without reading. The header is `magic16`, optional 3-byte stored size
/// when bit 0x100 is set, a 24-bit unpacked length and the clue byte; the bit stream starts
/// immediately after. The table's counts are decoded with `getnum`, then the leapfrog code table
/// maps symbol indices to byte values. The main loop decodes canonical codes through
/// `deltatbl`/`cmptbl`/`codetable`; the clue code introduces a run of the previous output byte
/// (`getnum != 0`), the end marker (`getnum == 0`, bit 1) or an explicit byte (`getnum == 0`,
/// bit 0, next 8 bits). The magic (with bit 0x100 cleared) selects the delta post-pass
/// (`0x32fb`, running byte sum), the double-delta post-pass (`0x34fb`, twice running sum) or
/// no post-pass.
pub fn huff_decode_stream(c: &mut Cpu, src_full: u64, out: u32) -> u32 {
    if src_full == 0 {
        return 0;
    }
    let src = src_full as u32;
    let magic_word = ((c.bus.read8(src) as u32) << 8) | c.bus.read8(src.wrapping_add(1)) as u32;
    let mut header = src.wrapping_add(2);
    if magic_word & LONG_HEADER_FLAG != 0 {
        header = header.wrapping_add(LONG_HEADER_SKIP);
    }
    let ulen = ((c.bus.read8(header) as u32) << 16)
        | ((c.bus.read8(header.wrapping_add(1)) as u32) << 8)
        | c.bus.read8(header.wrapping_add(2)) as u32;
    let clue = c.bus.read8(header.wrapping_add(3));
    let magic = magic_word & !LONG_HEADER_FLAG;

    let mut bits = BitReader::new(header.wrapping_add(4));

    // Decode the per-length symbol counts, building the canonical delta and compare tables.
    let mut deltatbl = [0u32; TABLE_LEN];
    let mut cmptbl = [0u32; TABLE_LEN];
    let mut numchars = 0i32;
    let mut numbits = 1usize;
    let mut basecmp = 0u32;
    loop {
        basecmp = basecmp.wrapping_shl(1);
        deltatbl[numbits] = basecmp.wrapping_sub(numchars as u32);
        let bitnum = bits.getnum(c);
        numchars = numchars.wrapping_add(bitnum);
        basecmp = basecmp.wrapping_add(bitnum as u32);
        let cmp = if bitnum != 0 {
            basecmp.wrapping_shl((MAX_LEVELS - numbits) as u32) & 0xffff
        } else {
            0
        };
        cmptbl[numbits] = cmp;
        numbits += 1;
        if bitnum != 0 && cmp == 0 {
            break;
        }
        if numbits > MAX_LEVELS {
            // A valid stream ends at or before 16 code lengths; stop rather than leave the
            // table. (The old body would have run into its frame.)
            break;
        }
    }
    let mostbits = numbits - 1;
    cmptbl[mostbits] = CMP_SENTINEL;

    // Decode the leapfrog code table: each entry names the next byte value in output order.
    let mut leap = [false; ALPHABET];
    let mut codetable = [0u8; ALPHABET];
    let mut nextchar = 0xffu8;
    if numchars > 0 {
        let count = (numchars as usize).min(ALPHABET);
        for slot in codetable.iter_mut().take(count) {
            let mut leapdelta = bits.getnum(c) + 1;
            loop {
                nextchar = nextchar.wrapping_add(1);
                if !leap[nextchar as usize] {
                    leapdelta -= 1;
                }
                if leapdelta == 0 {
                    break;
                }
            }
            leap[nextchar as usize] = true;
            *slot = nextchar;
        }
    }

    // Main decode loop: canonical table lookup for every symbol.
    let mut qd = out;
    loop {
        let cmp16 = bits.peek(c, 16) & 0xffff;
        let mut n = 1usize;
        while n < MAX_LEVELS && cmp16 >= cmptbl[n] {
            n += 1;
        }
        let cmp = bits.read(c, n as u32);
        let index = cmp.wrapping_sub(deltatbl[n]) as usize;
        let code = codetable.get(index).copied().unwrap_or(0);
        if code != clue {
            c.bus.write8(qd, code);
            qd = qd.wrapping_add(1);
            continue;
        }
        let runlen = bits.getnum(c);
        if runlen != 0 {
            let previous = c.bus.read8(qd.wrapping_sub(1));
            let dest = qd.wrapping_add(runlen as u32);
            c.bus.write8(qd, previous);
            qd = qd.wrapping_add(1);
            while qd < dest {
                c.bus.write8(qd, previous);
                qd = qd.wrapping_add(1);
            }
            continue;
        }
        if bits.read(c, 1) != 0 {
            break;
        }
        let explicit = bits.read(c, 8) as u8;
        c.bus.write8(qd, explicit);
        qd = qd.wrapping_add(1);
    }

    // Post-pass selected by the magic.
    match magic {
        MAGIC_DELTA => {
            let mut acc = 0u32;
            let end = out.wrapping_add(ulen);
            let mut p = out;
            while p < end {
                acc = acc.wrapping_add(c.bus.read8(p) as u32);
                c.bus.write8(p, acc as u8);
                p = p.wrapping_add(1);
            }
        }
        MAGIC_DOUBLE_DELTA => {
            let mut first = 0u32;
            let mut second = 0u32;
            let end = out.wrapping_add(ulen);
            let mut p = out;
            while p < end {
                first = first.wrapping_add(c.bus.read8(p) as u32);
                second = second.wrapping_add(first);
                c.bus.write8(p, second as u8);
                p = p.wrapping_add(1);
            }
        }
        MAGIC_RAW => {}
        _ => {}
    }
    ulen
}

// --- Adapter. ----------------------------------------------------------------------------------

fn a_huff_decode_stream(c: &mut Cpu) {
    let v = huff_decode_stream(c, arg64(c, 0), arg(c, 1));
    set_ret(c, v);
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x002c_76c0, a_huff_decode_stream, "HUFF_DecodeStream")];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::DATA;
    use crate::difftest::fakes::{self, boundary_mapped, kernel_map};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row `misc_19`).
    const GATE: u32 = DATA + 0x4a30;
    const MAGIC: u32 = 0x5e32_0034;

    /// The private fixture range (`DATA + 0x174_0000 .. DATA + 0x178_0000`).
    const FX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FX + 0x3_ff00;
    const IN: u32 = FX + 0x3_0000;
    const OUT: u32 = FX + 0x1_000;

    // Valid streams built by `build_streams.py` (the old generated twin and this body decode
    // every one to the same bytes and length; the generator includes 16 zero pad bytes).
    const RAW_SHORT_QUICK: &[u8] = &[
        0x30, 0xfb, 0x00, 0x00, 0x12, 0x00, 0xd0, 0x22, 0x7f, 0xfb, 0xa1, 0x09, 0x92, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    const LONG_DELTA_LEN9: &[u8] = &[
        0x33, 0xfb, 0x12, 0x34, 0x56, 0x00, 0x00, 0x0a, 0xaa, 0xb6, 0xdb, 0x6d, 0xc5, 0x4a, 0x14,
        0x28, 0x50, 0xa1, 0x42, 0x85, 0x0a, 0x2f, 0xf7, 0xfb, 0xfe, 0x8f, 0xfc, 0x2d, 0xef, 0xfc,
        0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00,
    ];
    const SHORT_DOUBLE_LEN9: &[u8] = &[
        0x34, 0xfb, 0x00, 0x00, 0x0a, 0x11, 0xb6, 0xdb, 0x6d, 0xc5, 0x4a, 0x14, 0x28, 0x50, 0xa1,
        0x42, 0x85, 0x0a, 0x5b, 0xbf, 0xe4, 0x21, 0x6f, 0xfc, 0x90, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    const DELTA_EMPTY: &[u8] = &[
        0x32, 0xfb, 0x00, 0x00, 0x00, 0x00, 0xd0, 0x22, 0x24, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    const DOUBLE_EMPTY: &[u8] = &[
        0x34, 0xfb, 0x00, 0x00, 0x00, 0x00, 0xd0, 0x22, 0x24, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    const LONG_RAW: &[u8] = &[
        0x31, 0xfb, 0xaa, 0xbb, 0xcc, 0x00, 0x00, 0x02, 0x00, 0xd0, 0x22, 0x55, 0x20, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    const FULL256_LEN8: &[u8] = &[
        0x30, 0xfb, 0x00, 0x00, 0x0e, 0xff, 0x92, 0x49, 0x20, 0x10, 0x49, 0x24, 0x92, 0x49, 0x24,
        0x92, 0x49, 0x24, 0x92, 0x49, 0x24, 0x92, 0x49, 0x24, 0x92, 0x49, 0x24, 0x92, 0x49, 0x24,
        0x92, 0x49, 0x24, 0x92, 0x49, 0x24, 0x92, 0x49, 0x24, 0x92, 0x49, 0x24, 0x92, 0x49, 0x24,
        0x92, 0x49, 0x24, 0x92, 0x49, 0x24, 0x92, 0x49, 0x24, 0x92, 0x49, 0x24, 0x92, 0x49, 0x24,
        0x92, 0x49, 0x24, 0x92, 0x49, 0x24, 0x92, 0x49, 0x24, 0x92, 0x49, 0x24, 0x92, 0x49, 0x24,
        0x92, 0x49, 0x24, 0x92, 0x49, 0x24, 0x92, 0x49, 0x24, 0x92, 0x49, 0x24, 0x92, 0x49, 0x24,
        0x92, 0x49, 0x24, 0x92, 0x49, 0x24, 0x92, 0x49, 0x24, 0x92, 0x49, 0x24, 0x92, 0x49, 0x24,
        0x92, 0x49, 0x24, 0x92, 0x40, 0x00, 0x10, 0x20, 0x34, 0x08, 0x0f, 0xef, 0xf4, 0xff, 0xc4,
        0x03, 0xff, 0xfc, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    const LEAP_GAP253: &[u8] = &[
        0x30, 0xfb, 0x00, 0x00, 0x06, 0x00, 0xd0, 0x08, 0x06, 0x42, 0x40, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    const RUN_131068: &[u8] = &[
        0x30, 0xfb, 0x01, 0xff, 0xfd, 0x00, 0xd0, 0x22, 0x40, 0x00, 0x20, 0x00, 0x04, 0x80, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    const SHORT_DELTA_RUN: &[u8] = &[
        0x32, 0xfb, 0x00, 0x00, 0x09, 0x00, 0xd0, 0x22, 0x64, 0xa1, 0xfa, 0x90, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    const RAW_LONG_LEN9: &[u8] = &[
        0x31, 0xfb, 0x01, 0x02, 0x03, 0x00, 0x00, 0x0a, 0xaa, 0xb6, 0xdb, 0x6d, 0xc5, 0x4a, 0x14,
        0x28, 0x50, 0xa1, 0x42, 0x85, 0x0a, 0x2f, 0xf7, 0xfb, 0xfe, 0x8f, 0xfc, 0x2d, 0xef, 0xfc,
        0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00,
    ];
    const DELTA_LONG_CLUE1: &[u8] = &[
        0x33, 0xfb, 0xde, 0xad, 0xbe, 0x00, 0x00, 0x0a, 0x11, 0xb6, 0xdb, 0x6d, 0xc5, 0x4a, 0x14,
        0x28, 0x50, 0xa1, 0x42, 0x85, 0x0a, 0x5b, 0xbf, 0xe4, 0x21, 0x6f, 0xfc, 0x90, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    const DOUBLE_LONG_LEN9: &[u8] = &[
        0x35, 0xfb, 0x00, 0xff, 0x00, 0x00, 0x00, 0x0a, 0xaa, 0xb6, 0xdb, 0x6d, 0xc5, 0x4a, 0x14,
        0x28, 0x50, 0xa1, 0x42, 0x85, 0x0a, 0x2f, 0xf7, 0xfb, 0xfe, 0x8f, 0xfc, 0x2d, 0xef, 0xfc,
        0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00,
    ];

    const STREAMS: &[&[u8]] = &[
        RAW_SHORT_QUICK,
        LONG_DELTA_LEN9,
        SHORT_DOUBLE_LEN9,
        DELTA_EMPTY,
        DOUBLE_EMPTY,
        LONG_RAW,
        FULL256_LEN8,
        LEAP_GAP253,
        RUN_131068,
        SHORT_DELTA_RUN,
        RAW_LONG_LEN9,
        DELTA_LONG_CLUE1,
        DOUBLE_LONG_LEN9,
    ];

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) {
        let _ = fakes::machine(c, seed, entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write32(GATE, MAGIC);
    }

    fn old_huff_decode_stream(c: &mut Cpu) {
        ssx3_ee::s08::f_002c76c0__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_huff_decode_stream(c: &mut Cpu) {
        a_huff_decode_stream(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// Branches reached by the fixture: null source; short and long headers (with non-zero
    /// skipped bytes); raw/delta/double-delta magic incl. empty post-pass loops; per-length
    /// table build with zero and nonzero counts, full 256-symbol length-8 alphabet, 1..9 code
    /// lengths including 16-bit scan codes and clue lengths both <=8 (quick marker) and >8;
    /// leapfrog gap (GETNUM `n = 8`) and the `n = 17` (>16) run-length split (131068-byte run);
    /// quick-path literal chains, 16-bit literal with and without refill, clue with refill,
    /// clue run fill, explicit byte, end marker. Not reached: the GETNUM top-16-zero slow loop
    /// (`n >= 19`, which decodes a value >= 524284: a run longer than the private fixture range
    /// or a malformed table count/leapdelta), negative run lengths, malformed table overflows,
    /// and event back-edge checks (no cycles due at 60 Hz).
    #[test]
    fn huff_decode_stream_boundary() {
        const ENTRY: u32 = 0x002c_76c0;
        boundary_mapped(
            old_huff_decode_stream,
            new_huff_decode_stream,
            64,
            &|c, seed| {
                prepare(c, seed, ENTRY);
                if seed % 16 == 15 {
                    // Null source: returns 0 without reading.
                    c.g[A0][0] = 0;
                    c.g[A1][0] = sx(OUT);
                    return;
                }
                let stream = STREAMS[(seed as usize) % STREAMS.len()];
                let input = IN.wrapping_add((seed % 4) * 0x100);
                let out = OUT.wrapping_add(((seed / 4) % 2) * 0x100);
                for (i, byte) in stream.iter().enumerate() {
                    c.bus.write8(input.wrapping_add(i as u32), *byte);
                }
                c.g[A0][0] = (input as u64) | ((seed as u64 & 3) << 34);
                c.g[A1][0] = sx(out);
            },
            kernel_map,
            &[],
        );
    }
}
