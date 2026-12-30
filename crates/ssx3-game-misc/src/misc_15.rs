//! `misc_15` (misc), native (cluster n32, list `list-n32-misc-misc-15`): the HUFF
//! compression helpers (`HUFF_is`, `HUFF_size`, `HUFF_decode`, `HUFF_DeltaEncode`,
//! `HUFF_writebits`, `HUFF_treechase`, `HUFF_maketree`, `HUFF_minrep`, `HUFF_writenum`,
//! `HUFF_writeexp`, `HUFF_writecode`, `HUFF_InitNumTables`).
//!
//! The encoder context and the output cursor stay in guest RAM at their real layouts through
//! the named offsets from `util/huff.h` below. `HUFF_maketree`'s two work arrays are private to
//! the function and become Rust arrays. Calls into code that is still register-level (including
//! the same-unit HUFF helpers) stay `gcall`s by address, so the call logs match the old bodies'.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, stale argument registers of callees that ignore them, live `v0` leftovers of the
//! void writers, the uninitialised `id[0]` read of `HUFF_maketree` with zero live symbols (the
//! Rust array starts zeroed, matching the zeroed guest stack in the fixture), and event
//! back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures
//! never make an event due). Kernel services: none. No function is held out of `TYPED`.

use crate::abi::set_ret;
use crate::call::{Unwound, gcall};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::RA;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `int HUFF_DecodeStream(int packBuf, int unpackBuf)` (`HUFF_decompress`, 0x2c76c0).
const HUFF_DECODE_STREAM: u32 = 0x002c_76c0;

// --- Guest data and named offsets (`util/huff.h`). --------------------------------------------

/// The encoder context's fields.
const COUNT: u32 = 0x0100;
const REPBITS: u32 = 0x0d44;
const REPBASE: u32 = 0x1134;
const TREE_LEFT: u32 = 0x1524;
const TREE_RIGHT: u32 = 0x1d44;
const BITSARRAY: u32 = 0x2564;
const PATTERNARRAY: u32 = 0x2964;
const MASKS: u32 = 0x2d64;
const PACKBITS: u32 = 0x2da8;
const WORKPATTERN: u32 = 0x2dac;
const CODES: u32 = 0x2dc4;
const CLUE: u32 = 0x2dcc;
const PLEN: u32 = 0x2de4;

/// The output cursor `HUFFMemStruct`'s fields.
const OUT_PTR: u32 = 0x0;
const OUT_LEN: u32 = 0x4;

/// Loop back-edge heads for event delivery.
const DELTA_LOOP_HEAD: u32 = 0x002c_85d8;
const WRITEBITS_LOOP_HEAD: u32 = 0x002c_8690;
const MAKETREE_GATHER_HEAD: u32 = 0x002c_87b0;
const MAKETREE_MERGE_HEAD: u32 = 0x002c_87f8;
const MAKETREE_SCAN_HEAD: u32 = 0x002c_8858;
const MAKETREE_INNER_SCAN_HEAD: u32 = 0x002c_8878;
const INIT_BAND0_HEAD: u32 = 0x002c_8d08;
const INIT_BAND1_HEAD: u32 = 0x002c_8d40;
const INIT_BAND2_HEAD: u32 = 0x002c_8d78;
const INIT_BAND3_HEAD: u32 = 0x002c_8db0;
const INIT_BAND4_HEAD: u32 = 0x002c_8de8;
const INIT_BAND5_HEAD: u32 = 0x002c_8e20;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn done_v0(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- HUFF_is (0x002c84a0). ---------------------------------------------------------------------

/// `int HUFF_is(unsigned char* p)`: 100 when the first big-endian two bytes are one of the six
/// HUFF magics (`0x30fb`..`0x35fb`), else 0.
pub fn huff_is(c: &mut Cpu, compressed: u32) -> R<u32> {
    for magic in [0x30fbu32, 0x31fb, 0x32fb, 0x33fb, 0x34fb, 0x35fb] {
        let v = crate::misc_14::call_huff_get_big_endian(c, compressed, 2)?;
        if v == magic {
            return Ok(100);
        }
    }
    Ok(0)
}

fn a_huff_is(c: &mut Cpu) {
    adapt(c, e_huff_is)
}

fn e_huff_is(c: &mut Cpu, a: &Args) -> Done {
    let compressed = a.w(0);
    Ok(Out::word(huff_is(c, compressed)?))
}

// --- HUFF_size (0x002c8550). -------------------------------------------------------------------

/// `unsigned HUFF_size(unsigned char* p)`: read the 2-byte id; when bit `0x100` is set read the
/// 3-byte size at `p + 5`, else at `p + 2`. The answer is the last read, left in `v0`.
pub fn huff_size(c: &mut Cpu, compressed: u32) -> R<()> {
    let id = crate::misc_14::call_huff_get_big_endian(c, compressed, 2)?;
    let offset = if (id & 0x100) != 0 { 5 } else { 2 };
    let _ = crate::misc_14::call_huff_get_big_endian(c, compressed.wrapping_add(offset), 3)?;
    Ok(())
}

fn a_huff_size(c: &mut Cpu) {
    adapt(c, e_huff_size)
}

fn e_huff_size(c: &mut Cpu, a: &Args) -> Done {
    let compressed = a.w(0);
    huff_size(c, compressed)?;
    Ok(Out::VOID)
}

// --- HUFF_decode (0x002c85a0). -----------------------------------------------------------------

/// `int HUFF_decode(int packBuf, int unused, int unpackBuf)`: decode the stream at `packBuf`
/// into `unpackBuf` with `HUFF_DecodeStream(packBuf, unpackBuf)`, passing its whole `v0` through.
pub fn huff_decode(c: &mut Cpu, pack: u32, unpack: u32) -> R<()> {
    let _ = gcall(c, HUFF_DECODE_STREAM, [pack, unpack])?;
    Ok(())
}

fn a_huff_decode(c: &mut Cpu) {
    adapt(c, e_huff_decode)
}

fn e_huff_decode(c: &mut Cpu, a: &Args) -> Done {
    let pack = a.w(0);
    let unpack = a.w(2);
    huff_decode(c, pack, unpack)?;
    Ok(Out::VOID)
}

// --- HUFF_DeltaEncode (0x002c85c0). ------------------------------------------------------------

/// `void HUFF_DeltaEncode(unsigned char* src, unsigned char* dst, int n)`: store each byte's
/// difference from the previous one (`prev` starts at 0).
pub fn huff_delta_encode(c: &mut Cpu, src: u32, dst: u32, n: u32) {
    let end = src.wrapping_add(n);
    let mut p = src;
    let mut q = dst;
    let mut prev = 0u32;
    while p < end {
        let cur = c.lbu(p) as u32;
        p = p.wrapping_add(1);
        let delta = cur.wrapping_sub(prev);
        c.sb(q, delta as u64);
        prev = cur;
        q = q.wrapping_add(1);
        if p < end && event_due(c) {
            deliver_event_here(c, DELTA_LOOP_HEAD);
        }
    }
}

fn a_huff_delta_encode(c: &mut Cpu) {
    adapt(c, e_huff_delta_encode)
}

fn e_huff_delta_encode(c: &mut Cpu, a: &Args) -> Done {
    let src = a.w(0);
    let dst = a.w(1);
    let n = a.w(2);
    huff_delta_encode(c, src, dst, n);
    Ok(Out::VOID)
}

// --- HUFF_writebits (0x002c8600). --------------------------------------------------------------

/// `void HUFF_writebits(HuffEncodeContext* s, HUFFMemStruct* out, unsigned code, unsigned len)`:
/// append up to 32 bits of `code` to the bit stream; lengths above 16 are split into two
/// recursive writes. Flushes whole bytes into `out->ptr[out->len]`.
pub fn huff_writebits(c: &mut Cpu, s: u32, out: u32, code: u32, len: u32) -> R<()> {
    if len > 16 {
        call_huff_writebits(c, s, out, code >> 16, len.wrapping_sub(16))?;
        call_huff_writebits(c, s, out, code, 16)?;
        return Ok(());
    }
    let packbits = rd32(c, s.wrapping_add(PACKBITS)).wrapping_add(len);
    let old_work = rd32(c, s.wrapping_add(WORKPATTERN));
    wr32(c, s.wrapping_add(PACKBITS), packbits);
    let mask_at = s.wrapping_add(MASKS).wrapping_add(len.wrapping_mul(4));
    let mask = rd32(c, mask_at);
    let shift = 24u32.wrapping_sub(packbits) & 31;
    let work = old_work.wrapping_add((code & mask).wrapping_shl(shift));
    wr32(c, s.wrapping_add(WORKPATTERN), work);
    if packbits >= 8 {
        loop {
            let base = rd32(c, out.wrapping_add(OUT_PTR));
            let count = rd32(c, out.wrapping_add(OUT_LEN));
            let byte = (rd32(c, s.wrapping_add(WORKPATTERN)) >> 16) as u8;
            c.sb(base.wrapping_add(count), byte as u64);
            let count = rd32(c, out.wrapping_add(OUT_LEN)).wrapping_add(1);
            wr32(c, out.wrapping_add(OUT_LEN), count);
            let work = rd32(c, s.wrapping_add(WORKPATTERN));
            let old_bits = rd32(c, s.wrapping_add(PACKBITS));
            let plen = rd32(c, s.wrapping_add(PLEN));
            wr32(c, s.wrapping_add(WORKPATTERN), work.wrapping_shl(8));
            let bits = old_bits.wrapping_sub(8);
            wr32(c, s.wrapping_add(PLEN), plen.wrapping_add(1));
            wr32(c, s.wrapping_add(PACKBITS), bits);
            if bits < 8 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, WRITEBITS_LOOP_HEAD);
            }
        }
    }
    Ok(())
}

fn a_huff_writebits(c: &mut Cpu) {
    adapt(c, e_huff_writebits)
}

fn e_huff_writebits(c: &mut Cpu, a: &Args) -> Done {
    let s = a.w(0);
    let out = a.w(1);
    let code = a.w(2);
    let len = a.w(3);
    huff_writebits(c, s, out, code, len)?;
    Ok(Out::VOID)
}

// --- HUFF_treechase (0x002c86f8). --------------------------------------------------------------

/// `void HUFF_treechase(HuffEncodeContext* s, unsigned node, int bits)`: stamp depth `bits` on
/// every leaf (node below 0x100) of the Huffman subtree rooted at `node`.
pub fn huff_treechase(c: &mut Cpu, s: u32, node: u32, bits: u32) -> R<()> {
    if node < 0x100 {
        let at = s.wrapping_add(BITSARRAY).wrapping_add(node.wrapping_mul(4));
        wr32(c, at, bits);
        return Ok(());
    }
    let left = rd32(
        c,
        s.wrapping_add(TREE_LEFT).wrapping_add(node.wrapping_mul(4)),
    );
    call_huff_treechase(c, s, left, bits.wrapping_add(1))?;
    let right = rd32(
        c,
        s.wrapping_add(TREE_RIGHT)
            .wrapping_add(node.wrapping_mul(4)),
    );
    call_huff_treechase(c, s, right, bits.wrapping_add(1))?;
    Ok(())
}

fn a_huff_treechase(c: &mut Cpu) {
    adapt(c, e_huff_treechase)
}

fn e_huff_treechase(c: &mut Cpu, a: &Args) -> Done {
    let s = a.w(0);
    let node = a.w(1);
    let bits = a.w(2);
    huff_treechase(c, s, node, bits)?;
    Ok(Out::VOID)
}

// --- HUFF_maketree (0x002c8770). ---------------------------------------------------------------

/// `void HUFF_maketree(HuffEncodeContext* s)`: build the Huffman tree from the byte frequencies
/// at `s->count[0..256]`, zeroing `bitsarray` to 99, merging the two lightest nodes into the
/// tree arrays, and stamping leaf depths with `HUFF_treechase`.
pub fn huff_maketree(c: &mut Cpu, s: u32) -> R<()> {
    let mut w = [0u32; 260];
    let mut id = [0u32; 260];
    let mut n = 1u32;
    let mut node = 256u32;
    w[0] = 0;
    let mut i = 0u32;
    loop {
        wr32(
            c,
            s.wrapping_add(BITSARRAY).wrapping_add(i.wrapping_mul(4)),
            99,
        );
        let count = rd32(c, s.wrapping_add(COUNT).wrapping_add(i.wrapping_mul(4)));
        if count != 0 {
            w[n as usize] = count;
            id[n as usize] = i;
            n = n.wrapping_add(1);
        }
        i = i.wrapping_add(1);
        if !(i < 256) {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, MAKETREE_GATHER_HEAD);
        }
    }
    wr32(c, s.wrapping_add(CODES), n.wrapping_sub(1));
    if n < 3 {
        let leaf = id[n.wrapping_sub(1) as usize];
        call_huff_treechase(c, s, leaf, 1)?;
        return Ok(());
    }
    loop {
        let mut i = n.wrapping_sub(1);
        let mut mx = w[i as usize];
        let mut imax = i;
        i = i.wrapping_sub(1);
        let mut mn = w[i as usize];
        let mut imin = i;
        if mx < mn {
            mn = mx;
            mx = w[i as usize];
            imin = imax;
            imax = i;
        }
        if i != 0 {
            loop {
                loop {
                    i = i.wrapping_sub(1);
                    if !(mx < w[i as usize]) {
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, MAKETREE_INNER_SCAN_HEAD);
                    }
                }
                if i == 0 {
                    break;
                }
                mx = w[i as usize];
                if mn < mx {
                    imax = i;
                } else {
                    mx = mn;
                    imax = imin;
                    mn = w[i as usize];
                    imin = i;
                }
                if event_due(c) {
                    deliver_event_here(c, MAKETREE_SCAN_HEAD);
                }
            }
        }
        let left = id[imax as usize];
        let right = id[imin as usize];
        w[imax as usize] = mx.wrapping_add(mn);
        id[imax as usize] = node;
        wr32(
            c,
            s.wrapping_add(TREE_LEFT).wrapping_add(node.wrapping_mul(4)),
            left,
        );
        n = n.wrapping_sub(1);
        w[imin as usize] = w[n as usize];
        wr32(
            c,
            s.wrapping_add(TREE_RIGHT)
                .wrapping_add(node.wrapping_mul(4)),
            right,
        );
        node = node.wrapping_add(1);
        id[imin as usize] = id[n as usize];
        if n < 3 {
            call_huff_treechase(c, s, node.wrapping_sub(1), 0)?;
            return Ok(());
        }
        if event_due(c) {
            deliver_event_here(c, MAKETREE_MERGE_HEAD);
        }
    }
}

fn a_huff_maketree(c: &mut Cpu) {
    adapt(c, e_huff_maketree)
}

fn e_huff_maketree(c: &mut Cpu, a: &Args) -> Done {
    let s = a.w(0);
    huff_maketree(c, s)?;
    Ok(Out::VOID)
}

// --- HUFF_minrep (0x002c8970). -----------------------------------------------------------------

/// `int HUFF_minrep(HuffEncodeContext* s, unsigned remaining, unsigned n)`: the cheapest bit
/// cost of coding a run of `remaining` with the repeat codes up to level `n` (or one clue-coded
/// run length at level 0).
pub fn huff_minrep(c: &mut Cpu, s: u32, remaining: u32, levels: u32) -> R<u32> {
    if levels != 0 {
        let mut best = call_huff_minrep(c, s, remaining, levels.wrapping_sub(1))?;
        let clue = rd32(c, s.wrapping_add(CLUE));
        let index = clue.wrapping_add(levels);
        let count = rd32(c, s.wrapping_add(COUNT).wrapping_add(index.wrapping_mul(4)));
        if count != 0 {
            let rep_count = remaining / levels;
            let rem = remaining.wrapping_sub(rep_count.wrapping_mul(levels));
            let rest = call_huff_minrep(c, s, rem, levels.wrapping_sub(1))?;
            let clue = rd32(c, s.wrapping_add(CLUE));
            let index = clue.wrapping_add(levels);
            let bits = rd32(
                c,
                s.wrapping_add(BITSARRAY)
                    .wrapping_add(index.wrapping_mul(4)),
            );
            let cost = rest.wrapping_add(bits.wrapping_mul(rep_count));
            if (cost as i32) < (best as i32) {
                best = cost;
            }
        }
        Ok(best)
    } else {
        let mut best = 0u32;
        if remaining != 0 {
            best = 20;
            if remaining < 0xfc {
                let repbits = rd32(
                    c,
                    s.wrapping_add(REPBITS)
                        .wrapping_add(remaining.wrapping_mul(4)),
                );
                let clue = rd32(c, s.wrapping_add(CLUE));
                let bits = rd32(
                    c,
                    s.wrapping_add(BITSARRAY).wrapping_add(clue.wrapping_mul(4)),
                );
                best = bits.wrapping_add(repbits.wrapping_shl(1).wrapping_add(3));
            }
        }
        Ok(best)
    }
}

fn a_huff_minrep(c: &mut Cpu) {
    adapt(c, e_huff_minrep)
}

fn e_huff_minrep(c: &mut Cpu, a: &Args) -> Done {
    let s = a.w(0);
    let remaining = a.w(1);
    let levels = a.w(2);
    Ok(Out::word(huff_minrep(c, s, remaining, levels)?))
}

// --- HUFF_writenum (0x002c8a78). ---------------------------------------------------------------

/// `void HUFF_writenum(HuffEncodeContext* s, HUFFMemStruct* out, unsigned num)`: encode `num`
/// against the number tables (below 0xfc inline, larger values as fixed size bands), writing
/// the prefix `1` and the offset within the band with two `HUFF_writebits` calls.
pub fn huff_writenum(c: &mut Cpu, s: u32, out: u32, num: u32) -> R<()> {
    let (bits, base) = if num < 0xfc {
        let off = num.wrapping_mul(4);
        let base = rd32(c, s.wrapping_add(REPBASE).wrapping_add(off));
        let bits = rd32(c, s.wrapping_add(REPBITS).wrapping_add(off));
        (bits, base)
    } else if num < 0x1fc {
        (6, 0xfc)
    } else if num < 0x3fc {
        (7, 0x1fc)
    } else if num < 0x7fc {
        (8, 0x3fc)
    } else if num < 0xffc {
        (9, 0x7fc)
    } else if num < 0x1ffc {
        (10, 0xffc)
    } else if num < 0x3ffc {
        (11, 0x1ffc)
    } else if num < 0x7ffc {
        (12, 0x3ffc)
    } else if num < 0xfffc {
        (13, 0x7ffc)
    } else if num < 0x1fffc {
        (14, 0xfffc)
    } else if num < 0x3fffc {
        (15, 0x1fffc)
    } else if num < 0x80000 {
        (16, 0x3fffc)
    } else if num < 0x100000 {
        (17, 0x80000)
    } else {
        (18, 0x100000)
    };
    call_huff_writebits(c, s, out, 1, bits.wrapping_add(1))?;
    call_huff_writebits(c, s, out, num.wrapping_sub(base), bits.wrapping_add(2))?;
    Ok(())
}

fn a_huff_writenum(c: &mut Cpu) {
    adapt(c, e_huff_writenum)
}

fn e_huff_writenum(c: &mut Cpu, a: &Args) -> Done {
    let s = a.w(0);
    let out = a.w(1);
    let num = a.w(2);
    huff_writenum(c, s, out, num)?;
    Ok(Out::VOID)
}

// --- HUFF_writeexp (0x002c8c30). ---------------------------------------------------------------

/// `void HUFF_writeexp(HuffEncodeContext* s, HUFFMemStruct* out, int y)`: write the current
/// clue symbol's code, the number 0, then `y` in 9 bits.
pub fn huff_writeexp(c: &mut Cpu, s: u32, out: u32, symbol: u32) -> R<()> {
    let clue = rd32(c, s.wrapping_add(CLUE));
    let off = clue.wrapping_mul(4);
    let bits = rd32(c, s.wrapping_add(BITSARRAY).wrapping_add(off));
    let code = rd32(c, s.wrapping_add(PATTERNARRAY).wrapping_add(off));
    call_huff_writebits(c, s, out, code, bits)?;
    call_huff_writenum(c, s, out, 0)?;
    call_huff_writebits(c, s, out, symbol, 9)?;
    Ok(())
}

fn a_huff_writeexp(c: &mut Cpu) {
    adapt(c, e_huff_writeexp)
}

fn e_huff_writeexp(c: &mut Cpu, a: &Args) -> Done {
    let s = a.w(0);
    let out = a.w(1);
    let symbol = a.w(2);
    huff_writeexp(c, s, out, symbol)?;
    Ok(Out::VOID)
}

// --- HUFF_writecode (0x002c8ca8). --------------------------------------------------------------

/// `void HUFF_writecode(HuffEncodeContext* s, HUFFMemStruct* out, int idx)`: encode symbol `idx`;
/// when it is the current clue symbol go through `HUFF_writeexp`, else write its table code.
pub fn huff_writecode(c: &mut Cpu, s: u32, out: u32, idx: u32) -> R<()> {
    let clue = rd32(c, s.wrapping_add(CLUE));
    if idx == clue {
        call_huff_writeexp(c, s, out, idx)?;
    } else {
        let off = idx.wrapping_mul(4);
        let bits = rd32(c, s.wrapping_add(BITSARRAY).wrapping_add(off));
        let code = rd32(c, s.wrapping_add(PATTERNARRAY).wrapping_add(off));
        call_huff_writebits(c, s, out, code, bits)?;
    }
    Ok(())
}

fn a_huff_writecode(c: &mut Cpu) {
    adapt(c, e_huff_writecode)
}

fn e_huff_writecode(c: &mut Cpu, a: &Args) -> Done {
    let s = a.w(0);
    let out = a.w(1);
    let idx = a.w(2);
    huff_writecode(c, s, out, idx)?;
    Ok(Out::VOID)
}

// --- HUFF_InitNumTables (0x002c8cf8). ----------------------------------------------------------

/// `void HUFF_InitNumTables(HuffEncodeContext* s)`: fill `repbits[0..252]` and
/// `repbase[0..252]` with the six bands (0/0, 1/4, 2/12, 3/28, 4/60, 5/124).
pub fn huff_init_num_tables(c: &mut Cpu, s: u32) {
    let repbits = s.wrapping_add(REPBITS);
    let repbase = s.wrapping_add(REPBASE);
    let mut i = 0u32;
    loop {
        wr32(c, repbits.wrapping_add(i.wrapping_mul(4)), 0);
        wr32(c, repbase.wrapping_add(i.wrapping_mul(4)), 0);
        i = i.wrapping_add(1);
        if !(i < 4) {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, INIT_BAND0_HEAD);
        }
    }
    loop {
        wr32(c, repbits.wrapping_add(i.wrapping_mul(4)), 1);
        wr32(c, repbase.wrapping_add(i.wrapping_mul(4)), 4);
        i = i.wrapping_add(1);
        if !(i < 12) {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, INIT_BAND1_HEAD);
        }
    }
    loop {
        wr32(c, repbits.wrapping_add(i.wrapping_mul(4)), 2);
        wr32(c, repbase.wrapping_add(i.wrapping_mul(4)), 12);
        i = i.wrapping_add(1);
        if !(i < 28) {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, INIT_BAND2_HEAD);
        }
    }
    loop {
        wr32(c, repbits.wrapping_add(i.wrapping_mul(4)), 3);
        wr32(c, repbase.wrapping_add(i.wrapping_mul(4)), 28);
        i = i.wrapping_add(1);
        if !(i < 60) {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, INIT_BAND3_HEAD);
        }
    }
    loop {
        wr32(c, repbits.wrapping_add(i.wrapping_mul(4)), 4);
        wr32(c, repbase.wrapping_add(i.wrapping_mul(4)), 60);
        i = i.wrapping_add(1);
        if !(i < 124) {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, INIT_BAND4_HEAD);
        }
    }
    loop {
        wr32(c, repbits.wrapping_add(i.wrapping_mul(4)), 5);
        wr32(c, repbase.wrapping_add(i.wrapping_mul(4)), 124);
        i = i.wrapping_add(1);
        if !(i < 252) {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, INIT_BAND5_HEAD);
        }
    }
}

fn a_huff_init_num_tables(c: &mut Cpu) {
    adapt(c, e_huff_init_num_tables)
}

fn e_huff_init_num_tables(c: &mut Cpu, a: &Args) -> Done {
    let s = a.w(0);
    huff_init_num_tables(c, s);
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// HUFF_writebits called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_huff_writebits(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002c8600;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_huff_writebits)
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
        let s = x0;
        let out = x1;
        let code = x2;
        let len = x3;
        let r = huff_writebits(c, s, out, code, len);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// HUFF_treechase called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_huff_treechase(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002c86f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_huff_treechase)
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
        let s = x0;
        let node = x1;
        let bits = x2;
        let r = huff_treechase(c, s, node, bits);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// HUFF_maketree called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_huff_maketree(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002c8770;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_huff_maketree)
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
        let s = x0;
        let r = huff_maketree(c, s);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// HUFF_minrep called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_huff_minrep(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002c8970;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_huff_minrep)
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
        let s = x0;
        let remaining = x1;
        let levels = x2;
        let r = huff_minrep(c, s, remaining, levels);
        done_v0(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// HUFF_writenum called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_huff_writenum(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002c8a78;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_huff_writenum)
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
        let s = x0;
        let out = x1;
        let num = x2;
        let r = huff_writenum(c, s, out, num);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// HUFF_writeexp called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_huff_writeexp(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002c8c30;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_huff_writeexp)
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
        let s = x0;
        let out = x1;
        let symbol = x2;
        let r = huff_writeexp(c, s, out, symbol);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002c_84a0, a_huff_is, "HUFF_is"),
    (0x002c_8550, a_huff_size, "HUFF_size"),
    (0x002c_85a0, a_huff_decode, "HUFF_decode"),
    (0x002c_85c0, a_huff_delta_encode, "HUFF_DeltaEncode"),
    (0x002c_8600, a_huff_writebits, "HUFF_writebits"),
    (0x002c_86f8, a_huff_treechase, "HUFF_treechase"),
    (0x002c_8770, a_huff_maketree, "HUFF_maketree"),
    (0x002c_8970, a_huff_minrep, "HUFF_minrep"),
    (0x002c_8a78, a_huff_writenum, "HUFF_writenum"),
    (0x002c_8c30, a_huff_writeexp, "HUFF_writeexp"),
    (0x002c_8ca8, a_huff_writecode, "HUFF_writecode"),
    (0x002c_8cf8, a_huff_init_num_tables, "HUFF_InitNumTables"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row `misc_15`).
    const GATE: u32 = DATA + 0x49f0;
    const MAGIC: u32 = 0x5e32_0030;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    const CFG_ANSWER: u32 = FIX + 8;
    const CFG_UNWIND: u32 = FIX + 0x10;
    /// The encoder context (0x31ec bytes) and the output cursor `HUFFMemStruct`.
    const S: u32 = FIX + 0x1000;
    const OUT: u32 = FIX + 0x5000;
    const BUF: u32 = FIX + 0x5100;
    const IN: u32 = FIX + 0x6000;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write64(CFG_ANSWER, 0);
        c.bus.write32(CFG_UNWIND, 0);
        c.bus.write32(GATE, MAGIC);
        r
    }

    /// Fill the number tables (the six geometric bands) with raw writes.
    fn init_tables(c: &mut Cpu, s: u32) {
        for (from, to, bits, base) in [
            (0u32, 4u32, 0u32, 0u32),
            (4, 12, 1, 4),
            (12, 28, 2, 12),
            (28, 60, 3, 28),
            (60, 124, 4, 60),
            (124, 252, 5, 124),
        ] {
            for i in from..to {
                wr32(c, s.wrapping_add(REPBITS).wrapping_add(4 * i), bits);
                wr32(c, s.wrapping_add(REPBASE).wrapping_add(4 * i), base);
            }
        }
    }

    /// Shared writer fixture: number tables, masks, symbol tables, pending bit state and a dirty
    /// output buffer whose cursor starts at 5.
    fn setup_writer(c: &mut Cpu, r: &mut Rng, s: u32, bitcount: u32) {
        init_tables(c, s);
        for n in 0..17u32 {
            wr32(
                c,
                s.wrapping_add(MASKS).wrapping_add(4 * n),
                (1u32 << n) - 1,
            );
        }
        for i in 0..256u32 {
            wr32(c, s.wrapping_add(BITSARRAY).wrapping_add(4 * i), 3 + i % 6);
            wr32(
                c,
                s.wrapping_add(PATTERNARRAY).wrapping_add(4 * i),
                0x85 + 0x11 * i,
            );
        }
        for i in 0..64u32 {
            c.bus.write8(BUF + i, 0xa5);
        }
        wr32(c, OUT, BUF);
        wr32(c, OUT.wrapping_add(OUT_LEN), 5);
        wr32(c, s.wrapping_add(PACKBITS), bitcount);
        wr32(c, s.wrapping_add(WORKPATTERN), r.next_u32() | 0x100);
        wr32(c, s.wrapping_add(PLEN), r.next_u32() & 0xf);
    }

    // --- HUFF_is. ---
    // Branches: hit on the first through sixth magic compare, and a miss through all six.

    fn new_huff_is(c: &mut Cpu) {
        a_huff_is(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn huff_is_boundary() {
        fakes::boundary(new_huff_is, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002c_84a0);
            let magics = [0x30fbu32, 0x31fb, 0x32fb, 0x33fb, 0x34fb, 0x35fb];
            let m = match seed % 8 {
                k if k < 6 => magics[k as usize],
                6 => 0x3700 | (r.next_u32() & 0xfe),
                _ => 0x30fa,
            };
            c.bus.write8(IN, (m >> 8) as u8);
            c.bus.write8(IN + 1, (m & 0xff) as u8);
            c.g[A0][0] = sx(IN);
        });
    }

    // --- HUFF_size. ---
    // Branches: header bit 0x100 set (size at +5) and clear (size at +2); varied 3-byte values.

    fn new_huff_size(c: &mut Cpu) {
        a_huff_size(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn huff_size_boundary() {
        fakes::boundary(new_huff_size, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002c_8550);
            let magic: u16 = if seed % 2 == 0 { 0x30fb } else { 0x31fb };
            c.bus.write8(IN, (magic >> 8) as u8);
            c.bus.write8(IN + 1, (magic & 0xff) as u8);
            for i in 2..10u32 {
                c.bus.write8(IN + i, (r.next_u32() | 1) as u8);
            }
            c.g[A0][0] = sx(IN);
        });
    }

    // --- HUFF_decode. ---
    // Branches: successful decode (the whole 64-bit `v0` passed through, including noncanonical
    // high words) and an unwinding callee; arguments `(packBuf, unpackBuf)` logged by the trace.

    fn fake_decode_stream(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        if c.bus.read32(CFG_UNWIND) != 0 {
            c.pc = 0xdead_0000;
            return;
        }
        c.g[V0][0] = c.bus.read64(CFG_ANSWER);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm_decode(c: &mut Cpu) {
        fakes::hook(0x002c_76c0, fake_decode_stream);
        c.bus.write32(GATE, MAGIC);
    }

    fn new_huff_decode(c: &mut Cpu) {
        a_huff_decode(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn huff_decode_boundary() {
        fakes::boundary(new_huff_decode, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002c_85a0);
            arm_decode(c);
            let pack = IN + 0x20 * (seed % 4);
            let out = BUF + 0x20 * ((seed / 4) % 4);
            let answer = match seed % 5 {
                0 => 0,
                1 => 0x1234_5678_9abc_def0,
                2 => 0xffff_ffff_8000_0000,
                3 => ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
                _ => 0x0000_0000_0012_3456,
            };
            c.bus.write64(CFG_ANSWER, answer);
            c.bus.write32(CFG_UNWIND, (seed % 8 == 7) as u32);
            c.g[A0][0] = sx(pack);
            c.g[A1][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            c.g[A2][0] = sx(out);
        });
    }

    // --- HUFF_DeltaEncode. ---
    // Branches: empty run (loop skipped) and runs of 1, 2, 4, 8 and 16..47 bytes (loop and
    // back-edge); the event check is not due in 60 Hz fixtures.

    fn new_huff_delta_encode(c: &mut Cpu) {
        a_huff_delta_encode(c);
    }

    #[test]
    fn huff_delta_encode_boundary() {
        fakes::boundary_mapped(
            new_huff_delta_encode,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002c_85c0);
                for i in 0..64u32 {
                    c.bus.write8(IN + i, (r.next_u32() | 1) as u8);
                    c.bus.write8(BUF + i, 0xa5);
                }
                let n = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 4,
                    4 => 8,
                    _ => 16 + seed % 32,
                };
                c.g[A0][0] = sx(IN);
                c.g[A1][0] = sx(BUF);
                c.g[A2][0] = sx(n);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- HUFF_writebits. ---
    // Branches: narrow writes that flush no byte, one byte and two bytes; wide writes of 17,
    // 24, 32, 33, 40 and 48 bits (recursive split, including nested splits); event check not due.

    fn new_huff_writebits(c: &mut Cpu) {
        a_huff_writebits(c);
    }

    #[test]
    fn huff_writebits_boundary() {
        fakes::boundary(new_huff_writebits, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002c_8600);
            let classes: [(u32, u32); 16] = [
                (0, 3),
                (3, 0),
                (5, 2),
                (7, 0),
                (8, 0),
                (8, 4),
                (11, 7),
                (15, 1),
                (16, 0),
                (16, 7),
                (17, 0),
                (24, 5),
                (32, 0),
                (33, 1),
                (40, 7),
                (48, 2),
            ];
            let (len, bitcount) = classes[(seed % 16) as usize];
            setup_writer(c, &mut r, S, bitcount);
            c.g[A0][0] = sx(S);
            c.g[A1][0] = sx(OUT);
            c.g[A2][0] = sx(r.next_u32() | 0x8001);
            c.g[A3][0] = len as u64;
        });
    }

    // --- HUFF_treechase. ---
    // Branches: leaf stamp, one internal level and two/three internal levels (both recursive
    // calls), depths 1..5, prefilled bitsarray and dirty neighbouring table words.

    fn new_huff_treechase(c: &mut Cpu) {
        a_huff_treechase(c);
    }

    #[test]
    fn huff_treechase_boundary() {
        fakes::boundary(new_huff_treechase, 64, &|c, seed| {
            let _r = prepare(c, seed, 0x002c_86f8);
            for i in 0..256u32 {
                wr32(c, S + BITSARRAY + 4 * i, 0x5a5a_5a5a);
            }
            wr32(c, S + TREE_LEFT + 4 * 0x100, 3);
            wr32(c, S + TREE_RIGHT + 4 * 0x100, 5);
            wr32(c, S + TREE_LEFT + 4 * 0x101, 0x100);
            wr32(c, S + TREE_RIGHT + 4 * 0x101, 7);
            wr32(c, S + TREE_LEFT + 4 * 0x102, 0x101);
            wr32(c, S + TREE_RIGHT + 4 * 0x102, 9);
            let node = match seed % 4 {
                0 => 3u32,
                1 => 0x100,
                2 => 0x101,
                _ => 0x102,
            };
            let bits = 1 + (seed / 4) % 5;
            c.g[A0][0] = sx(S);
            c.g[A1][0] = sx(node);
            c.g[A2][0] = sx(bits);
        });
    }

    // --- HUFF_maketree. ---
    // Branches: 0, 1, 2, 3, 5, 9, 17 and 40 live symbols; the few-symbol path (n < 3) with zero
    // and one live symbol; the merge loop with rising, falling, equal and zigzag count orders
    // (selection swap and non-swap, scan inner-loop continuation and stop, `i == 0` exit, both
    // update branches); symbol ids from 0 and from 0xf7; all 256 output depths prefilled with 99;
    // treechase leaf and internal recursion. Unreached: event back-edge delivery (60 Hz fixtures
    // never make an event due); uninitialised id[0] is zero in both (Rust array and zero stack).

    fn new_huff_maketree(c: &mut Cpu) {
        a_huff_maketree(c);
    }

    #[test]
    fn huff_maketree_boundary() {
        fakes::boundary(new_huff_maketree, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002c_8770);
            fill(c, &mut r, S, 0x31ec / 4);
            for i in 0..256u32 {
                wr32(c, S + COUNT + 4 * i, 0);
            }
            let lives = [0u32, 1, 2, 3, 5, 9, 17, 40];
            let live = lives[(seed % 8) as usize];
            let order = (seed / 8) % 4;
            let base = if live <= 9 && (seed / 32) % 2 == 1 {
                0xf7
            } else {
                0
            };
            for k in 0..live {
                let count = match order {
                    0 => 1 + k,
                    1 => 40 - k,
                    2 => 7,
                    _ => {
                        if k % 2 == 0 {
                            50 - k
                        } else {
                            1 + k
                        }
                    }
                };
                wr32(c, S + COUNT + 4 * (base + k), count);
            }
            c.g[A0][0] = sx(S);
        });
    }

    // --- HUFF_minrep. ---
    // Branches: level 0 with remaining 0, a small inline value and the >= 0xfc fallback; levels
    // 1..3 with the repeat code unused (count zero), used with cost below the current best and
    // used with cost above it; remaining 0, 0x5b, 0xfc and 0x10001; recursive calls recorded.

    fn new_huff_minrep(c: &mut Cpu) {
        a_huff_minrep(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn huff_minrep_boundary() {
        fakes::boundary(new_huff_minrep, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x002c_8970);
            init_tables(c, S);
            wr32(c, S + CLUE, 3);
            let class = (seed / 32) % 3;
            wr32(
                c,
                S + BITSARRAY + 4 * 3,
                match class {
                    0 => 0,
                    1 => 2,
                    _ => 9,
                },
            );
            for n in 1..4u32 {
                let live = ((seed / 16) >> (n - 1)) & 1 != 0;
                wr32(
                    c,
                    S + COUNT + 4 * (3 + n),
                    if live { r.next_u32() | 0x101 } else { 0 },
                );
                wr32(
                    c,
                    S + BITSARRAY + 4 * (3 + n),
                    match class {
                        0 => 0,
                        1 => 2 + n,
                        _ => 9 + 4 * n,
                    },
                );
            }
            let remaining = match seed % 4 {
                0 => 0,
                1 => 0x5b,
                2 => 0xfc,
                _ => 0x10001,
            };
            let levels = (seed / 4) % 4;
            c.g[A0][0] = sx(S);
            c.g[A1][0] = sx(remaining);
            c.g[A2][0] = sx(levels);
        });
    }

    // --- HUFF_writenum. ---
    // Branches: the inline table below 0xfc and the low and high edge of every one of the 14
    // fixed bands, including 0x80000000/0xffffffff; pending bit counts 0, 5 and 7; recursive
    // writebits splits for the wide prefixes.

    fn new_huff_writenum(c: &mut Cpu) {
        a_huff_writenum(c);
    }

    #[test]
    fn huff_writenum_boundary() {
        fakes::boundary(new_huff_writenum, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002c_8a78);
            let values: [u32; 30] = [
                0,
                0xfb,
                0xfc,
                0x1fb,
                0x1fc,
                0x3fb,
                0x3fc,
                0x7fb,
                0x7fc,
                0xffb,
                0xffc,
                0x1ffb,
                0x1ffc,
                0x3ffb,
                0x3ffc,
                0x7ffb,
                0x7ffc,
                0xfffb,
                0xfffc,
                0x1fffb,
                0x1fffc,
                0x3fffb,
                0x3fffc,
                0x7ffff,
                0x80000,
                0xfffff,
                0x100000,
                0x7fff_ffff,
                0x8000_0000,
                0xffff_ffff,
            ];
            let bitcount = [0u32, 5, 7][((seed / 30) % 3) as usize];
            setup_writer(c, &mut r, S, bitcount);
            c.g[A0][0] = sx(S);
            c.g[A1][0] = sx(OUT);
            c.g[A2][0] = sx(values[(seed % 30) as usize]);
        });
    }

    // --- HUFF_writeexp. ---
    // Branchless: varied clue symbols (0..4 and 255), varied escape values (0..0xffffffff) and
    // pending bit counts; the three calls (writebits, writenum 0, writebits 9) are compared.

    fn new_huff_writeexp(c: &mut Cpu) {
        a_huff_writeexp(c);
    }

    #[test]
    fn huff_writeexp_boundary() {
        fakes::boundary(new_huff_writeexp, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x002c_8c30);
            setup_writer(c, &mut r, S, seed % 8);
            let clue = [0u32, 1, 2, 3, 4, 255][(seed % 6) as usize];
            wr32(c, S + CLUE, clue);
            let symbol = [0u32, 1, 0xff, 0x1ff, 0x1234, 0xffff_ffff][((seed / 6) % 6) as usize];
            c.g[A0][0] = sx(S);
            c.g[A1][0] = sx(OUT);
            c.g[A2][0] = sx(symbol);
        });
    }

    // --- HUFF_writecode. ---
    // Branches: idx equal to the clue (writeexp path) and different (direct writebits path), with
    // clue values 0..4 and varied pending bits.

    fn new_huff_writecode(c: &mut Cpu) {
        a_huff_writecode(c);
    }

    #[test]
    fn huff_writecode_boundary() {
        fakes::boundary(new_huff_writecode, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x002c_8ca8);
            setup_writer(c, &mut r, S, seed % 8);
            let clue = (seed % 5) as u32;
            wr32(c, S + CLUE, clue);
            let idx = if seed % 2 == 0 {
                clue
            } else {
                clue.wrapping_add(1 + ((seed / 2) % 5))
            };
            c.g[A0][0] = sx(S);
            c.g[A1][0] = sx(OUT);
            c.g[A2][0] = sx(idx);
        });
    }

    // --- HUFF_InitNumTables. ---
    // Branchless fill: the six band loops over a dirty 0x31ec-byte context.

    fn new_huff_init_num_tables(c: &mut Cpu) {
        a_huff_init_num_tables(c);
    }

    #[test]
    fn huff_init_num_tables_boundary() {
        fakes::boundary_mapped(
            new_huff_init_num_tables,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002c_8cf8);
                fill(c, &mut r, S, 0x31ec / 4);
                c.g[A0][0] = sx(S);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
