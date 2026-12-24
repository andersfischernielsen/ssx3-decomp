//! `src/world/wscriptcache.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::guest;

use crate::call::Frame;

use crate::guest::Addr;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;

use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (direct calls, same shard or cross-shard through the table).

pub(crate) mod callee {

    pub(crate) use crate::game::ai::rider::callee::MPEG2_GET_BITS;
}

/// `gp`-relative globals used here.
pub(crate) mod g {}

/// Addresses the generator emitted as `call_indirect` (outside the shard's
/// own direct-call set, so no readable alias is needed here).
pub(crate) mod addr {}

/// `GetHashValue32` (0x317670) and the UI object lookups, which the generator
/// emitted as cross-shard `call_indirect`s.
pub(crate) mod table_callee {}

// ---------------------------------------------------------------------------
// WScript cache.

// ---------------------------------------------------------------------------
// App / game module globals.

// ---------------------------------------------------------------------------
// WScript cache accessors.

// ---------------------------------------------------------------------------
// AV subtitle / RCMP codec.

// ---------------------------------------------------------------------------
// SONY codec frame queues.

// ---------------------------------------------------------------------------
// MPEG2 bit reader.

// ---------------------------------------------------------------------------
// SHP (image format) helpers.

// ---------------------------------------------------------------------------
// SHP swizzle address helpers.

// ---------------------------------------------------------------------------
// AV player / audio wrappers.

// ---------------------------------------------------------------------------
// DXT colour block.

// ---------------------------------------------------------------------------
// MPEG2 bitstream init / read.

// ---------------------------------------------------------------------------
// MPEG-2 decoder wrappers (s13): the codec is the object at `decoder + 0x14`

// ---------------------------------------------------------------------------
// AV player.

// ---------------------------------------------------------------------------
// Codec / effects.

// ---------------------------------------------------------------------------
// Texture / SHP.

// ------------------------------------------------ tWScriptCache_GetObjectSlot

// ---------------------------------------------------------------------------
// tWScriptCache_Relocate.

// ---------------------------------------------------------------------------
// SHP image headers.
//
// An SHP image starts with a 16-byte header: the format byte at +0 (low
// seven bits the pixel format, bit 7 set when the pixels are RefPack
// compressed), the offset of the next block in the chain in the upper 24
// bits of the word at +0, the width (+4) and height (+6) as halves, and a
// flags word at +0xc (bits 28-31 the last mip level, bit 13 set when the
// pixels are swizzled, bit 12 when the pixel data lives at the offset
// stored at +0x10 instead of right after the header). Other blocks of a
// chain ("o", "i", "p", "|") have their own formats.

pub(crate) mod shp_header {}

/// `void MPEG2_picture_coding_extension(void)` (0x3b20b8): parse the
/// picture coding extension (f-codes, intra/predictive vectors, divisibility
/// flags, qscale type, intra-VLC, alternate scan) into the decoder globals.
pub fn mpeg2_picture_coding_extension(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 68;
        let frame = Frame::open(c, 0x30);
        c.g[A0][0] = 0x4;
        frame.save(c, S0, 0x20);
        frame.save(c, S1, 0x10);
        frame.save_ra(c, 0);
        c.g[S1][0] = 0x51_0000;
        callee::MPEG2_GET_BITS.call(c, 0x003b_20d4)?;
        c.g[S0][0] = 0x51_0000;
        c.g[A0][0] = 0x4;
        Addr((c.g[S0][0] as u32).wrapping_sub(0x6a90)).sw(c, c.g[V0][0]);
        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x6a90));
        callee::MPEG2_GET_BITS.call(c, 0x003b_20e8)?;
        c.g[A0][0] = 0x4;
        Addr((c.g[S0][0] as u32).wrapping_add(0x4)).sw(c, c.g[V0][0]);
        callee::MPEG2_GET_BITS.call(c, 0x003b_20f4)?;
        c.g[A0][0] = 0x4;
        Addr((c.g[S0][0] as u32).wrapping_add(0x8)).sw(c, c.g[V0][0]);
        callee::MPEG2_GET_BITS.call(c, 0x003b_2100)?;
        c.g[A0][0] = 0x2;
        Addr((c.g[S0][0] as u32).wrapping_add(0xc)).sw(c, c.g[V0][0]);
        callee::MPEG2_GET_BITS.call(c, 0x003b_210c)?;
        c.g[V1][0] = 0x51_0000;
        c.g[A0][0] = 0x2;
        Addr((c.g[V1][0] as u32).wrapping_sub(0x6a80)).sw(c, c.g[V0][0]);
        callee::MPEG2_GET_BITS.call(c, 0x003b_211c)?;
        c.g[V1][0] = 0x51_0000;
        c.g[A0][0] = 0x1;
        Addr((c.g[V1][0] as u32).wrapping_sub(0x6a7c)).sw(c, c.g[V0][0]);
        callee::MPEG2_GET_BITS.call(c, 0x003b_212c)?;
        c.g[V1][0] = 0x51_0000;
        c.g[A0][0] = 0x1;
        Addr((c.g[V1][0] as u32).wrapping_sub(0x6a78)).sw(c, c.g[V0][0]);
        callee::MPEG2_GET_BITS.call(c, 0x003b_213c)?;
        c.g[V1][0] = 0x51_0000;
        c.g[A0][0] = 0x1;
        Addr((c.g[V1][0] as u32).wrapping_sub(0x6a74)).sw(c, c.g[V0][0]);
        callee::MPEG2_GET_BITS.call(c, 0x003b_214c)?;
        c.g[V1][0] = 0x51_0000;
        c.g[A0][0] = 0x1;
        Addr((c.g[V1][0] as u32).wrapping_sub(0x6a70)).sw(c, c.g[V0][0]);
        callee::MPEG2_GET_BITS.call(c, 0x003b_215c)?;
        c.g[V1][0] = Addr((c.g[S1][0] as u32).wrapping_sub(0x5f78)).lw(c);
        c.g[A0][0] = 0x1;
        Addr((c.g[V1][0] as u32).wrapping_add(0x428)).sw(c, c.g[V0][0]);
        callee::MPEG2_GET_BITS.call(c, 0x003b_216c)?;
        c.g[V1][0] = 0x51_0000;
        c.g[A0][0] = 0x1;
        Addr((c.g[V1][0] as u32).wrapping_sub(0x6a6c)).sw(c, c.g[V0][0]);
        callee::MPEG2_GET_BITS.call(c, 0x003b_217c)?;
        c.g[V1][0] = Addr((c.g[S1][0] as u32).wrapping_sub(0x5f78)).lw(c);
        c.g[A0][0] = 0x1;
        Addr((c.g[V1][0] as u32).wrapping_add(0x42c)).sw(c, c.g[V0][0]);
        callee::MPEG2_GET_BITS.call(c, 0x003b_218c)?;
        c.g[V1][0] = 0x51_0000;
        c.g[A0][0] = 0x1;
        Addr((c.g[V1][0] as u32).wrapping_sub(0x6a68)).sw(c, c.g[V0][0]);
        callee::MPEG2_GET_BITS.call(c, 0x003b_219c)?;
        c.g[V1][0] = 0x51_0000;
        c.g[A0][0] = 0x1;
        Addr((c.g[V1][0] as u32).wrapping_sub(0x6a64)).sw(c, c.g[V0][0]);
        callee::MPEG2_GET_BITS.call(c, 0x003b_21ac)?;
        c.g[V1][0] = 0x51_0000;
        c.g[A0][0] = 0x1;
        Addr((c.g[V1][0] as u32).wrapping_sub(0x6a60)).sw(c, c.g[V0][0]);
        callee::MPEG2_GET_BITS.call(c, 0x003b_21bc)?;
        c.g[V1][0] = 0x51_0000;
        Addr((c.g[V1][0] as u32).wrapping_sub(0x6a5c)).sw(c, c.g[V0][0]);
        if c.g[V0][0] != 0 {
            c.cycles += 20;
            c.g[A0][0] = 0x1;
            callee::MPEG2_GET_BITS.call(c, 0x003b_21d0)?;
            c.g[V1][0] = 0x51_0000;
            c.g[A0][0] = 0x3;
            Addr((c.g[V1][0] as u32).wrapping_sub(0x6a58)).sw(c, c.g[V0][0]);
            callee::MPEG2_GET_BITS.call(c, 0x003b_21e0)?;
            c.g[V1][0] = 0x51_0000;
            c.g[A0][0] = 0x1;
            Addr((c.g[V1][0] as u32).wrapping_sub(0x6a54)).sw(c, c.g[V0][0]);
            callee::MPEG2_GET_BITS.call(c, 0x003b_21f0)?;
            c.g[V1][0] = 0x51_0000;
            c.g[A0][0] = 0x7;
            Addr((c.g[V1][0] as u32).wrapping_sub(0x6a50)).sw(c, c.g[V0][0]);
            callee::MPEG2_GET_BITS.call(c, 0x003b_2200)?;
            c.g[V1][0] = 0x51_0000;
            c.g[A0][0] = 0x8;
            Addr((c.g[V1][0] as u32).wrapping_sub(0x6a4c)).sw(c, c.g[V0][0]);
            callee::MPEG2_GET_BITS.call(c, 0x003b_2210)?;
            c.g[V1][0] = 0x51_0000;
            Addr((c.g[V1][0] as u32).wrapping_sub(0x6a48)).sw(c, c.g[V0][0]);
        }
        c.cycles += 5;
        frame.restore(c, S0, 0x20);
        frame.restore(c, S1, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

#[cfg(test)]
pub(crate) mod tests {

    use super::*;
    use crate::difftest::check;

    use crate::difftest::events::driven;

    use crate::difftest::fakes;

    use crate::difftest::fakes::machine;

    use crate::difftest::scramble;

    use crate::difftest::Rng;
    use crate::difftest::DATA;

    use ssx3_ee as ee;

    // ------------------------------------------------------ AV player/audio

    // -----------------------------------------------------------------------
    // RCMP_IsMpegChunkTag.

    driven!(gen_chunk_tag, ssx3_ee::s13::f_003b11f0__generated);

    // ---------------------------------------------------------------- MPEG-2

    // -----------------------------------------------------------------------
    // 0x3acc90 tWScriptCache_Free.

    // ------------------------------------------------------------- AV player

    // ------------------------------------------------------------- codec

    // ------------------------------------------------------- script engine

    // -----------------------------------------------------------------------
    // World and game states.

    // ------------------------------------------------ tWScriptCache_GetObjectSlot

    // ------------------------------------------------ tWScriptCache_Relocate

    use crate::difftest::elf_image;

    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    driven!(gen_shp_calc_image_size, ee::s13::f_003b2558__generated);

    driven!(gen_shp_init_header, ee::s13::f_003b27c8__generated);

    driven!(
        gen_shp_decode_dxt_alpha_block,
        ee::s13::f_003b2b90__generated
    );

    driven!(gen_shp_dxt_alpha_is_opaque, ee::s13::f_003b3308__generated);

    driven!(gen_shp_decode_dxt, ee::s13::f_003b33b0__generated);

    driven!(gen_shp_find_long_name, ee::s13::f_003b3a10__generated);

    driven!(gen_shp_calc_pixel_data_size, ee::s13::f_003b3a50__generated);

    driven!(gen_shp_find_info_data, ee::s13::f_003b3d40__generated);

    driven!(gen_shp_get_pixel_ptr, ee::s13::f_003b4010__generated);

    driven!(gen_shp_calc_total_size, ee::s13::f_003b4478__generated);

    driven!(gen_shp_relocate, ee::s13::f_003b4540__generated);

    driven!(gen_shp_unpack, ee::s13::f_003b3578__generated);

    /// Int-field fixture: the pointer, length and output words plus the
    /// 16-byte head scratch.
    pub(crate) const AVINT_PP: u32 = DATA + 0x1410;

    pub(crate) const AVINT_PLEN: u32 = DATA + 0x1414;

    pub(crate) const AVINT_OUT: u32 = DATA + 0x1418;

    pub(crate) const AVINT_STR: u32 = DATA + 0x1420;

    pub(crate) fn av_int_setup(c: &mut Cpu, seed: u32) {
        // `seed % 4`: 0 empty (returns 0, output untouched), 1 delimiter
        // mid-string (restore + value), 2 delimiter first (empty head,
        // returns 0), 3 digits-or-nothing to the end. A short length stops
        // the scan before the delimiter.
        machine(c, seed, 0x3af5_60, 0);
        for i in 0..8 {
            c.bus.write32(AVINT_STR + 4 * i, 0xdead_beef);
        }
        c.bus.write32(AVINT_PP, AVINT_STR);
        c.bus.write32(AVINT_OUT, 0xdead_beef);
        let (text, len): (&[u8], u32) = match seed % 4 {
            0 => (b"", 0),
            1 => (b"12\n34", 5),
            2 => (b"\n789", 4),
            _ => match seed / 4 % 3 {
                0 => (b"456", 3),
                1 => (b"-12", 3),
                _ => (b"abc", 3),
            },
        };
        for (i, &b) in text.iter().enumerate() {
            c.bus.write8(AVINT_STR + i as u32, b);
        }
        c.bus.write8(AVINT_STR + text.len() as u32, 0);
        let len = if seed % 4 == 1 && seed / 16 % 2 == 0 {
            2
        } else {
            len
        };
        c.bus.write32(AVINT_PLEN, 0xdead_beef);
        c.bus.write32(AVINT_PLEN, len);
        c.g[A0][0] = AVINT_PP as u64;
        c.g[A1][0] = AVINT_PLEN as u64;
        c.g[A2][0] = AVINT_OUT as u64;
    }

    /// Justify fixture: the game-fixed name/value tables plus subject and
    /// dictionary scratch.
    pub(crate) const AVJUSTIFY_NAMES: u32 = 0x0049_5290;

    pub(crate) const AVJUSTIFY_VALS: u32 = 0x0049_52a8;

    pub(crate) const AVJUSTIFY_S: u32 = DATA + 0x1410;

    pub(crate) const AVJUSTIFY_DICT: u32 = DATA + 0x1500;

    pub(crate) const AVJUSTIFY_CTYPE: u32 = 0x0049_9c81;

    pub(crate) fn av_justify_setup(c: &mut Cpu, seed: u32) {
        // `seed % 6`: 0 empty (miss), 1 exact (first entry), 2 case-folded
        // (second entry), 3 tabbed (miss + restore), 4 CR (fourth entry +
        // restore), 5 unknown (miss, no restore).
        machine(c, seed, 0x3af4_28, 0);
        for ch in b'A'..=b'Z' {
            c.bus.write8(AVJUSTIFY_CTYPE + ch as u32, 1);
        }
        const WORDS: [&[u8]; 5] = [b"left", b"right", b"center", b"top", b"up"];
        const VALS: [u32; 5] = [10, 20, 30, 40, 50];
        for (i, w) in WORDS.iter().enumerate() {
            let at = AVJUSTIFY_DICT + i as u32 * 0x10;
            for (j, &b) in w.iter().enumerate() {
                c.bus.write8(at + j as u32, b);
            }
            c.bus.write8(at + w.len() as u32, 0);
            c.bus.write32(AVJUSTIFY_NAMES + 4 * i as u32, at);
            c.bus.write32(AVJUSTIFY_VALS + 4 * i as u32, VALS[i]);
        }
        for i in 0..8 {
            c.bus.write32(AVJUSTIFY_S + 4 * i, 0xdead_beef);
        }
        let (text, len): (&[u8], u32) = match seed % 6 {
            0 => (b"", 0),
            1 => (b"left", 4),
            2 => (b"RIGHT", 5),
            3 => (b"cen\tter", 7),
            4 => (b"top\r", 4),
            _ => (b"zzz", 3),
        };
        for (i, &b) in text.iter().enumerate() {
            c.bus.write8(AVJUSTIFY_S + i as u32, b);
        }
        c.bus.write8(AVJUSTIFY_S + text.len() as u32, 0);
        c.pc = 0x003a_f428;
        c.g[A0][0] = AVJUSTIFY_S as u64;
        c.g[A1][0] = len as u64;
    }

    #[test]
    fn av_parse_justify_paths() {
        // One total per arm (seed % 6): empty 182, exact 210, case-folded
        // 281, tabbed 348, CR 304, unknown 284. Inputs are fixed per arm,
        // so the `AV_StrICmp` costs are stable.
        require_paths(
            ee::s13::f_003af428__generated,
            200,
            &[182, 210, 281, 348, 304, 284],
            &av_justify_setup,
        );
    }

    /// Token fixture: subject/pointer/length/output words, the word and
    /// length lists, and dictionary scratch.
    pub(crate) const AVTOKEN_PS: u32 = DATA + 0x1410;

    pub(crate) const AVTOKEN_PLEN: u32 = DATA + 0x1414;

    pub(crate) const AVTOKEN_OUT: u32 = DATA + 0x1418;

    pub(crate) const AVTOKEN_WORDS: u32 = DATA + 0x1420;

    pub(crate) const AVTOKEN_LENS: u32 = DATA + 0x1430;

    pub(crate) const AVTOKEN_S: u32 = DATA + 0x1440;

    pub(crate) const AVTOKEN_DICT: u32 = DATA + 0x1500;

    pub(crate) const AVTOKEN_CTYPE: u32 = 0x0049_9c81;

    pub(crate) fn av_find_token_setup(c: &mut Cpu, seed: u32) {
        // `seed % 7`: 0 null subject, 1 empty remainder, 2 match at (0,0),
        // 3 empty-word match, 4 match at (3,1), 5 leading whitespace, 6 no
        // match (with and without words).
        machine(c, seed, 0x3af6_70, 0);
        for ch in [0x20u32, 0x09, 0x0a, 0x0d] {
            c.bus.write8(AVTOKEN_CTYPE + ch, 8);
        }
        for ch in b'A'..=b'Z' {
            c.bus.write8(AVTOKEN_CTYPE + ch as u32, 1);
        }
        const WORDS: [&[u8]; 3] = [b"alpha", b"beta", b""];
        for (i, w) in WORDS.iter().enumerate() {
            let at = AVTOKEN_DICT + i as u32 * 0x10;
            for (j, &b) in w.iter().enumerate() {
                c.bus.write8(at + j as u32, b);
            }
            c.bus.write8(at + w.len() as u32, 0);
            c.bus.write32(AVTOKEN_WORDS + 4 * i as u32, at);
            c.bus.write32(AVTOKEN_LENS + 4 * i as u32, w.len() as u32);
        }
        for i in 0..8 {
            c.bus.write32(AVTOKEN_S + 4 * i, 0xdead_beef);
        }
        let (text, len, nwords): (Option<&[u8]>, u32, u32) = match seed % 7 {
            0 => (None, 0, 3),
            1 => (Some(b""), 0, 2),
            2 => (Some(b"alpha rest"), 10, 3),
            3 => (Some(b"zz beta"), 7, 3),
            4 => (Some(b"zz beta"), 7, 2),
            5 => (Some(b"  alpha"), 7, 3),
            _ => (Some(b"zzz"), 3, if seed / 7 % 2 == 0 { 2 } else { 0 }),
        };
        if let Some(text) = text {
            for (i, &b) in text.iter().enumerate() {
                c.bus.write8(AVTOKEN_S + i as u32, b);
            }
            c.bus.write8(AVTOKEN_S + text.len() as u32, 0);
            c.bus.write32(AVTOKEN_PS, AVTOKEN_S);
        } else {
            c.bus.write32(AVTOKEN_PS, 0);
        }
        c.bus.write32(AVTOKEN_PLEN, 0xdead_beef);
        c.bus.write32(AVTOKEN_PLEN, len);
        c.bus.write32(AVTOKEN_OUT, 0xdead_beef);
        c.pc = 0x003a_f670;
        c.g[A0][0] = AVTOKEN_PS as u64;
        c.g[A1][0] = AVTOKEN_PLEN as u64;
        c.g[A2][0] = AVTOKEN_WORDS as u64;
        c.g[A3][0] = AVTOKEN_LENS as u64;
        c.g[T0][0] = nwords as u64;
        c.g[T1][0] = AVTOKEN_OUT as u64;
    }

    #[test]
    fn av_find_token_paths() {
        // One total per arm (seed % 7): null 32, empty 47, match-(0,0) 143,
        // empty-word 112, match-(3,1) 292, whitespace 163, no-match 201
        // (two words) or 75 (no words). Inputs are fixed per arm, so the
        // `AV_SkipWhitespace` costs are stable.
        require_paths(
            ee::s13::f_003af670__generated,
            200,
            &[32, 47, 143, 112, 292, 163, 201, 75],
            &av_find_token_setup,
        );
    }

    #[test]
    fn av_parse_int_field_paths() {
        // Arm totals, one per branch shape (the "456"/"abc" coincidence is
        // real: `strtol` costs the same digits-or-nothing run; RAM differs).
        require_paths(
            ee::s13::f_003af560__generated,
            200,
            &[411, 425, 431, 442, 440, 461],
            &av_int_setup,
        );
    }

    use crate::difftest::require_paths;

    // ---------- PS2_SONY_CODEC_INTERNAL_Open ----------

    driven!(dtor_gen, ee::s13::f_003b09a0__generated);

    driven!(dtor_edge2_gen, ee::s13::f_003b09a0__generated);

    /// Bitstream fixture shared by the MPEG2 header/extension ports: the
    /// hardware bit-buffer struct lives at `DATA + 0x1000` (byte pointer to
    /// `DATA + 0x2000`, buffered word + valid-bit count planted by the
    /// caller), the globals the parsers store to (`0x509400..0x510000`) and
    /// the quant-table bytes they load (`0x44c200..0x44c300`) are prefilled
    /// with distinctive non-zero patterns.
    pub(crate) fn mpeg2_bitstream_setup(c: &mut Cpu, seed: u32) {
        let mut r = Rng(0x003b_0000 ^ (seed as u64).wrapping_mul(0x9e37_79b9));
        scramble(c, &mut r);
        let mut w = 0x509400u32;
        while w < 0x510000 {
            c.bus.write32(w, 0xa5a5_0000 | (w & 0xffff));
            w += 4;
        }
        let mut b = 0x44c200u32;
        let mut k = seed.wrapping_mul(0x85eb_ca6b).wrapping_add(0xc2b2_ae35);
        while b < 0x44c300 {
            k = k.wrapping_mul(0x85eb_ca6b).wrapping_add(0xc2b2_ae35);
            c.bus.write8(b, ((k >> 13) as u8) | 0x11);
            b += 1;
        }
        c.bus.write32(DATA + 0x1000, DATA + 0x2000);
        c.bus
            .write32(DATA + 0x1004, 0x1234_5678 ^ seed.wrapping_mul(0x1f3b_52d5));
        c.bus.write32(DATA + 0x1008, 0x100);
        c.bus.write32(0x51_0000 - 0x5f78, DATA + 0x1000);
        get_bits_spy_on(c);
    }

    /// Gate word of the `MPEG2_Get_Bits` spy ([`get_bits_spy_on`]); the
    /// call count follows it, the log starts at `+0x10`.
    pub(crate) const GET_BITS_SPY: u32 = 0x0098_0000;
    const GET_BITS_SPY_MAGIC: u32 = 0x5350_5931;
    static GET_BITS_SPY_PREV: AtomicUsize = AtomicUsize::new(0);

    fn get_bits_spy(c: &mut Cpu) {
        if c.bus.read32(GET_BITS_SPY) == GET_BITS_SPY_MAGIC {
            let n = c.bus.read32(GET_BITS_SPY + 4);
            let p = GET_BITS_SPY + 0x10 + (n % 0x1000) * 0x18;
            for (i, r) in [S0, S1, S2, SP, RA, A0].into_iter().enumerate() {
                c.bus.write32(p + 4 * i as u32, c.g[r][0] as u32);
            }
            c.bus.write32(GET_BITS_SPY + 4, n + 1);
        }
        fakes::fall_back(c, &GET_BITS_SPY_PREV, ee::s13::f_003b1300__generated)
    }

    /// Log `s0`-`s2`, `sp`, `ra` and `a0` at every `MPEG2_Get_Bits` entry
    /// (then run the real body), so a register the callee saves on its
    /// stack is compared at each call even when a later call overwrites
    /// that stack word with the same value on both sides.
    pub(crate) fn get_bits_spy_on(c: &mut Cpu) {
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003B1300),
            get_bits_spy,
            &GET_BITS_SPY_PREV,
        );
        c.bus.write32(GET_BITS_SPY, GET_BITS_SPY_MAGIC);
    }

    /// Stream-driven fixture: the whole stream is the byte list (MSB-first),
    /// with the first 4 bytes preloaded as the buffered word and the valid
    /// count at 32, so the first start-code scan starts byte-aligned. The
    /// decoder struct past the bit buffer (the matrices at `+0x10..+0x410`
    /// and the flags after them) is prefilled distinctive non-zero, and the
    /// game image supplies the zigzag and default-matrix tables.
    pub(crate) fn mpeg2_stream_setup(c: &mut Cpu, seed: u32, bytes: &[u8]) {
        mpeg2_bitstream_setup(c, seed);
        assert!(bytes.len() >= 4);
        let mut w = 0u32;
        for i in 0..4 {
            w = (w << 8) | bytes[i] as u32;
        }
        c.bus.write32(DATA + 0x1004, w);
        c.bus.write32(DATA + 0x1008, 32);
        for (i, b) in bytes.iter().enumerate().skip(4) {
            c.bus.write8(DATA + 0x2000 + (i - 4) as u32, *b);
        }
        let mut o = 0x1010u32;
        while o < 0x1800 {
            c.bus.write32(DATA + o, 0x5a5a_0000 | o);
            o += 4;
        }
        mpeg2_game_tables(c);
    }

    /// The real game tables the header parsers read (zigzag scan at
    /// `0x44c218`, default intra matrix at `0x44c298`), over the
    /// distinctive fill of [`mpeg2_bitstream_setup`].
    pub(crate) fn mpeg2_game_tables(c: &mut Cpu) {
        let keep: Vec<u32> = (0x509400u32..0x510000)
            .step_by(4)
            .map(|w| c.bus.read32(w))
            .collect();
        elf_image(c);
        for (i, w) in (0x509400u32..0x510000).step_by(4).enumerate() {
            c.bus.write32(w, keep[i]);
        }
    }

    /// Refill rows for the header leaves: a seed-hashed stream (MSB first)
    /// with `count` valid bits in the buffered word and the bits past them
    /// zero, so `MPEG2_Flush_Buffer` refills inside the leaf and leaves the
    /// buffered word in `A0`. `fill` replaces every stream byte when given
    /// (`0x00`/`0xff` steer the leaves' flag arms).
    pub(crate) fn mpeg2_refill_setup(c: &mut Cpu, seed: u32, count: u32, fill: Option<u8>) {
        assert!((25..=32).contains(&count));
        let mut r = Rng((0x003b_1290 ^ (seed as u64).wrapping_mul(0x9e37_79b9)) | 1);
        let bytes: Vec<u8> = (0..48)
            .map(|_| fill.unwrap_or_else(|| r.next_u32() as u8))
            .collect();
        mpeg2_stream_setup(c, seed, &bytes);
        let w = c.bus.read32(DATA + 0x1004);
        c.bus
            .write32(DATA + 0x1004, w & (u64::MAX << (32 - count)) as u32);
        c.bus.write32(DATA + 0x1008, count);
    }

    /// Every row of `setup` refills in `generated`: the byte pointer at
    /// `DATA + 0x1000` ends past the stream start.
    pub(crate) fn require_refill(
        generated: ssx3_ee_rt::funcs::GuestFn,
        seeds: u32,
        setup: &dyn Fn(&mut Cpu, u32),
    ) {
        for seed in 0..seeds {
            let mut c = crate::difftest::fresh();
            setup(&mut c, seed);
            crate::difftest::run_generated(&mut c, generated);
            assert!(
                c.bus.read32(DATA + 0x1000) > DATA + 0x2000,
                "seed {seed}: no refill"
            );
        }
    }

    #[test]
    fn mpeg2_picture_coding_extension_matches() {
        let setup: &dyn Fn(&mut Cpu, u32) = &|c, seed| {
            mpeg2_bitstream_setup(c, seed);
            // The composite-display flag is the last bit read: all-zero
            // skips the extra block, all-one runs it.
            let fill = if seed % 2 == 0 {
                0x0000_0000
            } else {
                0xffff_ffff
            };
            c.bus.write32(DATA + 0x1004, fill);
            c.bus.write32(DATA + 0x1008, 0x100);
        };
        check(
            ee::s13::f_003b20b8__generated,
            mpeg2_picture_coding_extension,
            200,
            setup,
        );
        require_paths(ee::s13::f_003b20b8__generated, 200, &[617, 807], setup);
        // Refill rows: real stream, count 25-32 from the seed, all-zero,
        // all-one or hashed bytes (`seed % 4`), so the reads refill.
        let refill: &dyn Fn(&mut Cpu, u32) = &|c, seed| {
            let fill = [Some(0x00), Some(0xff), None, None][(seed % 4) as usize];
            mpeg2_refill_setup(c, seed, 25 + seed / 4 % 8, fill);
        };
        check(
            ee::s13::f_003b20b8__generated,
            mpeg2_picture_coding_extension,
            64,
            refill,
        );
        require_paths(
            ee::s13::f_003b20b8__generated,
            64,
            &[659, 673, 891, 905],
            refill,
        );
        require_refill(ee::s13::f_003b20b8__generated, 64, refill);
    }

    driven!(gen_mpeg2_sequence_header, ee::s13::f_003b14f0__generated);

    driven!(
        gen_mpeg2_quant_matrix_extension,
        ee::s13::f_003b1d58__generated
    );

    driven!(gen_mpeg2_next_start_code, ee::s13::f_003b1498__generated);

    driven!(gen_mpeg2_get_hdr, ee::s13::f_003b13d8__generated);

    driven!(
        gen_mpeg2_extension_and_user_data,
        ee::s13::f_003b1988__generated
    );
}
