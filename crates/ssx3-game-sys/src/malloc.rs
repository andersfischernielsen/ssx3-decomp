//! newlib's allocator (`mallocr.c`, dlmalloc 2.6 with 16-byte alignment), as typed Rust:
//! `malloc`/`free` (the locking wrappers), `_malloc_r`, `_free_r`, `_realloc_r`, `_calloc_r`,
//! `malloc_extend_top`, `malloc_trim`, `_Bfree`, `_sbrk_r` and `_sbrk`.
//!
//! The heap stays where the compiled code and the game's own pool allocator read it: the bin
//! array `av_` (`0x454ce8`: `bin_at(i)` is the fake chunk at `av_ + 8 * i`, `bin_at(0)->fd` is
//! `top`, `bin_at(0)->size` is `binblocks`, `bin_at(1)` is `last_remainder`), the chunks
//! (`prev_size`, `size`, `fd`, `bk`) and the statistics words (`trim_threshold`, `top_pad`,
//! `sbrk_base`, the footprint highs). Those are accessed through named offsets.
//!
//! What it does not reproduce: cycle charges, the stack frames and the scratch registers of the
//! old bodies, and the event checks at the back edges of their loops (native code charges no
//! cycles, so an event can only be delivered at a call). Sizes and pointers keep the 64-bit
//! sign-extended register values the compiled code compares (`addu`/`subu` below), so odd
//! requests (sizes with the top bit set) take the same paths.
//!
//! `__malloc_lock`/`__malloc_unlock`, `memset`, `memcpy`, `__udivdi3`, `__muldi3`,
//! `EndOfHeap` and `__getreent` are still called by address.

use crate::abi::ret;
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};

type R<T> = Result<T, Unwound>;

const NONE: [u32; 0] = [];

// ---------------------------------------------------------------------------
// Addresses.

/// `av_`, the bin array.
const AV: u32 = 0x0045_4ce8;
/// `struct malloc_chunk`: `prev_size` (the free predecessor's size, the chunk's foot), `size`
/// (with `PREV_INUSE`), and the bin links.
const PREV_SIZE: u32 = 0x0;
const SIZE: u32 = 0x4;
const FD: u32 = 0x8;
const BK: u32 = 0xc;
/// `chunk2mem`: the user pointer starts past `prev_size` and `size`.
const MEM: u32 = 0x8;
/// Bytes per bin (`fd` and `bk` of the fake chunk).
const BIN_STRIDE: u64 = 8;
/// The previous chunk is in use (bit 0 of `size`).
const PREV_INUSE: u64 = 1;
/// `chunksize` mask, `~(PREV_INUSE | IS_MMAPPED)`, sign-extended.
const SIZE_MASK: u64 = 0xffff_ffff_ffff_fffc;
/// The smallest chunk, and the remainder below which a chunk is used whole.
const MINSIZE: u64 = 0x10;
const ALIGN_MASK: u64 = 0xf;
/// `request2size`: `bytes + SIZE_SZ + MALLOC_ALIGN_MASK`, aligned down.
const REQUEST_PAD: u64 = 4 + ALIGN_MASK;
/// Chunks below this go to the exact-size bins; a request is small below it minus the width.
const MAX_SMALLBIN_SIZE: u64 = 0x200;
const SMALLBIN_WIDTH: u64 = 8;
/// Below this bin index the block scan steps two bins at a time.
const MAX_SMALLBIN: i64 = 63;
/// Bins per `binblocks` bit.
const BINBLOCKWIDTH: u64 = 4;

/// Statistics words of the allocator: `trim_threshold` (64 bits), `top_pad` (64 bits),
/// `sbrk_base`, `max_sbrked_mem` and `max_total_mem` (64 bits), `sbrked_mem`.
const TRIM_THRESHOLD: u32 = 0x0045_50f0;
const TOP_PAD: u32 = 0x0045_50f8;
const SBRK_BASE: u32 = 0x0045_5100;
const MAX_SBRKED_MEM: u32 = 0x0045_5108;
const MAX_TOTAL_MEM: u32 = 0x0045_5110;
const SBRKED_MEM: u32 = 0x0045_5118;
/// The global reent pointer (`_impure_ptr`) the wrappers pass on.
const IMPURE_PTR: u32 = 0x0045_4944;
/// The game heap's break (`_sbrk`'s state) and the global `errno` the `_r` calls clear.
const BREAK: u32 = 0x0045_516c;
const REENT_ERRNO: u32 = 0x004a_5bb8;
/// `ENOMEM`.
const ENOMEM: u64 = 12;
/// Bit 16 of cop0 Status: interrupts enabled (`EIE`).
const EIE: u32 = 0x1_0000;

const END_OF_HEAP: u32 = 0x0042_3d80;
const GETREENT: u32 = 0x0041_5fb8;
const UDIVDI3: u32 = 0x0041_1538;
const MULDI3: u32 = 0x0041_14d0;

// ---------------------------------------------------------------------------
// Register-width helpers.

/// The sign-extended 32-bit sum, as `addu` leaves it in a 64-bit register.
fn addu(a: u64, b: u64) -> u64 {
    sx((a as u32).wrapping_add(b as u32))
}

/// The sign-extended 32-bit difference (`subu`).
fn subu(a: u64, b: u64) -> u64 {
    sx((a as u32).wrapping_sub(b as u32))
}

/// The word at `base + off` (`lw`, sign-extended).
fn lw(c: &mut Cpu, base: u64, off: u32) -> u64 {
    c.lw((base as u32).wrapping_add(off))
}

/// `sw v, off(base)`.
fn sw(c: &mut Cpu, base: u64, off: u32, v: u64) {
    c.sw((base as u32).wrapping_add(off), v)
}

/// A function's 32-bit result in `v0`, then back to the caller; an unwound call leaves
/// everything as it is.
fn fin(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        c.g[V0][0] = sx(v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// A function with no result.
fn fin0(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// A call with two full 64-bit register arguments (`__udivdi3`, `__muldi3`): its whole `v0`.
fn call64(c: &mut Cpu, f: u32, a0: u64, a1: u64) -> R<u64> {
    Ok(icall(c, f, &Args::whole(&[a0, a1, 0, 0]))?.v0)
}

/// `remainder_size = size - nb` as the compiled code forms it: a 64-bit signed value, negative
/// when the chunk is too small (the shortfall is taken in 32 bits).
fn remainder(size: u64, nb: u64) -> i64 {
    if size < nb {
        let shortfall = (nb as u32).wrapping_sub(size as u32) as u64;
        0u64.wrapping_sub(shortfall) as i64
    } else {
        sx((size as u32).wrapping_sub(nb as u32)) as i64
    }
}

/// `bin_index(size)` for a size of `MAX_SMALLBIN_SIZE` or more.
fn bin_index(size: u64) -> u64 {
    let size = size as u32;
    let class = size >> 9;
    if class == 0 {
        sx(size >> 3)
    } else if class < 5 {
        sx(size >> 6) + 56
    } else if class < 21 {
        sx(class) + 91
    } else if class < 85 {
        sx(size >> 12) + 110
    } else if class < 341 {
        sx(size >> 15) + 119
    } else if class < 1365 {
        sx(size >> 18) + 124
    } else {
        126
    }
}

/// `mark_binblock(idx)`: set the block's bit in `binblocks` (`bin_at(0)->size`).
fn mark_binblock(c: &mut Cpu, idx: u64) {
    let av = AV as u64;
    let blocks = lw(c, av, SIZE);
    let shift = (((idx as u32) as i32) >> 2) as u32 as u64 & 63;
    let bit = sx((1u64 << shift) as u32);
    sw(c, av, SIZE, blocks | bit);
}

/// `unlink(p)`: `FD = p->fd; BK = p->bk; FD->bk = BK; BK->fd = FD`.
fn unlink(c: &mut Cpu, p: u64) {
    let fd = lw(c, p, FD);
    let bk = lw(c, p, BK);
    sw(c, fd, BK, bk);
    sw(c, bk, FD, fd);
}

/// `frontlink(p, size)`: a small bin takes the chunk at its head; a large bin keeps its
/// chunks sorted (largest first) and marks its block when it was empty.
fn frontlink(c: &mut Cpu, p: u64, size: u64) {
    let av = AV as u64;
    let (bk, fd);
    if size < MAX_SMALLBIN_SIZE {
        let idx = sx((size as u32) >> 3);
        mark_binblock(c, idx);
        let bin = addu(sx((idx as u32) << 3), av);
        bk = bin;
        fd = lw(c, bin, FD);
    } else {
        let idx = bin_index(size);
        let bin = addu(sx((idx as u32) << 3), av);
        let mut f = lw(c, bin, FD);
        if f == bin {
            mark_binblock(c, idx);
            bk = bin;
            fd = f;
        } else if size >= lw(c, f, SIZE) & SIZE_MASK {
            bk = lw(c, f, BK);
            fd = f;
        } else {
            f = lw(c, f, FD);
            let behind = loop {
                if f == bin || size >= lw(c, f, SIZE) & SIZE_MASK {
                    break lw(c, f, BK);
                }
                f = lw(c, f, FD);
            };
            bk = behind;
            fd = f;
        }
    }
    sw(c, p, BK, bk);
    sw(c, p, FD, fd);
    sw(c, bk, FD, p);
    sw(c, fd, BK, p);
}

/// `set_inuse_bit_at_offset(victim, size)`: the next chunk's `PREV_INUSE`.
fn mark_next_in_use(c: &mut Cpu, victim: u64, size: u64) {
    let next = addu(victim, size);
    let head = lw(c, next, SIZE) | PREV_INUSE;
    sw(c, next, SIZE, head);
}

/// `MALLOC_UNLOCK; return chunk2mem(victim)`.
fn finish(c: &mut Cpu, _reent: u32, victim: u64) -> R<u32> {
    crate::fs::call_malloc_unlock(c)?;
    Ok(addu(victim, MEM as u64) as u32)
}

/// Unlink `victim`, mark the next chunk in use and return it (an exact fit).
fn take(c: &mut Cpu, reent: u32, victim: u64, size: u64) -> R<u32> {
    unlink(c, victim);
    mark_next_in_use(c, victim, size);
    finish(c, reent, victim)
}

/// The rest of a split chunk (`spare` bytes behind `victim + nb`) becomes the last remainder,
/// with its head and foot.
fn make_last_remainder(c: &mut Cpu, victim: u64, nb: u64, spare: i64) {
    let lr = addu(AV as u64, BIN_STRIDE);
    let spare = spare as u64;
    let rest = addu(victim, nb);
    let head = sx((spare | PREV_INUSE) as u32);
    let foot = sx(spare as u32);
    let next = addu(rest, foot);
    sw(c, lr, BK, rest);
    sw(c, lr, FD, rest);
    sw(c, rest, SIZE, head);
    sw(c, rest, FD, lr);
    sw(c, rest, BK, lr);
    sw(c, next, PREV_SIZE, foot);
}

// ---------------------------------------------------------------------------
// _malloc_r

/// `void *_malloc_r(struct _reent *r, size_t bytes)` (0x41dbf8): under `__malloc_lock`, round
/// the request to a chunk size `nb`, then take the first of: an exact fit from the small bin,
/// a fit from the request's large bin, the last remainder (re-split, used whole, or put back
/// in its bin), the best chunk of the first marked `binblocks` block at or past the request's
/// bin (split, the remainder becoming the last remainder), and finally the top chunk, grown
/// with `malloc_extend_top` when it is too small. Returns the chunk's memory, or NULL when the
/// heap cannot grow.
pub fn malloc_r(c: &mut Cpu, reent: u32, bytes: u32) -> R<u32> {
    let padded = addu(bytes as u64, REQUEST_PAD);
    let nb = if padded < MINSIZE + ALIGN_MASK {
        MINSIZE
    } else {
        padded & !ALIGN_MASK
    };
    crate::fs::call_malloc_lock(c)?;
    let av = AV as u64;

    // The request's own bin.
    let mut idx;
    if nb < MAX_SMALLBIN_SIZE - SMALLBIN_WIDTH {
        idx = sx((nb as u32) >> 3);
        let bin = addu(nb, av);
        let victim = lw(c, bin, BK);
        if victim != bin {
            let size = lw(c, victim, SIZE) & SIZE_MASK;
            return take(c, reent, victim, size);
        }
        idx = addu(idx, 2);
    } else {
        idx = bin_index(nb);
        let bin = addu(sx((idx as u32) << 3), av);
        let mut victim = lw(c, bin, BK);
        loop {
            if victim == bin {
                idx = addu(idx, 1);
                break;
            }
            let size = lw(c, victim, SIZE) & SIZE_MASK;
            let spare = remainder(size, nb);
            if spare >= MINSIZE as i64 {
                // Too big to use whole: the block scan splits it.
                break;
            }
            if spare >= 0 {
                return take(c, reent, victim, size);
            }
            victim = lw(c, victim, BK);
        }
    }

    // The last remainder.
    let lr = addu(av, BIN_STRIDE);
    let victim = lw(c, lr, FD);
    if victim != lr {
        let size = lw(c, victim, SIZE) & SIZE_MASK;
        let spare = remainder(size, nb);
        if spare >= MINSIZE as i64 {
            sw(c, victim, SIZE, nb | PREV_INUSE);
            make_last_remainder(c, victim, nb, spare);
            return finish(c, reent, victim);
        }
        sw(c, lr, BK, lr);
        sw(c, lr, FD, lr);
        if spare >= 0 {
            mark_next_in_use(c, victim, size);
            return finish(c, reent, victim);
        }
        frontlink(c, victim, size);
    }

    // The first marked block at or past the request's bin.
    let blocks = c.lwu((av as u32).wrapping_add(SIZE));
    let mut block = 1u64 << ((((idx as u32) as i32) >> 2) as u32 as u64 & 63);
    let mut found = false;
    if blocks >= block {
        if block & blocks != 0 {
            found = true;
        } else {
            block <<= 1;
            idx = addu(idx & !(BINBLOCKWIDTH - 1), BINBLOCKWIDTH);
            if block & blocks != 0 {
                found = true;
            } else {
                // `blocks` has a bit above `block`: the search ends within 64 steps.
                for _ in 0..64 {
                    block <<= 1;
                    idx = addu(idx, BINBLOCKWIDTH);
                    if block & blocks != 0 {
                        found = true;
                        break;
                    }
                }
            }
        }
    }
    if found {
        'blocks: loop {
            let startidx = idx;
            let first_bin = addu(av, sx((idx as u32) << 3));
            let mut bin = first_bin;
            let mut victim = lw(c, bin, BK);
            // The bins of the block.
            loop {
                let below_smallbins = (idx as i64) < MAX_SMALLBIN;
                if victim != bin {
                    let mut head = lw(c, victim, SIZE);
                    loop {
                        let size = head & SIZE_MASK;
                        let spare = remainder(size, nb);
                        if spare >= MINSIZE as i64 {
                            // Split it: the rest is the new last remainder.
                            let bk = lw(c, victim, BK);
                            let fd = lw(c, victim, FD);
                            sw(c, victim, SIZE, nb | PREV_INUSE);
                            sw(c, fd, BK, bk);
                            sw(c, bk, FD, fd);
                            make_last_remainder(c, victim, nb, spare);
                            return finish(c, reent, victim);
                        }
                        if spare >= 0 {
                            return take(c, reent, victim, size);
                        }
                        victim = lw(c, victim, BK);
                        if victim == bin {
                            break;
                        }
                        head = lw(c, victim, SIZE);
                    }
                }
                bin = addu(bin, BIN_STRIDE);
                if below_smallbins {
                    bin = addu(bin, BIN_STRIDE);
                    idx = addu(idx, 1);
                }
                idx = addu(idx, 1);
                if idx & (BINBLOCKWIDTH - 1) == 0 {
                    break;
                }
                victim = lw(c, bin, BK);
            }
            // Nothing in this block: see whether its bit can be cleared.
            let mut q = first_bin;
            let mut start = startidx;
            loop {
                let aligned = start & (BINBLOCKWIDTH - 1) == 0;
                q = subu(q, BIN_STRIDE);
                if aligned {
                    let blocks = lw(c, av, SIZE);
                    let keep = !sx(block as u32);
                    sw(c, av, SIZE, blocks & keep);
                    break;
                }
                let first = lw(c, q, FD);
                start = subu(start, 1);
                if first != q {
                    break;
                }
            }
            // The next possibly non-empty block.
            let blocks = c.lwu((av as u32).wrapping_add(SIZE));
            block <<= 1;
            if blocks < block || block == 0 {
                break 'blocks;
            }
            if block & blocks == 0 {
                let mut hit = false;
                for _ in 0..64 {
                    block <<= 1;
                    idx = addu(idx, BINBLOCKWIDTH);
                    if block & blocks != 0 {
                        hit = true;
                        break;
                    }
                }
                if !hit {
                    break 'blocks;
                }
            }
        }
    }

    // The top chunk, grown when it is too small.
    let top = lw(c, av, FD);
    let mut spare = remainder(lw(c, top, SIZE) & SIZE_MASK, nb);
    let top = lw(c, av, FD);
    let mut short = (lw(c, top, SIZE) & SIZE_MASK) < nb;
    if short || spare < MINSIZE as i64 {
        call_malloc_extend_top(c, reent, nb as u32)?;
        let top = lw(c, av, FD);
        spare = remainder(lw(c, top, SIZE) & SIZE_MASK, nb);
        let top = lw(c, av, FD);
        short = (lw(c, top, SIZE) & SIZE_MASK) < nb;
        if short || spare < MINSIZE as i64 {
            crate::fs::call_malloc_unlock(c)?;
            return Ok(0);
        }
    }
    let victim = lw(c, av, FD);
    sw(c, victim, SIZE, nb | PREV_INUSE);
    let rest = addu(victim, nb);
    sw(c, av, FD, rest);
    sw(c, rest, SIZE, sx(((spare as u64) | PREV_INUSE) as u32));
    finish(c, reent, victim)
}

fn a_malloc_r(c: &mut Cpu) {
    adapt(c, e_malloc_r)
}

fn e_malloc_r(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(malloc_r(c, a.w(0), a.w(1))?))
}

// ---------------------------------------------------------------------------
// _free_r

/// `void _free_r(struct _reent *r, void *mem)` (0x41e340): return a chunk to the heap,
/// consolidating with free neighbours; the chunk next to the top merges into it (and trims it
/// past `trim_threshold`), the last remainder absorbs a free neighbour in place, anything else
/// is linked into its bin. `free(NULL)` does nothing.
pub fn free_r(c: &mut Cpu, reent: u32, mem: u32) -> R<()> {
    if mem == 0 {
        return Ok(());
    }
    crate::fs::call_malloc_lock(c)?;
    let av = AV as u64;
    let lr = addu(av, BIN_STRIDE);
    let mem = sx(mem);
    let mut p = subu(mem, MEM as u64);
    let hd = lw(c, p, SIZE);
    let mut sz = hd & !PREV_INUSE;
    let next = addu(p, sz);
    let nextsz = lw(c, next, SIZE) & SIZE_MASK;
    let top = lw(c, av, FD);
    if next == top {
        // Merge with the top.
        sz = addu(sz, nextsz);
        if hd & PREV_INUSE == 0 {
            let prevsz = lw(c, p, PREV_SIZE);
            p = subu(p, prevsz);
            sz = addu(sz, prevsz);
            unlink(c, p);
        }
        sw(c, p, SIZE, sz | PREV_INUSE);
        let threshold = c.ld(TRIM_THRESHOLD);
        let trim = (sz as u32 as u64) >= threshold;
        sw(c, av, FD, p);
        if trim {
            let pad = c.lw(TOP_PAD) as u32;
            call_malloc_trim(c, reent, pad)?;
        }
        crate::fs::call_malloc_unlock(c)?;
        return Ok(());
    }
    // Clear the next chunk's PREV_INUSE and consolidate backward.
    sw(c, next, SIZE, nextsz);
    let mut islr = false;
    if hd & PREV_INUSE == 0 {
        let prevsz = lw(c, p, PREV_SIZE);
        p = subu(p, prevsz);
        sz = addu(sz, prevsz);
        if lw(c, p, FD) == lr {
            islr = true;
        } else {
            unlink(c, p);
        }
    }
    // Forward.
    let after = addu(next, nextsz);
    if lw(c, after, SIZE) & PREV_INUSE == 0 {
        sz = addu(sz, nextsz);
        let nfd = lw(c, next, FD);
        if !islr && nfd == lr {
            // `link_last_remainder(p)`.
            sw(c, lr, BK, p);
            islr = true;
            sw(c, lr, FD, p);
            sw(c, p, FD, lr);
            sw(c, p, BK, lr);
        } else {
            unlink(c, next);
        }
    }
    sw(c, p, SIZE, sz | PREV_INUSE);
    let foot = addu(p, sz);
    sw(c, foot, PREV_SIZE, sz);
    if !islr {
        frontlink(c, p, sz);
    }
    crate::fs::call_malloc_unlock(c)?;
    Ok(())
}

fn a_free_r(c: &mut Cpu) {
    adapt(c, e_free_r)
}

fn e_free_r(c: &mut Cpu, a: &Args) -> Done {
    free_r(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

// ---------------------------------------------------------------------------
// _realloc_r

/// `MALLOC_COPY` of up to `9 * SIZE_SZ` bytes: word moves in ascending order, 3, 5, 7 or 9
/// words by the size (so a copy of a few bytes still moves three words).
fn copy_words(c: &mut Cpu, dst: u64, src: u64, nbytes: u64) {
    let pairs = [20u64, 28, 36]
        .iter()
        .filter(|&&from| nbytes >= from)
        .count() as u32;
    for i in 0..3 + 2 * pairs {
        let v = lw(c, src, 4 * i);
        sw(c, dst, 4 * i, v);
    }
}

/// `set_head_size(p, size)`: keep `p`'s `PREV_INUSE`, store `size`.
fn set_head_size(c: &mut Cpu, p: u64, size: u64) {
    let head = (lw(c, p, SIZE) & PREV_INUSE) | size;
    sw(c, p, SIZE, head);
}

/// The `split:` tail of `realloc`: a remainder of `MINSIZE` or more past `nb` becomes its own
/// chunk (marked in use and handed to `_free_r`); else `newp` keeps all `newsize` bytes and the
/// next chunk is marked in use. Unlocks; returns `chunk2mem(newp)`.
fn split(c: &mut Cpu, reent: u32, newp: u64, newsize: u64, nb: u64) -> R<u32> {
    let spare = subu(newsize, nb);
    let head = lw(c, newp, SIZE);
    if spare < MINSIZE {
        let next = addu(newp, newsize);
        sw(c, newp, SIZE, (head & PREV_INUSE) | newsize);
        let next_head = lw(c, next, SIZE) | PREV_INUSE;
        sw(c, next, SIZE, next_head);
    } else {
        let rest = addu(newp, nb);
        let after = addu(rest, spare);
        sw(c, newp, SIZE, (head & PREV_INUSE) | nb);
        sw(c, rest, SIZE, spare | PREV_INUSE);
        let after_head = lw(c, after, SIZE) | PREV_INUSE;
        sw(c, after, SIZE, after_head);
        call_free_r(c, reent, addu(rest, MEM as u64) as u32)?;
    }
    crate::fs::call_malloc_unlock(c)?;
    Ok(addu(newp, MEM as u64) as u32)
}

/// How a phase of `realloc` ends.
enum Step {
    /// `goto split` with this chunk and size.
    Split(u64, u64),
    /// Return this memory pointer (already unlocked).
    Done(u32),
}

/// Copy the old contents (`oldsize - SIZE_SZ` bytes) to `dst`: inline up to nine words, else
/// through `memcpy`.
fn move_contents(c: &mut Cpu, dst: u64, src: u64, oldsize: u64) -> R<()> {
    let nbytes = subu(oldsize, 4);
    if nbytes <= 9 * 4 {
        copy_words(c, dst, src, nbytes);
    } else {
        ssx3_game_lib::memory::call_memcpy_a(c, dst as u32, src as u32, nbytes as u32)?;
    }
    Ok(())
}

/// `void *_realloc_r(struct _reent *r, void *oldmem, size_t bytes)` (0x421f20): newlib's
/// dlmalloc 2.6 `realloc`. A NULL `oldmem` is `malloc(bytes)`. Otherwise, under the malloc
/// lock, it rounds `bytes` to a chunk size `nb`; a chunk already that big keeps its place. A
/// smaller one grows forward into the top chunk (keeping at least `MINSIZE` of top) or into a
/// free next chunk; failing that backward into a free previous chunk (with the top or the free
/// next chunk too when that makes it big enough), moving the contents down; when nothing next
/// to it is free and big enough it mallocs a new chunk, copies and frees the old one (a new
/// chunk right behind the old one is merged in instead). The grown or kept chunk gives back
/// anything `MINSIZE` or more past `nb` through `_free_r`. Returns the user pointer, or NULL
/// when malloc fails (the old block is left alone).
pub fn realloc_r(c: &mut Cpu, reent: u32, oldmem: u32, bytes: u32) -> R<u32> {
    if oldmem == 0 {
        return call_malloc_r(c, reent, bytes);
    }
    let oldmem = sx(oldmem);
    let oldp = subu(oldmem, MEM as u64);
    crate::fs::call_malloc_lock(c)?;
    let oldsize = lw(c, oldp, SIZE) & SIZE_MASK;
    let padded = addu(bytes as u64, REQUEST_PAD);
    let nb = if padded < MINSIZE + ALIGN_MASK {
        MINSIZE
    } else {
        padded & !ALIGN_MASK
    };

    let step = if oldsize >= nb {
        Step::Split(oldp, oldsize)
    } else {
        match grow(c, reent, oldmem, oldp, oldsize, nb)? {
            Some(step) => step,
            None => malloc_copy(c, reent, oldmem, oldp, oldsize, bytes)?,
        }
    };
    match step {
        Step::Split(newp, newsize) => split(c, reent, newp, newsize, nb),
        Step::Done(mem) => Ok(mem),
    }
}

/// The grow phases: forward into the top or a free next chunk, then backward into a free
/// previous chunk. `None` when nothing next to the chunk helps (go and malloc).
fn grow(
    c: &mut Cpu,
    _reent: u32,
    oldmem: u64,
    oldp: u64,
    oldsize: u64,
    nb: u64,
) -> R<Option<Step>> {
    let av = AV as u64;
    let mut next = addu(oldp, oldsize);
    let mut nextsize = 0;
    let top = lw(c, av, FD);
    let mut next_free = true;
    if next != top {
        // `inuse(next)`: the PREV_INUSE bit of the chunk after it.
        let head = lw(c, next, SIZE);
        let after = addu(next, head & !PREV_INUSE);
        if lw(c, after, SIZE) & PREV_INUSE != 0 {
            next = 0;
            next_free = false;
        }
    }
    if next_free {
        nextsize = lw(c, next, SIZE) & SIZE_MASK;
        let newsize = addu(nextsize, oldsize);
        if next != top {
            if newsize >= nb {
                unlink(c, next);
                return Ok(Some(Step::Split(oldp, newsize)));
            }
        } else if newsize >= addu(nb, MINSIZE) {
            // Into the top.
            let new_top = addu(oldp, nb);
            sw(c, av, FD, new_top);
            sw(c, new_top, SIZE, subu(newsize, nb) | PREV_INUSE);
            set_head_size(c, oldp, nb);
            crate::fs::call_malloc_unlock(c)?;
            return Ok(Some(Step::Done(addu(oldp, MEM as u64) as u32)));
        }
    }

    // Backward, into a free previous chunk.
    if lw(c, oldp, SIZE) & PREV_INUSE != 0 {
        return Ok(None);
    }
    let prev_size = lw(c, oldp, PREV_SIZE);
    let prev = subu(oldp, prev_size);
    let prevsize = lw(c, prev, SIZE) & SIZE_MASK;
    if next != 0 {
        let top = lw(c, av, FD);
        let next_and_prev = addu(nextsize, prevsize);
        let newsize = addu(next_and_prev, oldsize);
        if next != top {
            if newsize >= nb {
                // Previous + old + next.
                unlink(c, next);
                unlink(c, prev);
                move_contents(c, addu(prev, MEM as u64), oldmem, oldsize)?;
                return Ok(Some(Step::Split(prev, newsize)));
            }
        } else if newsize >= addu(nb, MINSIZE) {
            // Previous + old + top.
            unlink(c, prev);
            let newmem = addu(prev, MEM as u64);
            move_contents(c, newmem, oldmem, oldsize)?;
            let new_top = addu(prev, nb);
            sw(c, av, FD, new_top);
            sw(c, new_top, SIZE, subu(newsize, nb) | PREV_INUSE);
            set_head_size(c, prev, nb);
            crate::fs::call_malloc_unlock(c)?;
            return Ok(Some(Step::Done(newmem as u32)));
        }
    }
    // The previous chunk alone.
    let newsize = addu(prevsize, oldsize);
    if prev == 0 || newsize < nb {
        return Ok(None);
    }
    unlink(c, prev);
    move_contents(c, addu(prev, MEM as u64), oldmem, oldsize)?;
    Ok(Some(Step::Split(prev, newsize)))
}

/// Allocate a new chunk: NULL unlocks and returns NULL; a new chunk right after the old one
/// (a grown top) is merged in and split; any other is copied into, the old chunk freed.
fn malloc_copy(
    c: &mut Cpu,
    reent: u32,
    oldmem: u64,
    oldp: u64,
    oldsize: u64,
    bytes: u32,
) -> R<Step> {
    let newmem = sx(call_malloc_r(c, reent, bytes)?);
    if newmem == 0 {
        crate::fs::call_malloc_unlock(c)?;
        return Ok(Step::Done(0));
    }
    let old_head = lw(c, oldp, SIZE);
    let newp = subu(newmem, MEM as u64);
    let next = addu(oldp, old_head & !PREV_INUSE);
    if newp == next {
        let size = lw(c, newp, SIZE) & SIZE_MASK;
        return Ok(Step::Split(oldp, addu(oldsize, size)));
    }
    move_contents(c, newmem, oldmem, oldsize)?;
    call_free_r(c, reent, oldmem as u32)?;
    crate::fs::call_malloc_unlock(c)?;
    Ok(Step::Done(newmem as u32))
}

fn a_realloc_r(c: &mut Cpu) {
    adapt(c, e_realloc_r)
}

fn e_realloc_r(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(realloc_r(c, a.w(0), a.w(1), a.w(2))?))
}

// ---------------------------------------------------------------------------
// _calloc_r

/// `void *_calloc_r(struct _reent *r, size_t n, size_t size)` (0x4224a0): `n * size` zeroed
/// bytes through `_malloc_r`. The chunk's usable bytes (`chunksize - SIZE_SZ`) are cleared: up
/// to 0x24 of them by 3, 5, 7 or 9 inline words, more through `memset`. NULL when the
/// allocation fails.
pub fn calloc_r(c: &mut Cpu, reent: u32, n: u32, size: u32) -> R<u32> {
    let bytes = n.wrapping_mul(size);
    let mem = call_malloc_r(c, reent, bytes)?;
    if mem == 0 {
        return Ok(0);
    }
    let mem64 = sx(mem);
    let csz = lw(c, mem64, 0u32.wrapping_sub(4)) & SIZE_MASK;
    let clear = subu(csz, 4);
    if clear >= 0x25 {
        ssx3_game_libc::mem::call_memset(c, mem, 0, clear as u32)?;
    } else {
        let pairs = [0x14u64, 0x1c, 0x24]
            .iter()
            .filter(|&&from| clear >= from)
            .count() as u32;
        for i in 0..3 + 2 * pairs {
            sw(c, mem64, 4 * i, 0);
        }
    }
    Ok(mem)
}

fn a_calloc_r(c: &mut Cpu) {
    adapt(c, e_calloc_r)
}

fn e_calloc_r(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(calloc_r(c, a.w(0), a.w(1), a.w(2))?))
}

// ---------------------------------------------------------------------------
// malloc, free

/// `void *malloc(size_t n)` (0x4188c0): lock the global heap, `_malloc_r`, unlock.
pub fn malloc(c: &mut Cpu, n: u32) -> R<u32> {
    let _reent = c.lw(IMPURE_PTR) as u32;
    crate::fs::call_malloc_lock(c)?;
    let reent = c.lw(IMPURE_PTR) as u32;
    let mem = call_malloc_r(c, reent, n)?;
    let _reent = c.lw(IMPURE_PTR) as u32;
    crate::fs::call_malloc_unlock(c)?;
    Ok(mem)
}

fn a_malloc(c: &mut Cpu) {
    adapt(c, e_malloc)
}

fn e_malloc(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(malloc(c, a.w(0))?))
}

/// `void free(void *p)` (0x418910): lock the global heap, `_free_r`, unlock.
pub fn free(c: &mut Cpu, p: u32) -> R<()> {
    let _reent = c.lw(IMPURE_PTR) as u32;
    crate::fs::call_malloc_lock(c)?;
    let reent = c.lw(IMPURE_PTR) as u32;
    call_free_r(c, reent, p)?;
    let _reent = c.lw(IMPURE_PTR) as u32;
    crate::fs::call_malloc_unlock(c)?;
    Ok(())
}

fn a_free(c: &mut Cpu) {
    adapt(c, e_free)
}

fn e_free(c: &mut Cpu, a: &Args) -> Done {
    free(c, a.w(0))?;
    Ok(Out::VOID)
}

// ---------------------------------------------------------------------------
// malloc_extend_top, malloc_trim

/// `void malloc_extend_top(struct _reent *r, size_t nb)` (0x41d990): grow the heap by
/// `nb + top_pad + MINSIZE` (rounded to pages once the first break is known) through
/// `_sbrk_r` and make the new memory the top: it extends the old top when contiguous,
/// otherwise a page-aligned new top, with the old top freed behind a fence. Does nothing when
/// the break cannot move.
pub fn malloc_extend_top(c: &mut Cpu, reent: u32, nb: u32) -> R<()> {
    let av = AV as u64;
    let none = u64::MAX;
    let old_top = lw(c, av, FD);
    let top_pad = c.ld(TOP_PAD);
    let old_size = lw(c, old_top, SIZE) & SIZE_MASK;
    let mut sbrk_size = sx((nb as u64).wrapping_add(top_pad).wrapping_add(MINSIZE) as u32);
    let sbrk_base = c.lw(SBRK_BASE);
    let old_end = addu(old_top, old_size);
    if sbrk_base != none {
        // Round the request up to a page.
        let rounded = ((sbrk_size as u32 as u64) + 0xfff) & 0xffff_ffff_ffff_f000;
        sbrk_size = sx(rounded as u32);
    }
    let brk = sx(call_sbrk_r(c, reent, sbrk_size as u32)?);
    if brk == none {
        return Ok(());
    }
    if brk < old_end && old_top != av {
        return Ok(());
    }
    let sbrked = addu(c.lw(SBRKED_MEM), sbrk_size);
    c.sw(SBRKED_MEM, sbrked);
    if brk == old_end {
        // Contiguous: the old top grows.
        let top = lw(c, av, FD);
        sw(c, top, SIZE, addu(sbrk_size, old_size) | PREV_INUSE);
    } else {
        if c.lw(SBRK_BASE) == none {
            c.sw(SBRK_BASE, brk);
        } else {
            let sbrked = c.lw(SBRKED_MEM);
            c.sw(SBRKED_MEM, addu(sbrked, subu(brk, old_end)));
        }
        // Align the new top (`chunk2mem(brk)` on 16 bytes) and the break on a page.
        let misalign = addu(brk, MEM as u64) & ALIGN_MASK;
        let (brk, correction) = if misalign != 0 {
            let correction = subu(0x10, misalign);
            (addu(brk, correction), correction)
        } else {
            (brk, 0)
        };
        let page_gap = 0x1000u64.wrapping_sub(addu(brk, sbrk_size) & 0xfff);
        let correction = addu(correction, sx(page_gap as u32));
        let new_brk = sx(call_sbrk_r(c, reent, correction as u32)?);
        if new_brk == none {
            return Ok(());
        }
        let top_size = addu(subu(new_brk, brk), correction);
        let sbrked = addu(c.lw(SBRKED_MEM), correction);
        c.sw(SBRKED_MEM, sbrked);
        sw(c, av, FD, brk);
        sw(c, brk, SIZE, top_size | PREV_INUSE);
        if old_top != av {
            if old_size < MINSIZE {
                // Too small to keep: the new top is all there is.
                let top = lw(c, av, FD);
                sw(c, top, SIZE, PREV_INUSE);
                return Ok(());
            }
            // Shrink the old top behind two fence words and free it.
            let head = lw(c, old_top, SIZE);
            let kept = subu(old_size, 0xc) & !ALIGN_MASK;
            let fence = addu(old_top, kept);
            sw(c, old_top, SIZE, (head & PREV_INUSE) | kept);
            sw(c, fence, 8, 5);
            sw(c, fence, 4, 5);
            if kept >= MINSIZE {
                call_free_r(c, reent, addu(old_top, MEM as u64) as u32)?;
            }
        }
    }
    // The footprint highs.
    let sbrked = c.lw(SBRKED_MEM);
    if c.ld(MAX_SBRKED_MEM) < sbrked {
        c.sd(MAX_SBRKED_MEM, sbrked);
    }
    let sbrked = c.lw(SBRKED_MEM);
    if c.ld(MAX_TOTAL_MEM) < sbrked {
        c.sd(MAX_TOTAL_MEM, sbrked);
    }
    Ok(())
}

fn a_malloc_extend_top(c: &mut Cpu) {
    adapt(c, e_malloc_extend_top)
}

fn e_malloc_extend_top(c: &mut Cpu, a: &Args) -> Done {
    malloc_extend_top(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

/// `int malloc_trim(struct _reent *r, size_t pad)` (0x41e638): give the free top memory
/// beyond `pad` back to the system, in whole pages. Returns 1 when memory was released.
pub fn malloc_trim(c: &mut Cpu, reent: u32, pad: u32) -> R<u32> {
    crate::fs::call_malloc_lock(c)?;
    let av = AV as u64;
    let top = lw(c, av, FD);
    let top_size = (lw(c, top, SIZE) & SIZE_MASK) & 0xffff_ffff;
    let excess = top_size.wrapping_sub(pad as u64);
    let pages = call64(c, UDIVDI3, excess.wrapping_add(0xfef), 0x1000)?;
    let extra = call64(c, MULDI3, pages.wrapping_sub(1), 0x1000)?;
    if (extra as i64) < 4096 {
        crate::fs::call_malloc_unlock(c)?;
        return Ok(0);
    }
    // Make sure the break is at the end of the top.
    let cur = sx(call_sbrk_r(c, reent, 0)?);
    let top_end = addu(lw(c, av, FD), sx(top_size as u32));
    if cur != top_end {
        crate::fs::call_malloc_unlock(c)?;
        return Ok(0);
    }
    let released = sx(extra as u32);
    let back = sx(call_sbrk_r(c, reent, 0u32.wrapping_sub(released as u32))?);
    if back != u64::MAX {
        let head = sx((top_size.wrapping_sub(extra) | PREV_INUSE) as u32);
        let top = lw(c, av, FD);
        sw(c, top, SIZE, head);
        let sbrked = c.lw(SBRKED_MEM);
        c.sw(SBRKED_MEM, subu(sbrked, released));
        crate::fs::call_malloc_unlock(c)?;
        return Ok(1);
    }
    // The break would not move back: record where it is.
    let cur = sx(call_sbrk_r(c, reent, 0)?);
    let top = lw(c, av, FD);
    let size = subu(cur, top);
    if (size as i64) >= MINSIZE as i64 {
        let head = sx((size | PREV_INUSE) as u32);
        let base = c.lw(SBRK_BASE);
        c.sw(SBRKED_MEM, subu(cur, base));
        sw(c, top, SIZE, head);
    }
    crate::fs::call_malloc_unlock(c)?;
    Ok(0)
}

fn a_malloc_trim(c: &mut Cpu) {
    adapt(c, e_malloc_trim)
}

fn e_malloc_trim(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(malloc_trim(c, a.w(0), a.w(1))?))
}

// ---------------------------------------------------------------------------
// _Bfree, _sbrk_r, _sbrk

/// `void _Bfree(struct _reent *r, struct _Bigint *p)` (0x4205b8): push `p` onto the free-list
/// bucket `r->_freelist[p->k]` (the table at `r + 0x4c`, `k` at `p + 4`, the link at `p`).
pub fn bfree(c: &mut Cpu, reent: u32, p: u32) {
    if p == 0 {
        return;
    }
    let (r, p) = (sx(reent), sx(p));
    let k = lw(c, p, 4);
    let table = lw(c, r, 0x4c);
    let offset = sx((k as u32) << 2);
    let slot = addu(offset, table);
    let head = lw(c, slot, 0);
    sw(c, p, 0, head);
    let table = lw(c, r, 0x4c);
    let slot = addu(offset, table);
    sw(c, slot, 0, p);
}

fn a_bfree(c: &mut Cpu) {
    adapt(c, e_bfree)
}

fn e_bfree(c: &mut Cpu, a: &Args) -> Done {
    bfree(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

/// `void *_sbrk_r(struct _reent *r, int incr)` (0x41fd70): `_sbrk` with `errno` cleared first;
/// a failure copies the global `errno` into `r`.
pub fn sbrk_r(c: &mut Cpu, reent: u32, incr: u32) -> R<u32> {
    c.sw(REENT_ERRNO, 0);
    let v = call_sbrk(c, incr)?;
    if v == u32::MAX {
        let errno = c.lw(REENT_ERRNO);
        if errno != 0 {
            c.sw(reent, errno);
        }
    }
    Ok(v)
}

fn a_sbrk_r(c: &mut Cpu) {
    adapt(c, e_sbrk_r)
}

fn e_sbrk_r(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(sbrk_r(c, a.w(0), a.w(1))?))
}

/// `void *_sbrk(int incr)` (0x4244a0): grow the game heap by `incr` within what `EndOfHeap`
/// allows, returning the old break; `-1` and `errno = ENOMEM` past it. Interrupts are disabled
/// for the update when they were on (and re-enabled after).
pub fn sbrk(c: &mut Cpu, incr: u32) -> R<u32> {
    let irq_on = c.cop0[12] & EIE != 0;
    if irq_on {
        c.di();
    }
    let new = addu(c.lw(BREAK), incr as u64);
    let end = sx(gcall(c, END_OF_HEAP, NONE)?);
    let old = c.lw(BREAK);
    if end >= new {
        c.sw(BREAK, new);
        if irq_on {
            c.ei();
        }
        return Ok(old as u32);
    }
    let reent = gcall(c, GETREENT, NONE)?;
    c.sw(reent, ENOMEM);
    if irq_on {
        c.ei();
    }
    Ok(u32::MAX)
}

fn a_sbrk(c: &mut Cpu) {
    adapt(c, e_sbrk)
}

fn e_sbrk(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(sbrk(c, a.w(0))?))
}

/// The replacements of this unit: (address, register adapter, name).
/// malloc called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_malloc(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004188c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_malloc)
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
        let r = malloc(c, x0);
        fin(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// free called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_free(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00418910;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_free)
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
        let r = free(c, x0);
        fin0(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// malloc_extend_top called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_malloc_extend_top(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0041d990;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_malloc_extend_top)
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
        let r = malloc_extend_top(c, x0, x1);
        fin0(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// _malloc_r called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_malloc_r(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0041dbf8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_malloc_r)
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
        let r = malloc_r(c, x0, x1);
        fin(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// _free_r called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_free_r(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0041e340;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_free_r)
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
        let r = free_r(c, x0, x1);
        fin0(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// malloc_trim called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_malloc_trim(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0041e638;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_malloc_trim)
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
        let r = malloc_trim(c, x0, x1);
        fin(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// _sbrk_r called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sbrk_r(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0041fd70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sbrk_r)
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
        let r = sbrk_r(c, x0, x1);
        fin(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// _Bfree called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bfree(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004205b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bfree)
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
        bfree(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// _realloc_r called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_realloc_r(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00421f20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_realloc_r)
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
        let r = realloc_r(c, x0, x1, x2);
        fin(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// _calloc_r called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_calloc_r(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004224a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_calloc_r)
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
        let r = calloc_r(c, x0, x1, x2);
        fin(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// _sbrk called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_sbrk(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004244a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_sbrk)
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
        let r = sbrk(c, x0);
        fin(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0041_dbf8, a_malloc_r, "_malloc_r"),
    (0x0042_1f20, a_realloc_r, "_realloc_r"),
    (0x0041_fd70, a_sbrk_r, "_sbrk_r"),
    (0x0042_05b8, a_bfree, "_Bfree"),
    (0x0041_e340, a_free_r, "_free_r"),
    (0x0042_24a0, a_calloc_r, "_calloc_r"),
    (0x0041_88c0, a_malloc, "malloc"),
    (0x0041_8910, a_free, "free"),
    (0x0041_d990, a_malloc_extend_top, "malloc_extend_top"),
    (0x0041_e638, a_malloc_trim, "malloc_trim"),
    (0x0042_44a0, a_sbrk, "_sbrk"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{boundary_mapped, fake, fall_back, hook, kernel_map, machine};
    use crate::difftest::{DATA, Rng};

    const GATE: u32 = DATA + 0x1f_0000;
    const MAGIC: u32 = 0x4d41_4c4c;
    /// `malloc_extend_top`'s fake: 0 leaves the top alone, 1 grows it by `W_EXT_GROW`.
    const W_EXT_MODE: u32 = GATE + 0x10;
    const W_EXT_GROW: u32 = GATE + 0x14;
    /// `_sbrk`'s fake: the result and the global `errno` it leaves.
    const W_SBRK: u32 = GATE + 0x18;
    const W_SBRK_ERRNO: u32 = GATE + 0x1c;
    /// `_sbrk_r`'s fake: the call counter and a script of results.
    const W_SBRKR_N: u32 = GATE + 0x20;
    const W_SBRKR: u32 = GATE + 0x24;
    /// Where a wrapper stores the result of the run.
    const RESULT: u32 = GATE + 0x100;

    const HEAP: u32 = 0x00a0_0000;
    const REENT: u32 = DATA + 0x800;

    fn post_extend(c: &mut Cpu) {
        if c.bus.read32(W_EXT_MODE) == 1 {
            let top = c.bus.read32(AV + FD);
            let head = c.bus.read32(top + SIZE);
            let grow = c.bus.read32(W_EXT_GROW);
            c.bus
                .write32(top + SIZE, (head & !3).wrapping_add(grow) | 1);
        }
    }

    fn post_sbrk(c: &mut Cpu) {
        c.g[V0][0] = sx(c.bus.read32(W_SBRK));
        let errno = c.bus.read32(W_SBRK_ERRNO);
        c.bus.write32(REENT_ERRNO, errno);
    }

    fn post_sbrk_r(c: &mut Cpu) {
        let n = c.bus.read32(W_SBRKR_N);
        let v = c.bus.read32(W_SBRKR + 4 * (n % 8));
        c.bus.write32(W_SBRKR_N, n + 1);
        c.g[V0][0] = sx(v);
    }

    macro_rules! gated {
        ($name:ident, $old:path, $target:expr, $post:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                let ra = c.g[RA][0] as u32;
                fake(c, $target, ra);
                if c.pc == ra {
                    let post: fn(&mut Cpu) = $post;
                    post(c);
                }
            }
        };
    }

    gated!(f_extend, g::f_0041d990__generated, 0x0041_d990, post_extend);
    gated!(f_sbrk, g::f_004244a0__generated, 0x0042_44a0, post_sbrk);
    gated!(f_sbrk_r, g::f_0041fd70__generated, 0x0041_fd70, post_sbrk_r);

    fn install() {
        let slots: [(u32, fn(&mut Cpu)); 3] = [
            (0x0041_d990, f_extend),
            (0x0042_44a0, f_sbrk),
            (0x0041_fd70, f_sbrk_r),
        ];
        for (slot, f) in slots {
            hook(slot, f);
        }
    }

    /// Fakes on for the callees above (`extend`: 0 or 1; `grow`: the top's growth).
    fn gate(c: &mut Cpu, extend: u32, grow: u32) {
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(W_EXT_MODE, extend);
        c.bus.write32(W_EXT_GROW, grow);
    }

    fn tid1(_: &mut Cpu) -> u32 {
        1
    }

    fn rd(c: &mut Cpu, a: u32) -> u32 {
        c.bus.read32(a)
    }

    fn wr(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v)
    }

    /// The statistics words, the global reent and the break.
    fn globals(c: &mut Cpu, r: &mut Rng, seed: u32) {
        c.bus.write64(
            TRIM_THRESHOLD,
            [0, 0x400, 0x2000, 0x20_0000][(seed / 3 % 4) as usize],
        );
        c.bus
            .write64(TOP_PAD, [0, 0x100, 0x1000, 0x8000][(seed / 5 % 4) as usize]);
        wr(
            c,
            SBRK_BASE,
            if seed % 4 == 0 { u32::MAX } else { 0x0090_0000 },
        );
        c.bus.write64(MAX_SBRKED_MEM, 0x1000 * (seed % 3) as u64);
        c.bus.write64(MAX_TOTAL_MEM, 0x1000 * (seed % 5) as u64);
        wr(c, SBRKED_MEM, 0x2_0000 + r.next_u32() % 0x1000);
        wr(c, BREAK, 0x0090_0000);
        wr(c, IMPURE_PTR, REENT);
        wr(c, REENT_ERRNO, 0);
        c.hooks.thread_id = tid1;
    }

    /// One chunk of the fixture heap: (address, size, free).
    type Chunk = (u32, u32, bool);

    /// A consistent dlmalloc heap in RAM: random chunks (no two free ones adjacent, the last in
    /// use), the free ones in their bins (one of them the last remainder when `with_lr`), the
    /// top behind them, `binblocks` with the right bits (and stale ones in some seeds).
    fn build_heap(c: &mut Cpu, r: &mut Rng, with_lr: bool) -> Vec<Chunk> {
        for i in 1..128u32 {
            let bin = AV + 8 * i;
            wr(c, bin + FD, bin);
            wr(c, bin + BK, bin);
        }
        wr(c, AV + SIZE, 0);
        const SIZES: [u32; 14] = [
            0x10, 0x20, 0x30, 0x40, 0x60, 0x80, 0x100, 0x1f0, 0x200, 0x210, 0x400, 0x800, 0x1000,
            0x2400,
        ];
        let n = 4 + r.next_u32() % 10;
        let mut at = HEAP + 8;
        let mut prev_free = false;
        let mut chunks: Vec<Chunk> = Vec::new();
        for i in 0..n {
            let size = SIZES[(r.next_u32() as usize) % SIZES.len()];
            let free = r.next_u32() % 2 == 0 && !prev_free && i != n - 1;
            let head = size | (!prev_free) as u32;
            wr(c, at + SIZE, head);
            if free {
                wr(c, at + size, size);
                for w in (16..size).step_by(4) {
                    let v = r.next_u32() | 1;
                    wr(c, at + w, v);
                }
            } else {
                for w in (8..size).step_by(4) {
                    let v = r.next_u32();
                    wr(c, at + w, v);
                }
            }
            chunks.push((at, size, free));
            prev_free = free;
            at += size;
        }
        let top_size = [0x40, 0x100, 0x300, 0x1000, 0x4000][(r.next_u32() % 5) as usize];
        wr(c, at + SIZE, top_size | 1);
        for w in (8..0x40).step_by(4) {
            let v = r.next_u32() | 1;
            wr(c, at + w, v);
        }
        wr(c, AV + FD, at);
        let frees: Vec<usize> = (0..chunks.len()).filter(|&i| chunks[i].2).collect();
        let lr_pick = if with_lr && !frees.is_empty() {
            Some(frees[(r.next_u32() as usize) % frees.len()])
        } else {
            None
        };
        let lr = AV + 8;
        wr(c, lr + FD, lr);
        wr(c, lr + BK, lr);
        for &i in &frees {
            let (a, size, _) = chunks[i];
            if Some(i) == lr_pick {
                wr(c, lr + FD, a);
                wr(c, lr + BK, a);
                wr(c, a + FD, lr);
                wr(c, a + BK, lr);
            } else {
                frontlink(c, a as u64, size as u64);
            }
        }
        if r.next_u32() % 3 == 0 {
            // Stale `binblocks` bits (blocks that hold nothing).
            let blocks = rd(c, AV + SIZE) | (r.next_u32() & r.next_u32());
            wr(c, AV + SIZE, blocks);
        }
        chunks
    }

    /// The memory pointer and size of an in-use chunk of the heap (0 when there is none).
    fn used(chunks: &[Chunk], r: &mut Rng) -> (u32, u32) {
        let used: Vec<&Chunk> = chunks.iter().filter(|ch| !ch.2).collect();
        if used.is_empty() {
            return (0, 0);
        }
        let ch = used[(r.next_u32() as usize) % used.len()];
        (ch.0 + MEM, ch.1)
    }

    /// A machine at `entry` with a heap and the fakes on.
    fn fixture(c: &mut Cpu, seed: u32, entry: u32, with_lr: bool) -> (Rng, Vec<Chunk>) {
        install();
        let mut r = machine(c, seed, entry as u64, 0);
        c.pc = entry;
        globals(c, &mut r, seed);
        let chunks = build_heap(c, &mut r, with_lr);
        gate(
            c,
            seed % 3 % 2,
            [0x100, 0x1000, 0x8000][(seed / 2 % 3) as usize],
        );
        (r, chunks)
    }

    fn set(c: &mut Cpu, regs: &[(usize, u32)]) {
        for &(reg, v) in regs {
            c.g[reg][0] = sx(v);
        }
    }

    macro_rules! with_result {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                let ra = c.g[RA][0] as u32;
                $f(c);
                if c.pc == ra {
                    let v = c.g[V0][0] as u32;
                    c.bus.write32(RESULT, v);
                }
            }
        };
    }

    with_result!(new_malloc_r, a_malloc_r);
    with_result!(new_realloc_r, a_realloc_r);
    with_result!(new_calloc_r, a_calloc_r);
    with_result!(new_malloc, a_malloc);
    with_result!(new_trim, a_malloc_trim);
    with_result!(new_sbrk_r, a_sbrk_r);
    with_result!(new_sbrk, a_sbrk);

    /// Requests: exact chunk sizes (`size - 8` rounds to `size`), a little under and over, tiny
    /// ones and the 32-bit edges.
    fn request(r: &mut Rng, seed: u32) -> u32 {
        const SIZES: [u32; 14] = [
            0x10, 0x20, 0x30, 0x40, 0x60, 0x80, 0x100, 0x1f0, 0x200, 0x210, 0x400, 0x800, 0x1000,
            0x2400,
        ];
        let size = SIZES[(r.next_u32() as usize) % SIZES.len()];
        match seed % 12 {
            0 => 0,
            1 => 1 + r.next_u32() % 12,
            2 => 0x7fff_fff0 + r.next_u32() % 32,
            3 => 0xffff_ffe0 + r.next_u32() % 32,
            4 | 5 => size - 8 + r.next_u32() % 16,
            6 => size + 8,
            7 => size + 40,
            8 => size * 2,
            9 => 0x3000 + r.next_u32() % 0x1000,
            _ => size - 8,
        }
    }

    // Branches the fixtures reach: the small bin (exact fit and empty), the large bin (exact
    // fit, too small, too big), the last remainder (re-split, exhausted, too small and linked
    // into a small and a large bin), the block scan (a block marked at once, a later block, a
    // stale block that backtracks and clears its bit, victims split and taken whole), the top
    // (split, extended by a fake that grows it, extension that fails), and the huge sizes.
    #[test]
    fn malloc_r_matches() {
        boundary_mapped(
            new_malloc_r,
            600,
            &|c, seed| {
                let (mut r, _) = fixture(c, seed, 0x0041_dbf8, seed % 3 == 0);
                let bytes = request(&mut r, seed / 2);
                set(c, &[(A0, REENT), (A1, bytes)]);
            },
            kernel_map,
            &[],
        );
    }

    // A chunk next to the top (merged, trimmed past the threshold), next to a free chunk, after
    // a free one, between two, into or out of the last remainder, binned small and large, and
    // free(NULL).
    #[test]
    fn free_r_matches() {
        boundary_mapped(
            a_free_r,
            600,
            &|c, seed| {
                let (mut r, chunks) = fixture(c, seed, 0x0041_e340, seed % 4 == 1);
                let (mem, _) = used(&chunks, &mut r);
                let mem = if seed % 13 == 0 { 0 } else { mem };
                set(c, &[(A0, REENT), (A1, mem)]);
            },
            kernel_map,
            &[],
        );
    }

    // Kept, shrunk, grown into the top or a free next chunk, backward (previous alone, with the
    // next chunk, with the top), copied to a new chunk (and into the grown top right behind),
    // a failing malloc, and realloc(NULL, n).
    #[test]
    fn realloc_r_matches() {
        boundary_mapped(
            new_realloc_r,
            800,
            &|c, seed| {
                let (mut r, chunks) = fixture(c, seed, 0x0042_1f20, seed % 5 == 2);
                let (mem, size) = used(&chunks, &mut r);
                let mem = if seed % 17 == 0 { 0 } else { mem };
                let bytes = match seed / 3 % 10 {
                    0 => 0,
                    1 => size.wrapping_sub(8),
                    2 => size.wrapping_sub(24),
                    3 => size / 2,
                    4 => size + 8,
                    5 => size + 40,
                    6 => size * 2,
                    7 => 0x3000,
                    8 => 0x2_0000,
                    _ => 1 + r.next_u32() % 0x200,
                };
                set(c, &[(A0, REENT), (A1, mem), (A2, bytes)]);
            },
            kernel_map,
            &[],
        );
    }

    // The inline clears of 3, 5, 7 and 9 words and the memset (and the failed allocation).
    #[test]
    fn calloc_r_matches() {
        boundary_mapped(
            new_calloc_r,
            300,
            &|c, seed| {
                let (mut r, _) = fixture(c, seed, 0x0042_24a0, seed % 3 == 0);
                let (n, size) = match seed % 8 {
                    0 => (1, 8),
                    1 => (2, 6),
                    2 => (4, 5),
                    3 => (1, 28),
                    4 => (1, 36),
                    5 => (3, 100),
                    6 => (0x1_0000, 0x1_0000),
                    _ => (1 + r.next_u32() % 8, 1 + r.next_u32() % 40),
                };
                set(c, &[(A0, REENT), (A1, n), (A2, size)]);
            },
            kernel_map,
            &[],
        );
    }

    #[test]
    fn malloc_matches() {
        boundary_mapped(
            new_malloc,
            120,
            &|c, seed| {
                let (mut r, _) = fixture(c, seed, 0x0041_88c0, seed % 3 == 0);
                let bytes = request(&mut r, seed);
                set(c, &[(A0, bytes)]);
            },
            kernel_map,
            &[],
        );
    }

    #[test]
    fn free_matches() {
        boundary_mapped(
            a_free,
            120,
            &|c, seed| {
                let (mut r, chunks) = fixture(c, seed, 0x0041_8910, seed % 4 == 1);
                let (mem, _) = used(&chunks, &mut r);
                let mem = if seed % 13 == 0 { 0 } else { mem };
                set(c, &[(A0, mem)]);
            },
            kernel_map,
            &[],
        );
    }

    // The top extended in place (the new break is the old end), moved (aligned, with the old
    // top freed behind its fence, too small to free, the first break), the break failing at
    // either call, a break below the old end, the initial top, and the footprint highs.
    #[test]
    fn malloc_extend_top_matches() {
        boundary_mapped(
            a_malloc_extend_top,
            400,
            &|c, seed| {
                let (mut r, _) = fixture(c, seed, 0x0041_d990, false);
                let mut top = rd(c, AV + FD);
                if seed % 11 == 5 {
                    // The initial top: `bin_at(0)` itself.
                    top = AV;
                    wr(c, AV + FD, AV);
                    wr(c, AV + SIZE, 0);
                } else if seed % 7 == 3 {
                    wr(c, top + SIZE, [0, 8, 12][(seed / 7 % 3) as usize] | 1);
                }
                let end = top + (rd(c, top + SIZE) & !3);
                // `_sbrk_r` answers: the first call, then the correction call.
                let first = match seed % 6 {
                    0 => end,
                    1 => end + 0x1_0000 + 4 * (r.next_u32() % 4),
                    2 => end + 0x2_0008,
                    3 => u32::MAX,
                    4 => end.wrapping_sub(0x100),
                    _ => 0x00c0_0000 + 8 * (r.next_u32() % 4),
                };
                let second = match seed / 6 % 4 {
                    0 => first.wrapping_add(0x1000),
                    1 => u32::MAX,
                    2 => first.wrapping_add(0x2000),
                    _ => first,
                };
                wr(c, W_SBRKR_N, 0);
                wr(c, W_SBRKR, first);
                wr(c, W_SBRKR + 4, second);
                let nb = [0x10, 0x100, 0x2000, 0x1_0000][(seed / 24 % 4) as usize];
                set(c, &[(A0, REENT), (A1, nb)]);
            },
            kernel_map,
            &[],
        );
    }

    // Too little to release, the break not at the end of the top, the release working and
    // failing, and the failed one recording the break.
    #[test]
    fn malloc_trim_matches() {
        boundary_mapped(
            new_trim,
            400,
            &|c, seed| {
                let (mut r, _) = fixture(c, seed, 0x0041_e638, false);
                let top = rd(c, AV + FD);
                let big = [0x1000u32, 0x3000, 0x8000, 0x2_0000][(seed % 4) as usize];
                wr(c, top + SIZE, big | 1);
                let end = top + big;
                let cur = match seed / 4 % 3 {
                    0 => end,
                    1 => end + 0x10,
                    _ => end.wrapping_sub(0x20),
                };
                let back = match seed / 12 % 4 {
                    0 => cur.wrapping_sub(0x1000),
                    1 => u32::MAX,
                    2 => cur,
                    _ => 0x0090_0000,
                };
                wr(c, W_SBRKR_N, 0);
                wr(c, W_SBRKR, cur);
                wr(c, W_SBRKR + 4, back);
                wr(c, W_SBRKR + 8, cur);
                wr(c, W_SBRKR + 12, cur);
                let pad = [0u32, 0x100, 0x1000, 0x9000, 0x20_0000][(r.next_u32() % 5) as usize];
                set(c, &[(A0, REENT), (A1, pad)]);
            },
            kernel_map,
            &[],
        );
    }

    #[test]
    fn bfree_matches() {
        boundary_mapped(
            a_bfree,
            60,
            &|c, seed| {
                let mut r = machine(c, seed, 0xb0b0, 0);
                c.pc = 0x0042_05b8;
                let table = DATA + 0x1000;
                for i in 0..16 {
                    let v = if r.next_u32() % 2 == 0 {
                        0
                    } else {
                        DATA + 0x2000 + 0x40 * i
                    };
                    wr(c, table + 4 * i, v);
                }
                wr(c, REENT + 0x4c, table);
                let p = DATA + 0x3000 + 0x40 * (seed % 8);
                let link = r.next_u32();
                wr(c, p, link);
                let k = r.next_u32() % 16;
                wr(c, p + 4, k);
                set(c, &[(A0, REENT), (A1, if seed % 9 == 0 { 0 } else { p })]);
            },
            kernel_map,
            &[],
        );
    }

    // A pass and a failure of the break (the errno copied or not).
    #[test]
    fn sbrk_r_matches() {
        boundary_mapped(
            new_sbrk_r,
            60,
            &|c, seed| {
                install();
                let _ = machine(c, seed, 0x5b5b, 0);
                c.pc = 0x0041_fd70;
                wr(c, GATE, MAGIC);
                // Only `_sbrk` is a fake here.
                wr(
                    c,
                    W_SBRK,
                    if seed % 3 == 0 {
                        u32::MAX
                    } else {
                        0x0090_1000 + seed
                    },
                );
                wr(c, W_SBRK_ERRNO, if seed % 2 == 0 { 12 } else { 0 });
                wr(c, REENT, 7);
                set(c, &[(A0, REENT), (A1, 0x100 + seed)]);
            },
            kernel_map,
            &[],
        );
    }

    // The break below and above `EndOfHeap` (the syscall fake answers 0x800000 plus a
    // hash), with interrupts on and off.
    #[test]
    fn sbrk_matches() {
        boundary_mapped(
            new_sbrk,
            80,
            &|c, seed| {
                let _ = machine(c, seed, 0x5b5c, 0);
                c.pc = 0x0042_44a0;
                wr(c, REENT, 0);
                wr(c, IMPURE_PTR, REENT);
                wr(
                    c,
                    BREAK,
                    if seed % 2 == 0 {
                        0x007f_0000
                    } else {
                        0x0084_0000
                    },
                );
                c.cop0[12] = if seed % 4 < 2 { 0x1_0000 } else { 0 };
                set(c, &[(A0, 0x100 + 0x1000 * (seed % 3))]);
            },
            kernel_map,
            &[],
        );
    }
}
