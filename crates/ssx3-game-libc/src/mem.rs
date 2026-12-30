//! The C library and EA memory/string leaves: `memset`, `strcpy`, `strcmp` (newlib) and
//! `EA_MemSet`, `EA_MemCopy`, `EA_ShellSortPairs` (the EA standard library).
//!
//! The memory and string leaves work on RAM slices when every byte they touch is plain RAM (the
//! stores are then one `fill` / `copy_within` with the written pages marked); other addresses
//! (aliases, I/O) keep the old store widths.
//!
//! Not reproduced on purpose: cycle charges, event checks on loop back edges, stack frames, the
//! saved registers, the leftovers in registers and in `LO` / `HI`, the scratch word `EA_MemSet`
//! built below `sp`, and the over-read of whole blocks past a string's NUL (only the bytes up to
//! and including the NUL are observable). A `memset` / `EA_MemSet` / `EA_MemCopy` / `strcpy`
//! whose bytes overlap such that the old block structure smears them (destination above the
//! source) keeps the old chunk widths exactly, on the bus path.

use crate::abi::{ret, set_ret};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

/// End of plain RAM (the 32 MiB at address 0; the other windows alias it).
const RAM_END: u32 = 0x0200_0000;

fn rd(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// The RAM offset of `[addr, addr + len)` when all of it is plain RAM.
fn ram_span(addr: u32, len: u32) -> Option<usize> {
    (addr as u64 + len as u64 <= RAM_END as u64).then_some(addr as usize)
}

/// Mark the pages of `len` bytes written at RAM offset `at` (the snapshot and test page sets).
fn mark_span(c: &mut Cpu, at: usize, len: usize) {
    if len == 0 {
        return;
    }
    let end = at + len;
    let mut o = at;
    while o < end {
        c.bus.mark(o);
        o = (o | 0xfff) + 1;
    }
}

// --- memset. ------------------------------------------------------------------------------------

/// `void* memset(void* dst, int c, size_t n)` (0x416210): `n` bytes of the low byte of `c`;
/// returns `dst`. On the bus (not plain RAM) a 16-byte aligned `dst` with `n >= 8` stores 32
/// bytes with two quadword stores while `n >= 32`, then doublewords while `n >= 8`; the rest is
/// bytes.
pub fn memset(c: &mut Cpu, dst: u32, byte: u32, n: u32) -> u32 {
    let byte = byte as u8;
    if let Some(at) = ram_span(dst, n) {
        c.bus.guard.bulk(at, n as usize, true);
        c.bus.ram[at..at + n as usize].fill(byte);
        mark_span(c, at, n as usize);
        return dst;
    }
    let (mut p, mut n) = (dst, n);
    let pattern = u64::from(byte) * 0x0101_0101_0101_0101;
    if n >= 8 && p & 0xf == 0 {
        let quad = pattern as u128 | (pattern as u128) << 64;
        while n >= 0x20 {
            c.bus.write128(p, quad);
            c.bus.write128(p.wrapping_add(0x10), quad);
            p = p.wrapping_add(0x20);
            n -= 0x20;
        }
        while n >= 8 {
            c.sd(p, pattern);
            p = p.wrapping_add(8);
            n -= 8;
        }
    }
    while n > 0 {
        c.sb(p, byte as u64);
        p = p.wrapping_add(1);
        n -= 1;
    }
    dst
}

// --- EA_MemSet. ---------------------------------------------------------------------------------

/// The repeated word over `n` bytes (a multiple of 4) at the 4-aligned `p`, with the old store
/// widths: 64 bytes as doublewords, 16 as four words, then words.
fn fill_words_bus(c: &mut Cpu, mut p: u32, word: u32, mut n: u32) {
    let pattern = word as u64 | (word as u64) << 32;
    while n >= 64 {
        for i in 0..8 {
            c.sd(p.wrapping_add(8 * i), pattern);
        }
        p = p.wrapping_add(64);
        n -= 64;
    }
    while n >= 16 {
        for i in 0..4 {
            c.sw(p.wrapping_add(4 * i), word as u64);
        }
        p = p.wrapping_add(16);
        n -= 16;
    }
    while n >= 4 {
        c.sw(p, word as u64);
        p = p.wrapping_add(4);
        n -= 4;
    }
}

/// `void EA_MemSet(void* dst, int word, int n)` (0x3e6448): `n` bytes (a signed count) of the
/// 32-bit pattern `word`, every store taking the low bytes of `word` whatever the address. A
/// byte, a halfword and a word align `dst` (each only while enough bytes remain), the multiple
/// of four bytes that follows is the word repeated, then a halfword and a byte finish.
pub fn ea_mem_set(c: &mut Cpu, dst: u32, word: u32, n: i32) {
    let (mut p, mut n) = (dst, n);
    if n > 0 && p & 1 != 0 {
        c.sb(p, word as u64);
        p = p.wrapping_add(1);
        n -= 1;
    }
    if n >= 2 && p & 2 != 0 {
        c.sh(p, word as u64);
        p = p.wrapping_add(2);
        n -= 2;
    }
    if n >= 4 && p & 4 != 0 {
        c.sw(p, word as u64);
        p = p.wrapping_add(4);
        n -= 4;
    }
    // Here `p` is 8-byte aligned, or fewer than 4 bytes remain.
    if n >= 4 {
        let bulk = n as u32 & !3;
        if let Some(at) = ram_span(p, bulk) {
            let w = word.to_le_bytes();
            c.bus.guard.bulk(at, bulk as usize, true);
            for chunk in c.bus.ram[at..at + bulk as usize].as_chunks_mut::<4>().0 {
                chunk.copy_from_slice(&w);
            }
            mark_span(c, at, bulk as usize);
        } else {
            fill_words_bus(c, p, word, bulk);
        }
        p = p.wrapping_add(bulk);
        n -= bulk as i32;
    }
    if n >= 2 {
        c.sh(p, word as u64);
        p = p.wrapping_add(2);
        n -= 2;
    }
    if n > 0 {
        c.sb(p, word as u64);
    }
}

// --- EA_MemCopy. --------------------------------------------------------------------------------

/// The old chunk structure of `EA_MemCopy` on the bus: bytes up to a 16-byte aligned `dst`
/// (for `n >= 18`), then, when `src` is 16-byte aligned too, 128-byte blocks (each half four
/// quadword loads, then four stores) and doublewords; bytes for the rest.
fn ea_mem_copy_bus(c: &mut Cpu, dst: u32, src: u32, n: i32) {
    let (mut dst, mut src, mut n) = (dst, src, n);
    if n >= 18 {
        while dst & 0xf != 0 {
            let b = c.lbu(src);
            c.sb(dst, b);
            src = src.wrapping_add(1);
            dst = dst.wrapping_add(1);
            n -= 1;
        }
        if src & 0xf == 0 {
            while n >= 0x80 {
                for half in [0u32, 0x40] {
                    let mut quads = [0u128; 4];
                    for (i, q) in quads.iter_mut().enumerate() {
                        *q = c.bus.read128(src.wrapping_add(half + 0x10 * i as u32));
                    }
                    for (i, q) in quads.iter().enumerate() {
                        c.bus.write128(dst.wrapping_add(half + 0x10 * i as u32), *q);
                    }
                }
                src = src.wrapping_add(0x80);
                dst = dst.wrapping_add(0x80);
                n -= 0x80;
            }
            while n >= 8 {
                let d = c.ld(src);
                c.sd(dst, d);
                src = src.wrapping_add(8);
                dst = dst.wrapping_add(8);
                n -= 8;
            }
        }
    }
    while n > 0 {
        let b = c.lbu(src);
        c.sb(dst, b);
        src = src.wrapping_add(1);
        dst = dst.wrapping_add(1);
        n -= 1;
    }
}

/// `void EA_MemCopy(void* dst, const void* src, int n)` (0x3e6574): a forward copy of `n` bytes
/// (a signed count; nothing for `n <= 0`). In plain RAM with `dst` not above `src`'s span the
/// chunked copy is exactly a memmove; everything else keeps the chunk structure.
pub fn ea_mem_copy(c: &mut Cpu, dst: u32, src: u32, n: i32) {
    if n <= 0 {
        return;
    }
    let len = n as u32;
    if let (Some(d), Some(s)) = (ram_span(dst, len), ram_span(src, len))
        && (d <= s || d >= s + len as usize)
    {
        c.bus.guard.bulk(s, len as usize, false);
        c.bus.guard.bulk(d, len as usize, true);
        c.bus.ram.copy_within(s..s + len as usize, d);
        mark_span(c, d, len as usize);
        return;
    }
    ea_mem_copy_bus(c, dst, src, n);
}

// --- strcpy, strcmp. ----------------------------------------------------------------------------

/// The byte at `a`.
fn byte_at(c: &mut Cpu, a: u32) -> u8 {
    if a < RAM_END {
        c.bus.ram[a as usize]
    } else {
        c.lbu(a) as u8
    }
}

/// `char* strcpy(char* dst, const char* src)` (0x4166f4): the string with its NUL, forward;
/// returns `dst`. A destination above the source's bytes (overlapping) copies bytewise, as the
/// old body does.
pub fn strcpy(c: &mut Cpu, dst: u32, src: u32) -> u32 {
    if src < RAM_END {
        let len = c.bus.ram[src as usize..].iter().position(|&b| b == 0);
        if let Some(len) = len {
            let n = len as u32 + 1;
            if let Some(d) = ram_span(dst, n) {
                let s = src as usize;
                if d <= s || d >= s + n as usize {
                    c.bus.guard.bulk(s, n as usize, false);
                    c.bus.guard.bulk(d, n as usize, true);
                    c.bus.ram.copy_within(s..s + n as usize, d);
                    mark_span(c, d, n as usize);
                    return dst;
                }
            }
        }
    }
    let (mut d, mut s) = (dst, src);
    loop {
        let b = c.lbu(s);
        c.sb(d, b);
        d = d.wrapping_add(1);
        s = s.wrapping_add(1);
        if b == 0 {
            return dst;
        }
    }
}

/// `int strcmp(const char* a, const char* b)` (0x4165a8): the difference of the first bytes
/// (as unsigned bytes) at the first position where they differ or `a` ends; 0 for equal strings.
pub fn strcmp(c: &mut Cpu, a: u32, b: u32) -> u32 {
    let (mut a, mut b) = (a, b);
    loop {
        let x = byte_at(c, a);
        let y = byte_at(c, b);
        if x != y || x == 0 {
            return (x as u32).wrapping_sub(y as u32);
        }
        a = a.wrapping_add(1);
        b = b.wrapping_add(1);
    }
}

// --- EA_ShellSortPairs. -------------------------------------------------------------------------

/// The gap table of `EA_ShellSortPairs` (`D_00451218`: 3h + 1, ending in a gap above any count).
const SHELL_GAPS: [i32; 14] = [
    1,
    4,
    13,
    40,
    121,
    364,
    1093,
    3280,
    9841,
    29524,
    88573,
    265720,
    797161,
    0x7fff_ffff,
];

fn word_at(base: u32, i: i32) -> u32 {
    base.wrapping_add((i as u32).wrapping_shl(2))
}

/// `void EA_ShellSortPairs(int n, int* keys, int* vals)` (0x3e6328): sorts the `n` pairs by key,
/// descending (signed), with a Shell sort over the 3h + 1 gaps below `n`, from the largest down
/// to 1. Not stable: the insertion order of each pass is the old one (a key store, then the
/// value load and store, per shifted pair).
pub fn ea_shell_sort_pairs(c: &mut Cpu, n: i32, keys: u32, vals: u32) {
    let mut k = 1;
    while SHELL_GAPS[k] < n {
        k += 1;
    }
    for &gap in SHELL_GAPS[..k].iter().rev() {
        if gap < n {
            for i in gap..n {
                let key = rd(c, word_at(keys, i)) as i32;
                let val = rd(c, word_at(vals, i));
                let mut j = i - gap;
                loop {
                    let kj = rd(c, word_at(keys, j)) as i32;
                    if kj >= key {
                        break;
                    }
                    wr(c, word_at(keys, j + gap), kj as u32);
                    let vj = rd(c, word_at(vals, j));
                    wr(c, word_at(vals, j + gap), vj);
                    j -= gap;
                    if j < 0 {
                        break;
                    }
                }
                wr(c, word_at(keys, j + gap), key as u32);
                wr(c, word_at(vals, j + gap), val);
            }
        }
        if gap < 2 {
            return;
        }
    }
}

// --- Adapters. ----------------------------------------------------------------------------------

fn a_memset(c: &mut Cpu) {
    adapt(c, e_memset)
}

fn e_memset(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(memset(c, a.w(0), a.w(1), a.w(2))))
}

fn a_ea_mem_set(c: &mut Cpu) {
    adapt(c, e_ea_mem_set)
}

fn e_ea_mem_set(c: &mut Cpu, a: &Args) -> Done {
    ea_mem_set(c, a.w(0), a.w(1), a.w(2) as i32);
    Ok(Out::VOID)
}

fn a_ea_mem_copy(c: &mut Cpu) {
    adapt(c, e_ea_mem_copy)
}

fn e_ea_mem_copy(c: &mut Cpu, a: &Args) -> Done {
    ea_mem_copy(c, a.w(0), a.w(1), a.w(2) as i32);
    Ok(Out::VOID)
}

fn a_strcpy(c: &mut Cpu) {
    adapt(c, e_strcpy)
}

fn e_strcpy(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(strcpy(c, a.w(0), a.w(1))))
}

fn a_strcmp(c: &mut Cpu) {
    adapt(c, e_strcmp)
}

fn e_strcmp(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(strcmp(c, a.w(0), a.w(1))))
}

fn a_ea_shell_sort_pairs(c: &mut Cpu) {
    adapt(c, e_ea_shell_sort_pairs)
}

fn e_ea_shell_sort_pairs(c: &mut Cpu, a: &Args) -> Done {
    ea_shell_sort_pairs(c, a.w(0) as i32, a.w(1), a.w(2));
    Ok(Out::VOID)
}

/// strcmp called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_strcmp(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004165a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_strcmp)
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
        let r = strcmp(c, x0, x1);
        set_ret(c, r);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// The replacements of this unit: (address, adapter, name).
/// EA_ShellSortPairs called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ea_shell_sort_pairs(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e6328;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ea_shell_sort_pairs)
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
        ea_shell_sort_pairs(c, x0 as i32, x1, x2);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EA_MemSet called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ea_mem_set(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e6448;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ea_mem_set)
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
        ea_mem_set(c, x0, x1, x2 as i32);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// EA_MemCopy called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ea_mem_copy(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003e6574;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ea_mem_copy)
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
        ea_mem_copy(c, x0, x1, x2 as i32);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// memset called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_memset(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00416210;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_memset)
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
        let r = memset(c, x0, x1, x2);
        set_ret(c, r);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// strcpy called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_strcpy(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004166f4;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_strcpy)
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
        let r = strcpy(c, x0, x1);
        set_ret(c, r);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003e_6328, a_ea_shell_sort_pairs, "EA_ShellSortPairs"),
    (0x003e_6448, a_ea_mem_set, "EA_MemSet"),
    (0x003e_6574, a_ea_mem_copy, "EA_MemCopy"),
    (0x0041_6210, a_memset, "memset"),
    (0x0041_65a8, a_strcmp, "strcmp"),
    (0x0041_66f4, a_strcpy, "strcpy"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{DATA, Rng, fill, put_words};
    use ssx3_ee_rt::cpu::reg::*;
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 200;
    /// Where the wrapper stores `v0`.
    const RES: u32 = DATA + 0x8_f000;
    /// Two 16 KiB buffers: the strings, the fills and the copies.
    const BUF_A: u32 = DATA + 0x8_0000;
    const BUF_B: u32 = DATA + 0x8_4000;

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended).
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    /// A length biased toward the edges of each chunking stage (up to about 3100 bytes).
    fn pick_len(r: &mut Rng) -> u32 {
        const EDGES: [u32; 18] = [
            7, 8, 9, 15, 16, 17, 18, 31, 32, 33, 63, 64, 127, 128, 129, 255, 256, 257,
        ];
        match r.next_u32() % 10 {
            0 => 0,
            1 => 1,
            2 => r.next_u32() % 8,
            3 => r.next_u32() % 40,
            4 => 14 + r.next_u32() % 24,
            5 => pick(r, &EDGES),
            6 => r.next_u32() % 300,
            7 => 120 + r.next_u32() % 400,
            8 => r.next_u32() % 2000,
            _ => 2000 + r.next_u32() % 1100,
        }
    }

    /// Offsets for pointers: the aligned ones and the edges around them.
    const OFFSETS: [u32; 14] = [0, 0, 0, 1, 2, 3, 4, 7, 8, 9, 12, 15, 16, 0x31];

    /// The same RAM seen through the other windows (the bus path), one time in six.
    fn alias(r: &mut Rng) -> u32 {
        pick(r, &[0, 0, 0, 0, 0x2000_0000, 0x8000_0000, 0xa000_0000])
    }

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    /// A scrambled machine at `entry` with random bytes in both buffers.
    fn machine(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = fakes::machine(c, seed, 0x4e38_4504 ^ entry as u64, 0);
        c.pc = entry;
        fill(c, &mut r, BUF_A, 0x1000);
        fill(c, &mut r, BUF_B, 0x1000);
        r
    }

    /// `memset`: lengths across every stage (quadwords from 32, doublewords from 8, bytes), the
    /// destination aligned and not, through the aliases of RAM, a count of 0, any byte value
    /// (only the low byte is stored), over random bytes. The result is `dst`.
    #[test]
    fn memset_boundary() {
        store_v0!(typed, a_memset);
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = machine(c, seed, 0x0041_6210);
                let n = pick_len(&mut r);
                let dst = (BUF_A + pick(&mut r, &OFFSETS)).wrapping_add(alias(&mut r));
                let byte = r.next_u32();
                args(c, &[dst, byte, n]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// `EA_MemSet`: counts negative, zero and across every stage (the alignment byte, halfword
    /// and word, 64 and 16-byte blocks, the word loop, the halfword and byte tail), the
    /// destination at every alignment, through the aliases of RAM, a random word.
    #[test]
    fn ea_mem_set_boundary() {
        fakes::boundary_mapped(
            a_ea_mem_set,
            SEEDS,
            &|c, seed| {
                let mut r = machine(c, seed, 0x003e_6448);
                let n = pick_len(&mut r) as i32;
                let n = if r.next_u32() % 8 == 0 { -n } else { n };
                let dst = (BUF_A + pick(&mut r, &OFFSETS)).wrapping_add(alias(&mut r));
                let word = r.next_u32();
                args(c, &[dst, word, n as u32]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// `EA_MemCopy`: counts negative, zero, below 18 (bytes) and across the block stages; both
    /// pointers at every alignment; disjoint buffers, overlapping with the destination below
    /// the source (a memmove) and above it (smeared by the chunking), through the aliases.
    #[test]
    fn ea_mem_copy_boundary() {
        fakes::boundary_mapped(
            a_ea_mem_copy,
            SEEDS,
            &|c, seed| {
                let mut r = machine(c, seed, 0x003e_6574);
                let n = pick_len(&mut r) as i32;
                let n = if r.next_u32() % 10 == 0 { -n } else { n };
                let apart = pick(
                    &mut r,
                    &[
                        0, 1, 2, 7, 8, 15, 16, 17, 31, 32, 63, 64, 65, 100, 127, 128, 200,
                    ],
                );
                let base = BUF_A + 0x100 + pick(&mut r, &OFFSETS);
                let (dst, src) = match r.next_u32() % 4 {
                    0 => (base, BUF_B + pick(&mut r, &OFFSETS)),
                    1 => (base, base + apart),
                    2 => (base + apart, base),
                    _ => (
                        base.wrapping_add(alias(&mut r)),
                        (BUF_B + pick(&mut r, &OFFSETS)).wrapping_add(alias(&mut r)),
                    ),
                };
                args(c, &[dst, src, n as u32]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Put a NUL-terminated string of `len` nonzero random bytes at `at`.
    fn put_string(c: &mut Cpu, r: &mut Rng, at: u32, len: u32) {
        for i in 0..len {
            let b = (r.next_u32() % 255 + 1) as u8;
            c.bus.write8(at + i, b);
        }
        c.bus.write8(at + len, 0);
    }

    /// `strcpy`: strings of 0 to about 3100 bytes, source and destination at every alignment
    /// (16 and 8-byte blocks, bytes), disjoint, overlapping with the destination at or below
    /// the source, through the aliases (not overlapping). The result is `dst`.
    #[test]
    fn strcpy_boundary() {
        store_v0!(typed, a_strcpy);
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = machine(c, seed, 0x0041_66f4);
                let len = pick_len(&mut r);
                let src = BUF_B + 0x80 + pick(&mut r, &OFFSETS);
                put_string(c, &mut r, src, len);
                let (dst, src) = match r.next_u32() % 4 {
                    0 | 1 => (BUF_A + pick(&mut r, &OFFSETS), src),
                    2 => (src - pick(&mut r, &[0, 1, 3, 8, 16, 24, 32, 64, 100]), src),
                    _ => (
                        (BUF_A + pick(&mut r, &OFFSETS)).wrapping_add(alias(&mut r)),
                        src.wrapping_add(alias(&mut r)),
                    ),
                };
                args(c, &[dst, src]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// `strcmp`: equal strings, a difference at a random position (a smaller or larger byte,
    /// at or above 0x80, the NUL of either side), either string longer, garbage after the NULs,
    /// at every alignment (16-byte, 8-byte and byte paths), through the aliases.
    #[test]
    fn strcmp_boundary() {
        store_v0!(typed, a_strcmp);
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = machine(c, seed, 0x0041_65a8);
                let len = pick_len(&mut r).min(3000);
                let off_a = pick(&mut r, &[0, 0, 0, 8, 16, 1, 5]);
                let off_b = pick(&mut r, &[0, 0, 0, 8, 16, 1, 5]);
                let (a, b) = (BUF_A + off_a, BUF_B + off_b);
                put_string(c, &mut r, a, len);
                for i in 0..=len {
                    let v = c.bus.read8(a + i);
                    c.bus.write8(b + i, v);
                }
                let at = match r.next_u32() % 5 {
                    0 | 1 => None,
                    2 => Some(r.next_u32() % (len + 1)),
                    3 => Some(len),
                    _ => Some(len.saturating_sub(r.next_u32() % 3)),
                };
                if let Some(at) = at {
                    let rnd = r.next_u32() & 0xff;
                    let v = pick(&mut r, &[0, 1, 0x7f, 0x80, 0xff, rnd]);
                    c.bus.write8(b + at, v as u8);
                }
                args(
                    c,
                    &[a.wrapping_add(alias(&mut r)), b.wrapping_add(alias(&mut r))],
                );
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The gap table of `EA_ShellSortPairs`, in the image where the old body reads it.
    const OC264_SHELL_GAPS: u32 = 0x0045_1218;

    /// `EA_ShellSortPairs`: 0 to 60 pairs (the gaps 1, 4, 13, 40) and now and then up to 600
    /// (121, 364), keys from a small range (ties; the sort is not stable) or the full range
    /// (negative keys), values distinct.
    #[test]
    fn ea_shell_sort_pairs_boundary() {
        fakes::boundary_mapped(
            a_ea_shell_sort_pairs,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x4e38_4504 ^ 0x3e63_28, 0);
                c.pc = 0x003e_6328;
                put_words(c, OC264_SHELL_GAPS, &SHELL_GAPS.map(|g| g as u32));
                let n = if seed % 7 == 0 {
                    r.next_u32() % 601
                } else {
                    r.next_u32() % 61
                };
                let (keys, vals) = (BUF_A + 4 * (seed % 3), BUF_B + 4 * (seed % 5));
                for i in 0..n {
                    let k = match seed % 3 {
                        0 => r.next_u32() % 8,
                        1 => (u32::MAX - 1).wrapping_add(r.next_u32() % 3),
                        _ => r.next_u32(),
                    };
                    c.bus.write32(keys + 4 * i, k);
                    c.bus.write32(vals + 4 * i, i * 0x0101_0101 + 7);
                }
                args(c, &[n, keys, vals]);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
