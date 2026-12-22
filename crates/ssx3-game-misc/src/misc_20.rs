//! `misc_20` (misc), native (cluster n32, list `list-n32-misc-misc-20`): `HUFF_analysis`.
//!
//! The Huffman encoder context stays in guest RAM at its real layout (`util/huff.h`); the
//! histogram scratch arrays and loop locals are Rust values. Calls into code that is still
//! register-level (`HUFF_maketree`, `HUFF_minrep`) stay `gcall`s by address so the call logs
//! match the old body's.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, and event back-edge delivery timing beyond the same loop-head checks (native code
//! charges no cycles, so the 60 Hz boundary fixture never makes an event due). Kernel services:
//! none. No function is held out of `TYPED`.

use crate::abi::{arg, set_ret};
use crate::call::{gcall, Unwound};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::reg::RA;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `void HUFF_maketree(HuffEncodeContext*)` (0x2c8770).
const HUFF_MAKETREE: u32 = 0x002c_8770;
/// `int HUFF_minrep(HuffEncodeContext*, unsigned, unsigned)` (0x2c8970).
const HUFF_MINREP: u32 = 0x002c_8970;

// --- Guest data and named offsets (`util/huff.h`). --------------------------------------------

/// `count[0]`: byte counts; `count[0x100]` delta counts; `count[0x200]` run counts.
const COUNT: u32 = 0x0100;
const RUN_COUNTS: u32 = 0x0900;
const BITNUM: u32 = 0x0d00;
const REPBITS: u32 = 0x0d44;
const BITSARRAY: u32 = 0x2564;
const PATTERNARRAY: u32 = 0x2964;
const SRC: u32 = 0x2db0;
const SRC_END: u32 = 0x2db4;
const CSUM: u32 = 0x2dbc;
const MOSTBITS: u32 = 0x2dc0;
const CODES: u32 = 0x2dc4;
const CHAINUSED: u32 = 0x2dc8;
const CLUE: u32 = 0x2dcc;
const DCLUE: u32 = 0x2dd0;
const CLUES: u32 = 0x2dd4;
const DCLUES: u32 = 0x2dd8;
const MINDELTA: u32 = 0x2ddc;
const MAXDELTA: u32 = 0x2de0;
const ULEN: u32 = 0x2de8;
const SORTPTR: u32 = 0x2dec;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn rd8(c: &mut Cpu, a: u32) -> u32 {
    c.lbu(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Compare two 32-bit words as the old sign-extended 64-bit registers did.
fn sg(v: u32) -> u64 {
    v as i32 as i64 as u64
}

fn lt_sx(a: u32, b: u32) -> bool {
    sg(a) < sg(b)
}

fn divu(n: u32, d: u32) -> u32 {
    if d == 0 {
        u32::MAX
    } else {
        n / d
    }
}

// --- HUFF_analysis (0x002c8e48). ---------------------------------------------------------------

/// `void HUFF_analysis(HuffEncodeContext* s, unsigned opt, unsigned chainsaw)`: histogram the
/// pending input bytes, pick the pack mode (clue runs and delta window), drop unprofitable run
/// codes, recount with the chosen clues, size the code tables with `HUFF_maketree` and
/// `HUFF_minrep`, limit code lengths and assign canonical codes.
pub fn huff_analysis(c: &mut Cpu, s: u32, opt: u32, chainsaw: u32) -> R<()> {
    let inv_opt = !opt;
    let count_base = s.wrapping_add(COUNT);
    let bits_base = s.wrapping_add(BITSARRAY);
    let len_tab = s.wrapping_add(BITNUM);
    let opt_small = opt & 0x20;
    let small = chainsaw < 0x63;
    // The old body's callee-saved S2/S3 carry values across phases (the fix-up reads S3 as the
    // previous level); mirror them as typed locals.
    let mut s2 = 0u32;
    let _ = s2;
    let mut s3 = 0u32;
    let _ = s3;

    // 0x002c8e98: clear the 0x300 count words at s+0x100.
    let mut i = 0u32;
    loop {
        wr32(c, count_base.wrapping_add(i.wrapping_mul(4)), 0);
        i = i.wrapping_add(1);
        if !(i < 0x300) {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x002c_8e98);
        }
    }

    // Histogram over the input range: byte counts, delta counts, run lengths and the byte sum.
    let mut src_ptr = rd32(c, s.wrapping_add(SRC));
    let src_end = rd32(c, s.wrapping_add(SRC_END));
    let mut byte_sum = 0u32;
    let mut fill = 0x100u32;
    if lt_sx(src_ptr, src_end) {
        loop {
            let mut byte = rd8(c, src_ptr);
            let t0 = fill.wrapping_sub(0x100);
            src_ptr = src_ptr.wrapping_add(1);
            byte_sum = byte_sum.wrapping_add(byte);
            if byte == fill {
                let limit = src_ptr.wrapping_add(0x7530);
                let end = if lt_sx(src_end, limit) {
                    src_end
                } else {
                    limit
                };
                s3 = 0;
                if lt_sx(src_ptr, end) {
                    byte = rd8(c, src_ptr);
                    loop {
                        s3 = s3.wrapping_add(1);
                        src_ptr = src_ptr.wrapping_add(1);
                        byte_sum = byte_sum.wrapping_add(byte);
                        if byte == fill {
                            if lt_sx(src_ptr, end) {
                                byte = rd8(c, src_ptr);
                                if event_due(c) {
                                    deliver_event_here(c, 0x002c_8f20);
                                }
                                continue;
                            }
                            break;
                        }
                        break;
                    }
                }
                // 0x002c8f60: file the run length (long runs count in count[512]).
                if s3 < 0xff {
                    let addr = count_base.wrapping_add(s3.wrapping_add(0x200).wrapping_mul(4));
                    let v = rd32(c, addr).wrapping_add(1);
                    wr32(c, addr, v);
                } else {
                    let addr = s.wrapping_add(RUN_COUNTS);
                    let v = rd32(c, addr).wrapping_add(1);
                    wr32(c, addr, v);
                }
            }
            // File the byte's own count and its delta count.
            let addr_byte = count_base.wrapping_add(byte.wrapping_mul(4));
            let v = rd32(c, addr_byte).wrapping_add(1);
            wr32(c, addr_byte, v);
            let delta = byte.wrapping_sub(t0) & 0xff;
            let addr_delta = count_base.wrapping_add(delta.wrapping_add(0x100).wrapping_mul(4));
            let v2 = rd32(c, addr_delta).wrapping_add(1);
            wr32(c, addr_delta, v2);
            fill = byte;
            let end_now = rd32(c, s.wrapping_add(SRC_END));
            if !lt_sx(src_ptr, end_now) {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x002c_8ef0);
            }
        }
    }
    // 0x002c8fc4: store the byte sum and ensure count[512] is nonzero.
    let run_count = rd32(c, s.wrapping_add(RUN_COUNTS));
    wr32(c, s.wrapping_add(CSUM), byte_sum);
    if run_count == 0 {
        wr32(c, s.wrapping_add(RUN_COUNTS), 1);
    }

    // 0x002c8fe0: find the two longest runs of unused byte values.
    wr32(c, s.wrapping_add(CLUES), 0);
    wr32(c, s.wrapping_add(DCLUES), 0);
    s2 = 0;
    let mut s0 = 0u32;
    loop {
        s3 = 0;
        let a0 = rd32(c, count_base.wrapping_add(s0.wrapping_mul(4)));
        let a2 = s0;
        let v0 = rd32(c, count_base.wrapping_add(s2.wrapping_mul(4)));
        if lt_sx(a0, v0) {
            s2 = s0;
        }
        let live = a0 != 0;
        let v0b;
        if live {
            v0b = rd32(c, s.wrapping_add(DCLUES));
        } else if !(s0 < 0x100) {
            v0b = rd32(c, s.wrapping_add(DCLUES));
        } else {
            let mut v1 = count_base.wrapping_add(s0.wrapping_add(1).wrapping_mul(4));
            loop {
                s3 = s3.wrapping_add(1);
                let val = rd32(c, v1);
                s0 = s0.wrapping_add(1);
                if val != 0 {
                    break;
                }
                if !(s0 < 0x100) {
                    break;
                }
                v1 = v1.wrapping_add(4);
                if event_due(c) {
                    deliver_event_here(c, 0x002c_9020);
                }
            }
            v0b = rd32(c, s.wrapping_add(DCLUES));
        }
        if !lt_sx(s3, v0b) {
            let clues = rd32(c, s.wrapping_add(CLUES));
            wr32(c, s.wrapping_add(DCLUE), a2);
            let lt2 = lt_sx(s3, clues);
            wr32(c, s.wrapping_add(DCLUES), s3);
            if !lt2 {
                let old_clue = rd32(c, s.wrapping_add(CLUE));
                wr32(c, s.wrapping_add(DCLUES), clues);
                wr32(c, s.wrapping_add(DCLUE), old_clue);
                wr32(c, s.wrapping_add(CLUE), a2);
                wr32(c, s.wrapping_add(CLUES), s3);
            }
        }
        s0 = s0.wrapping_add(1);
        if !lt_sx(s0, 0x100) {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x002c_8fe0);
        }
    }

    // Flag ladders: opt bit 5 bumps clue when empty; bits 0-2 gate clue/delta choices.
    let skip_flag_update = opt_small == 0;
    let mut v0_flag = inv_opt & 0x2;
    if !skip_flag_update {
        let clues = rd32(c, s.wrapping_add(CLUES));
        if clues == 0 {
            wr32(c, s.wrapping_add(CLUE), s2);
            wr32(c, s.wrapping_add(CLUES), 1);
        }
        v0_flag = inv_opt & 0x2;
    }
    let skip_levels = v0_flag == 0;
    let mut v0_after = inv_opt & 0x4;
    if !skip_levels {
        let clues = rd32(c, s.wrapping_add(CLUES));
        let single_level = lt_sx(clues, 0x2);
        let mut v0_lv = inv_opt & 0x1;
        if !single_level {
            wr32(c, s.wrapping_add(CLUES), 1);
            v0_lv = inv_opt & 0x1;
        }
        if v0_lv != 0 {
            wr32(c, s.wrapping_add(CLUES), 0);
        }
        v0_after = inv_opt & 0x4;
    }
    if v0_after != 0 {
        wr32(c, s.wrapping_add(DCLUES), 0);
    } else {
        let dclues = rd32(c, s.wrapping_add(DCLUES));
        let clues_v;
        if lt_sx(dclues, 0xb) {
            clues_v = rd32(c, s.wrapping_add(CLUES));
        } else {
            let a2s = rd32(c, s.wrapping_add(CLUE));
            let s3s = rd32(c, s.wrapping_add(CLUES));
            let v0s = rd32(c, s.wrapping_add(DCLUE));
            wr32(c, s.wrapping_add(CLUES), dclues);
            wr32(c, s.wrapping_add(CLUE), v0s);
            wr32(c, s.wrapping_add(DCLUE), a2s);
            wr32(c, s.wrapping_add(DCLUES), s3s);
            clues_v = rd32(c, s.wrapping_add(CLUES));
        }
        let a0h = rd32(c, s.wrapping_add(DCLUES));
        let cond_h = lt_sx(clues_v.wrapping_shl(2), a0h);
        let v0q = a0h >> 2;
        if cond_h {
            let v1d = rd32(c, s.wrapping_add(DCLUE));
            let a0new = a0h.wrapping_sub(v0q);
            wr32(c, s.wrapping_add(CLUES), v0q);
            let v1new = v1d.wrapping_add(a0new);
            wr32(c, s.wrapping_add(DCLUES), a0new);
            wr32(c, s.wrapping_add(CLUE), v1new);
        }
    }

    // 0x002c92c0: map the frequent deltas into the delta clue range.
    let mut threshold = 0u32;
    let dclues0 = rd32(c, s.wrapping_add(DCLUES));
    if dclues0 != 0 {
        let remaining = rd32(c, s.wrapping_add(ULEN));
        let sign = dclues0 >> 31;
        threshold = divu(remaining, 25);
        let v0a = ((dclues0.wrapping_add(sign)) as i32 >> 1) as u32;
        let mind = 0u32.wrapping_sub(v0a);
        let maxd = dclues0.wrapping_add(mind);
        wr32(c, s.wrapping_add(MINDELTA), mind);
        wr32(c, s.wrapping_add(MAXDELTA), maxd);
        if maxd != 0 {
            let mut a1p = 0u32;
            let mut a0p = count_base.wrapping_add(0x404);
            let mut s0p = 1u32;
            loop {
                let v1 = rd32(c, a0p);
                let v0r;
                if lt_sx(threshold, v1) {
                    let dclue = rd32(c, s.wrapping_add(DCLUE));
                    let addr = count_base.wrapping_add(dclue.wrapping_add(a1p).wrapping_mul(4));
                    wr32(c, addr, v1);
                    v0r = rd32(c, s.wrapping_add(MAXDELTA));
                } else {
                    v0r = rd32(c, s.wrapping_add(MAXDELTA));
                }
                s0p = s0p.wrapping_add(1);
                a1p = a1p.wrapping_add(2);
                a0p = a0p.wrapping_add(4);
                if lt_sx(v0r, s0p) {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x002c_9198);
                }
            }
        }
        // 0x002c922c: pin the high edge.
        let mind_now = rd32(c, s.wrapping_add(MINDELTA));
        if mind_now != 0 {
            let mut a1h = 0u32;
            let mut a0h = count_base.wrapping_add(0x7fc);
            let mut s0h = 1u32;
            loop {
                let v1 = rd32(c, a0h);
                let v0r;
                if lt_sx(threshold, v1) {
                    let dclue = rd32(c, s.wrapping_add(DCLUE));
                    let addr = count_base
                        .wrapping_add(dclue.wrapping_add(a1h).wrapping_add(1).wrapping_mul(4));
                    wr32(c, addr, v1);
                    v0r = rd32(c, s.wrapping_add(MINDELTA));
                } else {
                    v0r = rd32(c, s.wrapping_add(MINDELTA));
                }
                s0h = s0h.wrapping_add(1);
                a1h = a1h.wrapping_add(2);
                let neg = 0u32.wrapping_sub(v0r);
                a0h = a0h.wrapping_sub(4);
                if lt_sx(neg, s0h) {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x002c_91e8);
                }
            }
        }
        // 0x002c9264: find the last live level below the selector.
        let dclues = rd32(c, s.wrapping_add(DCLUES));
        s3 = 0;
        let mut s0l = 0u32;
        if dclues != 0 {
            let dclue = rd32(c, s.wrapping_add(DCLUE));
            let mut v1 = count_base.wrapping_add(dclue.wrapping_mul(4));
            loop {
                let v0l = rd32(c, v1);
                if v0l != 0 {
                    s3 = s0l;
                }
                s0l = s0l.wrapping_add(1);
                let more = lt_sx(s0l, dclues);
                v1 = v1.wrapping_add(4);
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x002c_9248);
                }
            }
        }
        // 0x002c92a0: rebalance the window around the last live level.
        let v0 = rd32(c, s.wrapping_add(DCLUES));
        let v1 = rd32(c, s.wrapping_add(DCLUE));
        let a0r = v0.wrapping_sub(s3);
        let a1r = rd32(c, s.wrapping_add(CLUE));
        let t0r = a0r.wrapping_sub(1);
        let v0n = v0.wrapping_sub(t0r);
        let v1n = v1.wrapping_add(v0n).wrapping_add(t0r);
        wr32(c, s.wrapping_add(DCLUES), v0n);
        if a1r == v1n {
            let clues = rd32(c, s.wrapping_add(CLUES));
            let v1c = a1r.wrapping_sub(t0r);
            wr32(c, s.wrapping_add(CLUE), v1c);
            let v0c = clues.wrapping_add(t0r);
            wr32(c, s.wrapping_add(CLUES), v0c);
        }
        let v1h = rd32(c, s.wrapping_add(DCLUES));
        let v0h = ((v1h.wrapping_add(v1h >> 31) as i32) >> 1) as u32;
        let v0h = 0u32.wrapping_sub(v0h);
        let v1h2 = v1h.wrapping_add(v0h);
        wr32(c, s.wrapping_add(MINDELTA), v0h);
        wr32(c, s.wrapping_add(MAXDELTA), v1h2);
    }

    // 0x002c930c: copy the windowed levels to the code table.
    let clues_copy = rd32(c, s.wrapping_add(CLUES));
    if clues_copy != 0 {
        let mut s0c = 0u32;
        let a2c = count_base;
        let mut a1c = count_base.wrapping_add(0x800);
        loop {
            let clue = rd32(c, s.wrapping_add(CLUE));
            let a0v = rd32(c, a1c);
            let addr = a2c.wrapping_add(clue.wrapping_add(s0c).wrapping_mul(4));
            s0c = s0c.wrapping_add(1);
            wr32(c, addr, a0v);
            let clues_now = rd32(c, s.wrapping_add(CLUES));
            let more = lt_sx(s0c, clues_now);
            a1c = a1c.wrapping_add(4);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x002c_92e0);
            }
        }
    }

    // 0x002c9314: first table build, then price the run codes.
    gcall(c, HUFF_MAKETREE, [s])?;
    let clues_lc = rd32(c, s.wrapping_add(CLUES));
    if clues_lc >= 2 {
        let mut s0lc = 1u32;
        if lt_sx(s0lc, clues_lc) {
            let s6 = 0x8u32;
            let mut v0lc = rd32(c, s.wrapping_add(CLUE));
            loop {
                let a2lc = s0lc.wrapping_sub(1);
                let v1chk = lt_sx(a2lc, 0x9);
                v0lc = v0lc.wrapping_add(s0lc);
                let t_lc = if !v1chk { s6 } else { a2lc };
                let addr = count_base.wrapping_add(v0lc.wrapping_mul(4));
                let count_val = rd32(c, addr);
                if count_val != 0 {
                    let cost = gcall(c, HUFF_MINREP, [s, s0lc, t_lc])?;
                    let idx = rd32(c, s.wrapping_add(CLUE)).wrapping_add(s0lc);
                    let bits = rd32(c, bits_base.wrapping_add(idx.wrapping_mul(4)));
                    let cnt_base = count_base.wrapping_add(idx.wrapping_mul(4));
                    if !lt_sx(bits, cost) {
                        wr32(c, cnt_base, 0);
                    } else {
                        let old_count = rd32(c, cnt_base);
                        let half = s0lc >> 1;
                        let prod = old_count.wrapping_mul(cost.wrapping_sub(bits));
                        if lt_sx(prod, half) {
                            wr32(c, cnt_base, 0);
                        }
                    }
                }
                let clues_now = rd32(c, s.wrapping_add(CLUES));
                s0lc = s0lc.wrapping_add(1);
                let more = lt_sx(s0lc, clues_now);
                if !more {
                    break;
                }
                v0lc = rd32(c, s.wrapping_add(CLUE));
                if event_due(c) {
                    deliver_event_here(c, 0x002c_9340);
                }
            }
        }
    }

    // 0x002c93d8: save byte counts aside and clear the working tables.
    let mut hist = [0u32; 512];
    let mut s0cl = 0u32;
    loop {
        let off = s0cl.wrapping_mul(4);
        let v = rd32(c, count_base.wrapping_add(off));
        wr32(c, count_base.wrapping_add(off), 0);
        hist[s0cl as usize] = v;
        wr32(c, count_base.wrapping_add(0x400).wrapping_add(off), 0);
        wr32(c, count_base.wrapping_add(0x800).wrapping_add(off), 0);
        s0cl = s0cl.wrapping_add(1);
        if !(s0cl < 0x100) {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x002c_93d8);
        }
    }

    // 0x002c9428: recount with the chosen clues, charging run costs and filing the delta index.
    src_ptr = rd32(c, s.wrapping_add(SRC));
    let mut src_end2 = rd32(c, s.wrapping_add(SRC_END));
    fill = 0x100;
    if lt_sx(src_ptr, src_end2) {
        loop {
            let mut byte = rd8(c, src_ptr);
            src_ptr = src_ptr.wrapping_add(1);
            if byte == fill {
                let limit = src_ptr.wrapping_add(0x7530);
                s3 = 0;
                let end = if lt_sx(src_end2, limit) {
                    src_end2
                } else {
                    limit
                };
                let clues_run = rd32(c, s.wrapping_add(CLUES));
                let fill_off = byte.wrapping_shl(2);
                if lt_sx(src_ptr, end) {
                    byte = rd8(c, src_ptr);
                    loop {
                        s3 = s3.wrapping_add(1);
                        src_ptr = src_ptr.wrapping_add(1);
                        if byte == fill {
                            if lt_sx(src_ptr, end) {
                                byte = rd8(c, src_ptr);
                                if event_due(c) {
                                    deliver_event_here(c, 0x002c_9458);
                                }
                                continue;
                            }
                            break;
                        }
                        break;
                    }
                }
                // 0x002c9558: run costs.
                let bits_t = rd32(c, bits_base.wrapping_add(fill_off));
                let mut t6 = 0x7d00u32;
                let mut t2 = 0x7d00u32;
                let t8 = s3.wrapping_mul(bits_t);
                if clues_run != 0 {
                    let clue = rd32(c, s.wrapping_add(CLUE));
                    let clue_off = clue.wrapping_shl(2);
                    let clue_hist = hist[clue as usize];
                    if clue_hist != 0 {
                        if !lt_sx(s3, 0xfc) {
                            t6 = 0x14;
                        } else {
                            let bits_clue = rd32(c, bits_base.wrapping_add(clue_off));
                            let len_n =
                                rd32(c, s.wrapping_add(REPBITS).wrapping_add(s3.wrapping_mul(4)));
                            let v0 = len_n.wrapping_shl(1).wrapping_add(3);
                            t6 = bits_clue.wrapping_add(v0);
                        }
                    }
                    let single_level = lt_sx(clues_run, 0x2);
                    if !single_level {
                        let mut t0 = s3;
                        let mut s2m = clues_run.wrapping_sub(1);
                        t2 = 0;
                        let _ = t2;
                        if s2m != 0 {
                            let mut idx = clue.wrapping_add(s2m);
                            loop {
                                let h = hist[idx as usize];
                                if h != 0 {
                                    let q = divu(t0, s2m);
                                    let bits_val =
                                        rd32(c, bits_base.wrapping_add(idx.wrapping_mul(4)));
                                    let p1 = q.wrapping_mul(s2m);
                                    let p2 = q.wrapping_mul(bits_val);
                                    t0 = t0.wrapping_sub(p1);
                                    t2 = t2.wrapping_add(p2);
                                }
                                s2m = s2m.wrapping_sub(1);
                                idx = idx.wrapping_sub(1);
                                if s2m == 0 {
                                    break;
                                }
                                if event_due(c) {
                                    deliver_event_here(c, 0x002c_9508);
                                }
                            }
                        }
                        if t0 != 0 {
                            t2 = 0x7d00;
                        }
                    }
                }
                // 0x002c9580: keep the cheaper run cost.
                let skip_cheaper = lt_sx(t6, t8);
                let v0_ct = lt_sx(t6, t2);
                let mut to_delta = false;
                if !skip_cheaper {
                    let skip_store = lt_sx(t2, t8);
                    if !skip_store {
                        let addr = count_base.wrapping_add(fill_off);
                        let v = rd32(c, addr).wrapping_add(s3);
                        wr32(c, addr, v);
                        to_delta = true;
                    }
                }
                if !to_delta {
                    if v0_ct {
                        let clue = rd32(c, s.wrapping_add(CLUE));
                        let addr = count_base.wrapping_add(clue.wrapping_mul(4));
                        let v = rd32(c, addr).wrapping_add(1);
                        wr32(c, addr, v);
                        to_delta = true;
                    } else {
                        s2 = clues_run.wrapping_sub(1);
                    }
                }
                if !to_delta {
                    let mut t0 = s3;
                    if s2 != 0 {
                        t2 = 0;
                        let _ = t2;
                        let t1_base = count_base;
                        let mut v0_clue = rd32(c, s.wrapping_add(CLUE));
                        loop {
                            v0_clue = v0_clue.wrapping_add(s2);
                            let a3 = v0_clue.wrapping_shl(2);
                            if hist[v0_clue as usize] != 0 {
                                let q = divu(t0, s2);
                                let cnt_addr = t1_base.wrapping_add(a3);
                                let cur = rd32(c, cnt_addr);
                                let prod = q.wrapping_mul(s2);
                                let newv = cur.wrapping_add(q);
                                wr32(c, cnt_addr, newv);
                                t0 = t0.wrapping_sub(prod);
                                s2 = s2.wrapping_sub(1);
                            } else {
                                s2 = s2.wrapping_sub(1);
                            }
                            if s2 == 0 {
                                break;
                            }
                            v0_clue = rd32(c, s.wrapping_add(CLUE));
                            if event_due(c) {
                                deliver_event_here(c, 0x002c_95b8);
                            }
                        }
                    }
                }
            }
            // 0x002c96cc: pick the delta index for this byte.
            let dclues_now = rd32(c, s.wrapping_add(DCLUES));
            let t0_diff = byte.wrapping_sub(fill);
            let v1_idx;
            if dclues_now == 0 {
                v1_idx = byte.wrapping_shl(2);
            } else {
                let maxd = rd32(c, s.wrapping_add(MAXDELTA));
                let cond1 = (maxd as i32) < (t0_diff as i32);
                s2 = 0;
                let mut di = 0u32;
                if !cond1 {
                    let mind = rd32(c, s.wrapping_add(MINDELTA));
                    let below = (t0_diff as i32) < (mind as i32);
                    let v0_minus1 = t0_diff.wrapping_sub(1);
                    if !below {
                        let dclue = rd32(c, s.wrapping_add(DCLUE));
                        di = v0_minus1.wrapping_shl(1).wrapping_add(dclue);
                        if byte < fill {
                            let v0 = fill
                                .wrapping_sub(byte)
                                .wrapping_sub(1)
                                .wrapping_shl(1)
                                .wrapping_add(dclue);
                            di = v0.wrapping_add(1);
                        }
                        let t2off = di.wrapping_shl(2);
                        let hist_val = hist[di as usize];
                        let cond = lt_sx(threshold, hist_val);
                        let t1off = byte.wrapping_shl(2);
                        if cond {
                            let bits_di = rd32(c, bits_base.wrapping_add(t2off));
                            let hist_byte = hist[byte as usize];
                            let bits_byte = rd32(c, bits_base.wrapping_add(t1off));
                            let mut m = 1u32;
                            if lt_sx(0x3, hist_byte) {
                                m = 0;
                            }
                            if lt_sx(bits_di, bits_byte) {
                                m = m.wrapping_add(1);
                            }
                            if bits_di == bits_byte {
                                let cdi = rd32(c, count_base.wrapping_add(t2off));
                                let cbyte = rd32(c, count_base.wrapping_add(t1off));
                                if lt_sx(cbyte, cdi) {
                                    m = m.wrapping_add(1);
                                }
                            }
                            s2 = m;
                        }
                    }
                }
                v1_idx = if s2 != 0 {
                    di.wrapping_shl(2)
                } else {
                    byte.wrapping_shl(2)
                };
            }
            let addr = count_base.wrapping_add(v1_idx);
            let v = rd32(c, addr).wrapping_add(1);
            wr32(c, addr, v);
            src_end2 = rd32(c, s.wrapping_add(SRC_END));
            fill = byte;
            if !lt_sx(src_ptr, src_end2) {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x002c_9428);
            }
        }
    }

    // Flag-gated clue count bump.
    if opt_small != 0 {
        let clue = rd32(c, s.wrapping_add(CLUE));
        let addr = count_base.wrapping_add(clue.wrapping_mul(4));
        let v = rd32(c, addr).wrapping_add(1);
        wr32(c, addr, v);
    }

    // 0x002c9718: second table build, then limit code lengths to `chainsaw`.
    gcall(c, HUFF_MAKETREE, [s])?;
    wr32(c, s.wrapping_add(CHAINUSED), 0);
    if small {
        let t3 = count_base;
        let t5 = count_base;
        let t0 = bits_base;
        let t4 = bits_base;
        loop {
            let mut a2 = 0u32;
            s0 = 0;
            let mut a1p = t0;
            let mut a0p = t3;
            loop {
                let v0c = rd32(c, a0p);
                if v0c != 0 {
                    let v1b = rd32(c, a1p);
                    if !lt_sx(v1b, a2) {
                        s2 = s3;
                        a2 = v1b;
                        s3 = s0;
                        s0 = s0.wrapping_add(1);
                    } else {
                        s0 = s0.wrapping_add(1);
                    }
                } else {
                    s0 = s0.wrapping_add(1);
                }
                a1p = a1p.wrapping_add(4);
                let more = lt_sx(s0, 0x100);
                a0p = a0p.wrapping_add(4);
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x002c_9750);
                }
            }
            let proceed = lt_sx(chainsaw, a2);
            a2 = 0;
            if !proceed {
                break;
            }
            let t2 = s2.wrapping_shl(2);
            let t1 = s3.wrapping_shl(2);
            let mut scan_win = true;
            let count0 = rd32(c, count_base);
            if count0 != 0 {
                let bits0 = rd32(c, bits_base);
                if lt_sx(bits0, chainsaw) {
                    s0 = a2;
                    let _ = s0;
                    scan_win = false;
                }
            }
            if scan_win {
                a2 = a2.wrapping_add(1);
                loop {
                    if !lt_sx(a2, 0x100) {
                        break;
                    }
                    let a0off = a2.wrapping_shl(2);
                    let v1c = rd32(c, t3.wrapping_add(a0off));
                    if v1c != 0 {
                        let v0b = rd32(c, t0.wrapping_add(a0off));
                        if lt_sx(v0b, chainsaw) {
                            break;
                        }
                    }
                    a2 = a2.wrapping_add(1);
                    if event_due(c) {
                        deliver_event_here(c, 0x002c_97bc);
                    }
                }
            }
            s0 = a2;
            let scan_codes = lt_sx(s0, 0x100);
            let v0off = s0.wrapping_shl(2);
            if scan_codes {
                let mut a3p = t5.wrapping_add(v0off);
                let mut a1p2 = t4.wrapping_add(v0off);
                loop {
                    let v0c = rd32(c, a3p);
                    if v0c == 0 {
                        s0 = s0.wrapping_add(1);
                    } else {
                        let a0b = rd32(c, a1p2);
                        let code_live = lt_sx(a0b, chainsaw);
                        let v0off2 = a2.wrapping_shl(2);
                        if code_live {
                            let v1b = rd32(c, bits_base.wrapping_add(v0off2));
                            if lt_sx(v1b, a0b) {
                                a2 = s0;
                            }
                        }
                        s0 = s0.wrapping_add(1);
                    }
                    a1p2 = a1p2.wrapping_add(4);
                    let more = lt_sx(s0, 0x100);
                    a3p = a3p.wrapping_add(4);
                    if !more {
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, 0x002c_9808);
                    }
                }
            }
            let v1addr = t0.wrapping_add(a2.wrapping_shl(2));
            let a1addr = t0.wrapping_add(t1);
            let a0addr = t0.wrapping_add(t2);
            let bits_t_old = rd32(c, v1addr);
            let newv = bits_t_old.wrapping_add(1);
            wr32(c, v1addr, newv);
            wr32(c, a1addr, newv);
            let bits_m = rd32(c, a0addr).wrapping_sub(1);
            wr32(c, a0addr, bits_m);
            wr32(c, s.wrapping_add(CHAINUSED), chainsaw);
            if event_due(c) {
                deliver_event_here(c, 0x002c_9740);
            }
        }
    }

    // 0x002c98ac: stamp every code length to 8 when opt bit 3 is clear.
    s0 = 0;
    if (inv_opt & 0x8) != 0 {
        let a2 = 8u32;
        let mut v1 = bits_base;
        loop {
            wr32(c, v1, a2);
            s0 = s0.wrapping_add(1);
            let more = lt_sx(s0, 0x100);
            v1 = v1.wrapping_add(4);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x002c_9890);
            }
        }
    }
    // 0x002c98b8: zero the 17 length counts.
    let mut v1l = len_tab;
    s0 = 0;
    loop {
        wr32(c, v1l, 0);
        s0 = s0.wrapping_add(1);
        let more = lt_sx(s0, 0x11);
        v1l = v1l.wrapping_add(4);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x002c_98b8);
        }
    }
    // 0x002c98e0: histogram the code lengths per length value.
    s0 = 0;
    let mut a0_bits = bits_base;
    loop {
        let v1b = rd32(c, a0_bits);
        let cond = lt_sx(v1b, 0x11);
        let off = v1b.wrapping_shl(2);
        if cond {
            let addr = len_tab.wrapping_add(off);
            let v = rd32(c, addr).wrapping_add(1);
            wr32(c, addr, v);
        }
        s0 = s0.wrapping_add(1);
        let more = lt_sx(s0, 0x100);
        a0_bits = a0_bits.wrapping_add(4);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x002c_98e0);
        }
    }
    // 0x002c9928: emit the order list for each seen length.
    let t1_len = len_tab;
    let t0_bits = bits_base;
    s2 = 0;
    s3 = 1;
    let mut sort_k = 0u32;
    let mut v0_off = s3.wrapping_shl(2);
    loop {
        let v0 = t1_len.wrapping_add(v0_off);
        let v1b = rd32(c, v0);
        let a3 = s3.wrapping_add(1);
        if v1b != 0 {
            let mut a2 = 0u32;
            let mut a0p = t0_bits;
            let mut v1p = s.wrapping_add(SORTPTR).wrapping_add(sort_k.wrapping_mul(4));
            loop {
                let v0b = rd32(c, a0p);
                if v0b == s3 {
                    wr32(c, v1p, a2);
                    sort_k = sort_k.wrapping_add(1);
                    v1p = v1p.wrapping_add(4);
                }
                a2 = a2.wrapping_add(1);
                let more = lt_sx(a2, 0x100);
                a0p = a0p.wrapping_add(4);
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x002c_9948);
                }
            }
            s2 = s3;
        }
        s3 = a3;
        let more_len = lt_sx(s3, 0x11);
        v0_off = s3.wrapping_shl(2);
        if !more_len {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x002c_9928);
        }
    }
    // 0x002c9a14: emit the pending order-list counts and assign canonical codes.
    let codes = rd32(c, s.wrapping_add(CODES));
    let mut t0 = 0u32;
    wr32(c, s.wrapping_add(MOSTBITS), s2);
    s3 = 0;
    s0 = 0;
    if codes != 0 {
        let t2 = s.wrapping_add(SORTPTR);
        let a0_codes = s.wrapping_add(PATTERNARRAY);
        loop {
            let v0off = s0.wrapping_shl(2);
            let v0addr = t2.wrapping_add(v0off);
            let a2sym = rd32(c, v0addr);
            let a3off = a2sym.wrapping_shl(2);
            let v1addr = t0_bits.wrapping_add(a3off);
            let bitsval = rd32(c, v1addr);
            let cond = lt_sx(s3, bitsval);
            let a1_next = s0.wrapping_add(1);
            if cond {
                let len = rd32(c, bits_base.wrapping_add(a3off));
                loop {
                    s3 = s3.wrapping_add(1);
                    let more = lt_sx(s3, len);
                    t0 = t0.wrapping_shl(1);
                    if !more {
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, 0x002c_99d8);
                    }
                }
            }
            let v0off2 = a2sym.wrapping_shl(2);
            s0 = a1_next;
            let v0addr2 = a0_codes.wrapping_add(v0off2);
            wr32(c, v0addr2, t0);
            let codes_now = rd32(c, s.wrapping_add(CODES));
            let more = lt_sx(s0, codes_now);
            t0 = t0.wrapping_add(1);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x002c_99a8);
            }
        }
    }
    Ok(())
}

fn a_huff_analysis(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let s = arg(c, 0);
    let opt = arg(c, 1);
    let chainsaw = arg(c, 2);
    if huff_analysis(c, s, opt, chainsaw).is_ok() {
        set_ret(c, 0);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(0x002c_8e48, a_huff_analysis, "HUFF_analysis")];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{Rng, DATA, SP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA};

    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row `misc_20`).
    const GATE: u32 = DATA + 0x4a40;
    const MAGIC: u32 = 0x5e32_0035;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIX: u32 = DATA + 0x174_0000;
    const S: u32 = FIX + 0x1000;
    const IN: u32 = FIX + 0x10000;

    fn prepare(c: &mut Cpu, seed: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002c_8e48, 0);
        c.pc = 0x002c_8e48;
        c.g[RA][0] = 0x0040_1234;
        c.bus.write32(GATE, MAGIC);
        r
    }

    /// Analysis state: a zeroed encoder context, number-table lengths, dirty pattern words,
    /// input bytes with runs/deltas/empty/short/long classes, varied `opt`, `chainsaw` and
    /// `ulen` fields.
    ///
    /// Reaches: empty and nonempty input; normal bytes, short runs, long runs (>=255) and the
    /// 30000-byte run window; mode-select live counts and zero scans incl. the 256 end;
    /// clue/delta swaps, halving, pin_low/pin_high (threshold true/false), last-live and
    /// rebalance; level_cost empty/nonempty levels with HUFF_minrep; rescan run/no-run,
    /// clues==0/!=0, table_empty, long-run 252 arm, split_cost, spread, all delta-index arms
    /// (outside window above/below, inside, threshold test, byte/hist comparisons); both
    /// HUFF_maketree calls; small-flag immediate fix-up exit and the chainsaw-gated adjustment
    /// loop for low chainsaw values when the tree is deeper than chainsaw; stamp-band/keep
    /// path; length histogram/order list and canonical code assignment. Not reached: an unwind
    /// inside HUFF_maketree/HUFF_minrep (real callees do not unwind on these states).
    fn setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed);
        for i in 0..0xc7bu32 {
            c.bus.write32(S + 4 * i, 0);
        }
        // Number-table lengths and dirty pattern words (analysis reads len[n]).
        for i in 0..252u32 {
            c.bus.write32(S + REPBITS + 4 * i, 1 + (i % 7));
        }
        for i in 0..256u32 {
            c.bus.write32(S + PATTERNARRAY + 4 * i, 0x100 + i);
        }
        // Initial clue/dclue words are read by the mode-select swap.
        c.bus.write32(S + CLUE, 0xa5 ^ (seed & 3));
        c.bus.write32(S + DCLUE, 0x5a ^ (seed & 7));
        let ulens = [0u32, 1, 5, 25, 100, 1000, 100_000];
        c.bus.write32(S + ULEN, ulens[((seed / 7) % 7) as usize]);

        let special = seed == 95;
        let class = if special {
            8u8
        } else {
            match seed % 8 {
                0 => 0u8,                   // empty
                1 => 1u8,                   // 1-3 bytes
                2 => 2u8,                   // 0x10/0x80 with repeats
                3 => 3u8,                   // random 64
                4 if seed % 64 == 4 => 4u8, // 30050-byte run
                5 => 5u8,                   // short all-same run
                6 => 6u8,                   // 0x10/0x80 ramp
                _ => 7u8,                   // ramp 72
            }
        };
        let len: u32 = match class {
            0 => 0,
            1 => 1 + (seed % 3),
            2 => 8,
            3 => 64,
            4 => 30050,
            5 => 16,
            6 => 72,
            8 => 15,
            _ => 72,
        };
        const FIX_LOOP: [u8; 15] = [
            0x10, 0x20, 0x10, 0x30, 0x10, 0x20, 0x10, 0x40, 0x10, 0x20, 0x10, 0x30, 0x10, 0x20,
            0x10,
        ];
        for i in 0..len {
            let b = match class {
                0 => 0,
                1 => 0x41 + (seed % 5) as u8,
                2 => match i % 4 {
                    0 | 1 => 0x10,
                    _ => 0x80,
                },
                3 => (r.next_u32() & 0xff) as u8,
                4 => 0x00,
                5 => 0x7f,
                6 => {
                    if i % 3 == 0 {
                        0x10
                    } else {
                        0x80
                    }
                }
                8 => FIX_LOOP[i as usize],
                _ => (i.wrapping_mul(37).wrapping_add(11) & 0xff) as u8,
            };
            c.bus.write8(IN + i, b);
        }
        c.bus.write32(S + SRC, IN);
        c.bus.write32(S + SRC_END, IN + len);

        let opts = [
            0x00u32, 0x01, 0x02, 0x04, 0x06, 0x07, 0x20, 0x21, 0x24, 0x26, 0x27, 0x2f, 0x3f, 0x0c,
            0x0d, 0x2c,
        ];
        let opt = if special {
            0
        } else if class == 0 {
            // Empty input: opt bit 5 bumps count[clue] before the second maketree, and
            // bits 1/2 keep the clue run selected so both trees have one live symbol.
            0x22
        } else {
            opts[(seed as usize / 6 + seed as usize) % opts.len()]
        };
        let chainsaws = [0x63u32, 0x64, 0x100, 0x62, 0x65, 0x200, 0x66];
        let chainsaw = if special {
            2
        } else {
            chainsaws[(seed as usize / 3 + seed as usize) % chainsaws.len()]
        };
        c.g[A0][0] = S as u64;
        c.g[A1][0] = opt as u64;
        c.g[A2][0] = chainsaw as u64;
    }

    fn old_huff_analysis(c: &mut Cpu) {
        ssx3_ee::s09::f_002c8e48__generated(c);
    }

    fn new_huff_analysis(c: &mut Cpu) {
        a_huff_analysis(c);
    }

    #[test]
    fn huff_analysis_boundary() {
        // The old body opens a 0x8c0 guest frame and calls the register-level
        // HUFF_maketree/HUFF_minrep bodies (0x860 frame and recursive 0x40 HUFF_treechase frames),
        // so its stack spills below the oracle's default SP-0x1000 window; the typed body has no
        // outer frame and never touches that deeper scratch. Skip the whole old stack extent
        // (0x8c0 + 0x860 + up to 255 recursive 0x40 frames < 0x6000).
        fakes::boundary_mapped(
            old_huff_analysis,
            new_huff_analysis,
            96,
            &|c, seed| {
                setup(c, seed);
            },
            |_, _| fakes::Map::Keep,
            &[(SP - 0x6000)..(SP - 0x1000)],
        );
    }
}
