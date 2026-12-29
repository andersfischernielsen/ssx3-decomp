//! Native versions of the callees the fourth n8 dropped-argument audit read
//! (`target/gate/native/n8/audit-extra-4.tsv`): the libc and EA memory/string leaves (`memset`,
//! `strcpy`, `strcmp`, `EA_MemSet`, `EA_MemCopy`, `EA_ShellSortPairs`), the irradiance builders
//! (`Irradiance_Clear`, `Irradiance_BuildSH`) and the animation controller's pose entry points
//! (`AnimController_IsLayerAnimFinished`, `AnimController_EvaluatePose`). Their old bodies were
//! register-level (`util.rs`, `game/misc.rs`, `world_painter.rs`, `world_cache.rs`,
//! `game/render/particle.rs`, `skeleton.rs`).
//!
//! The memory and string leaves work on RAM slices when every byte they touch is plain RAM (the
//! stores are then one `fill` / `copy_within` with the written pages marked); other addresses
//! (aliases, I/O) keep the old store widths. The controller, its sequence lists and the
//! irradiance sets stay in guest RAM where the register-level code still reads them, through
//! named offsets.
//!
//! Calls into code that is still register-level (`AnimSeqList_GetAt`,
//! `AnimSeqList_CollectTracks`, `RiderModel_BlendAnimPose`, `Irradiance_Clear`,
//! `Irradiance_GetEntry`, `Irradiance_AddScaled`, `Irradiance_AddCameraRelativeLight`) stay
//! `gcall` by address; their float argument is set where the old body set it. Every callee takes
//! one to three words (audited: none reads a register the old body did not set).
//!
//! Not reproduced on purpose: cycle charges, event checks on loop back edges, stack frames, the
//! saved registers, the leftovers in registers and in `LO` / `HI`, the scratch word `EA_MemSet`
//! built below `sp`, and the over-read of whole blocks past a string's NUL (only the bytes up to
//! and including the NUL are observable). A `memset` / `EA_MemSet` / `EA_MemCopy` / `strcpy`
//! whose bytes overlap such that the old block structure smears them (destination above the
//! source) keeps the old chunk widths exactly, on the bus path.

use crate::abi::{arg, ret, set_ret};
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::anim::{read_anim, read_sequence};
use ssx3_game_base::lighting::{Irradiance, with_irradiance};

type R<T> = Result<T, Unwound>;

/// End of plain RAM (the 32 MiB at address 0; the other windows alias it).
const RAM_END: u32 = 0x0200_0000;

const GP: u32 = 0x004a_30f0;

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

// --- AnimController. ----------------------------------------------------------------------------

/// `AnimSeqList_GetAt(list, index)`.
const ANIM_SEQ_LIST_GET_AT: u32 = 0x0031_4760;
/// `AnimSeqList_CollectTracks(list, tracks, room)`: how many tracks it wrote.
const ANIM_SEQ_LIST_COLLECT_TRACKS: u32 = 0x0031_4418;
/// `RiderModel_BlendAnimPose(model, count, tracks, out)`.
const RIDER_MODEL_BLEND_ANIM_POSE: u32 = 0x0030_f2b0;

// The controller (`AnimController`).
const LAYER_COUNT: u32 = 6;
/// A pose track and the room for them (`64 * 0x50` bytes).
const TRACK_SIZE: u32 = 0x50;
const MAX_TRACKS: u32 = 0x40;
/// The scratch buffer `AnimController_EvaluatePose` collects the tracks in.
const TRACKS_SIZE: u32 = MAX_TRACKS * TRACK_SIZE;
/// The guest memory the pose evaluation lends: the tracks at its bottom and 0x70 bytes above them
/// (where the old body saved its registers), so the end of a full buffer (`tracks + 64 * 0x50`,
/// passed on as the next list's destination) stays inside the lent memory.
const POSE_LEND: u32 = TRACKS_SIZE + 0x70;

/// `bool AnimController_IsLayerAnimFinished(AnimController* this, int layer)` (0x312ae8): the
/// finished flag of the first sequence of the layer's list. (No null check: a layer without a
/// sequence reads address `0xc0`.)
pub fn anim_controller_is_layer_anim_finished(c: &mut Cpu, this: u32, layer: u32) -> R<u32> {
    let lists = read_anim(c, this, |a| a.sequencer);
    let seq = gcall(
        c,
        ANIM_SEQ_LIST_GET_AT,
        [lists.wrapping_add(layer.wrapping_shl(3)), 0],
    )?;
    Ok(read_sequence(c, seq, |s| s.end_event) as u32)
}

/// `void AnimController_EvaluatePose(AnimController* this, Pose* out)` (0x312598): collects the
/// tracks of the six layers' lists (each list gets the room the earlier ones left; the lists
/// pointer is read again for every layer) into a lent track buffer (`TRACKS_SIZE` bytes: the
/// register-level callees fill and read it) and blends them into `out` with the controller's
/// model.
pub fn anim_controller_evaluate_pose(c: &mut Cpu, this: u32, out: u32) -> R<()> {
    ssx3_game_base::scratch::lend(c, POSE_LEND, |c, tracks| {
        evaluate_pose_into(c, this, out, tracks)
    })
}

fn evaluate_pose_into(c: &mut Cpu, this: u32, out: u32, tracks: u32) -> R<()> {
    let mut n = 0u32;
    for layer in 0..LAYER_COUNT {
        let lists = read_anim(c, this, |a| a.sequencer);
        let got = gcall(
            c,
            ANIM_SEQ_LIST_COLLECT_TRACKS,
            [
                lists.wrapping_add(layer << 3),
                tracks.wrapping_add(n.wrapping_mul(TRACK_SIZE)),
                MAX_TRACKS.wrapping_sub(n),
            ],
        )?;
        n = n.wrapping_add(got);
    }
    let model = read_anim(c, this, |a| a.anim_model);
    gcall(c, RIDER_MODEL_BLEND_ANIM_POSE, [model, n, tracks, out])?;
    Ok(())
}

// --- Irradiance. --------------------------------------------------------------------------------

const IRRADIANCE_ADD_SCALED: u32 = 0x0038_9590;
const IRRADIANCE_ADD_CAMERA_RELATIVE_LIGHT: u32 = 0x0038_9cb8;
/// An irradiance set: ten quadwords of coefficients.
const IRRADIANCE_SIZE: u32 = 0xa0;
/// The sky's set of irradiance entries (`count` at `+4`) and the colour its ambient entry is
/// scaled by; the index of the entry in use is the word at `gp + 0x12d4`.
const SKY_SET: u32 = 0x0050_47f8;
const SKY_COUNT_AT: u32 = 4;
const SKY_AMBIENT_COLOUR: u32 = 0x0050_4810;
const SKY_ENTRY_INDEX: u32 = GP + 0x12d4;
const ONE: u32 = 0x3f80_0000;

/// `void Irradiance_Clear(Irradiance* irr)` (0x389260): zero the ten records (0xa0 bytes), as
/// word stores. A set that lives as a typed `cIrradiance` (the rider's at `rider + 0x7c0`, the
/// world light manager's) is cleared typed; any other address keeps the old word stores (the
/// store address is word-aligned, also through the aliases of RAM).
pub fn irradiance_clear(c: &mut Cpu, irr: u32) {
    if c.live_object::<Irradiance>(irr).is_some() {
        with_irradiance(c, irr, |s| s.vectors = [[0.0; 4]; 10]);
        return;
    }
    if let Some(at) = ram_span(irr & !3, IRRADIANCE_SIZE) {
        c.bus.ram[at..at + IRRADIANCE_SIZE as usize].fill(0);
        mark_span(c, at, IRRADIANCE_SIZE as usize);
    } else {
        for i in 0..IRRADIANCE_SIZE / 4 {
            c.bus.write32(irr.wrapping_add(4 * i), 0);
        }
    }
}

/// `void Irradiance_BuildSH(Irradiance* irr, Light* sun)` (0x389c38): clear the coefficients,
/// add the sky's ambient entry (the one the index word names, clamped to the set) scaled by 1.0,
/// then add the sun's camera-relative light when there is one.
pub fn irradiance_build_sh(c: &mut Cpu, irr: u32, sun: u32) -> R<()> {
    call_irradiance_clear(c, irr)?;
    if rd(c, SKY_SET + SKY_COUNT_AT) as i32 > 0 {
        let index = rd(c, SKY_ENTRY_INDEX);
        let entry = ssx3_game_render::irradiance_samples::call_get_entry(c, SKY_SET, index)?;
        c.f[12] = ONE;
        gcall(c, IRRADIANCE_ADD_SCALED, [irr, entry, SKY_AMBIENT_COLOUR])?;
    }
    if sun != 0 {
        c.f[12] = ONE;
        gcall(c, IRRADIANCE_ADD_CAMERA_RELATIVE_LIGHT, [irr, sun])?;
    }
    Ok(())
}

// --- Adapters. ----------------------------------------------------------------------------------

/// Finish a function that made calls: put the caller's return address back (nothing if a callee
/// unwound) and leave the integer result.
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_memset(c: &mut Cpu) {
    let r = memset(c, arg(c, 0), arg(c, 1), arg(c, 2));
    set_ret(c, r);
    ret(c);
}

fn a_ea_mem_set(c: &mut Cpu) {
    ea_mem_set(c, arg(c, 0), arg(c, 1), arg(c, 2) as i32);
    ret(c);
}

fn a_ea_mem_copy(c: &mut Cpu) {
    ea_mem_copy(c, arg(c, 0), arg(c, 1), arg(c, 2) as i32);
    ret(c);
}

fn a_strcpy(c: &mut Cpu) {
    let r = strcpy(c, arg(c, 0), arg(c, 1));
    set_ret(c, r);
    ret(c);
}

fn a_strcmp(c: &mut Cpu) {
    let r = strcmp(c, arg(c, 0), arg(c, 1));
    set_ret(c, r);
    ret(c);
}

fn a_ea_shell_sort_pairs(c: &mut Cpu) {
    ea_shell_sort_pairs(c, arg(c, 0) as i32, arg(c, 1), arg(c, 2));
    ret(c);
}

fn a_irradiance_clear(c: &mut Cpu) {
    irradiance_clear(c, arg(c, 0));
    ret(c);
}

fn a_irradiance_build_sh(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = irradiance_build_sh(c, arg(c, 0), arg(c, 1));
    done(c, ra, r.map(|()| 0));
}

fn a_anim_controller_is_layer_anim_finished(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_controller_is_layer_anim_finished(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}

fn a_anim_controller_evaluate_pose(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_controller_evaluate_pose(c, arg(c, 0), arg(c, 1));
    done(c, ra, r.map(|()| 0));
}

/// The replacements of this unit: (address, adapter, name).
/// Irradiance_Clear called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_irradiance_clear(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00389260;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked()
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
        irradiance_clear(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// strcmp called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_strcmp(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004165a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked()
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

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0031_2598,
        a_anim_controller_evaluate_pose,
        "AnimController_EvaluatePose",
    ),
    (
        0x0031_2ae8,
        a_anim_controller_is_layer_anim_finished,
        "AnimController_IsLayerAnimFinished",
    ),
    (0x0038_9260, a_irradiance_clear, "Irradiance_Clear"),
    (0x0038_9c38, a_irradiance_build_sh, "Irradiance_BuildSH"),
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
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, put_words};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 200;
    /// The controller's sequencer block pointer, and a sequence's end-event word.
    const AC_LAYERS: u32 = 0x50;
    const AC_MODEL: u32 = 0x54;
    const SEQ_FINISHED: u32 = 0xc0;
    /// The gate word of the fakes: they answer only while it holds the magic.
    const GATE: u32 = DATA + 0x6d0;
    const MAGIC: u32 = 0x4e38_4504;
    /// Where the wrapper stores `v0`.
    const RES: u32 = DATA + 0x8_f000;
    /// Two 16 KiB buffers: the strings, the fills and the copies.
    const BUF_A: u32 = DATA + 0x8_0000;
    const BUF_B: u32 = DATA + 0x8_4000;
    /// The controller, its lists, the sequence nodes and the fakes' records.
    const SELF: u32 = DATA + 0x8_8000;
    const LISTS: u32 = DATA + 0x8_8100;
    const NODES: u32 = DATA + 0x8_8400;
    /// The irradiance set, its sun and the sky's entries.
    const IRR: u32 = DATA + 0x8_a000;
    const SUN: u32 = DATA + 0x8_a200;
    const ENTRIES: u32 = DATA + 0x8_a400;
    const REC: u32 = DATA + 0x8_b000;
    const ANS: u32 = DATA + 0x8_b100;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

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

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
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

    /// `Irradiance_Clear`: the set at every word alignment, through the alias of RAM, over
    /// random words around it.
    #[test]
    fn irradiance_clear_boundary() {
        fakes::boundary_mapped(
            a_irradiance_clear,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x4e38_4504 ^ 0x9260, 0);
                c.pc = 0x0038_9260;
                fill(c, &mut r, IRR - 0x40, 0x80);
                let at = IRR + pick(&mut r, &[0, 0, 0, 4, 1, 3, 16]);
                let at = at.wrapping_add(alias(&mut r));
                // About half the seeds: the set at `IRR` is a typed `cIrradiance` (the typed
                // clear); the others keep the old word stores at every alignment and alias.
                if seed % 2 == 0 {
                    c.object::<Irradiance>(IRR);
                    args(c, &[IRR]);
                } else {
                    args(c, &[at]);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// `AnimController_IsLayerAnimFinished`: the real `AnimSeqList_GetAt`, a layer with a
    /// sequence (its flag random) and without one (the flag word read at `0xc0`).
    #[test]
    fn anim_controller_is_layer_anim_finished_boundary() {
        store_v0!(typed, a_anim_controller_is_layer_anim_finished);
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x4e38_4504 ^ 0x2ae8, 0);
                c.pc = 0x0031_2ae8;
                fill(c, &mut r, SELF, 0x40);
                let lists = LISTS + pick(&mut r, &[0, 8, 0x10]);
                put32(c, SELF + AC_LAYERS, lists);
                for layer in 0..8 {
                    let head = if r.next_u32() % 4 == 0 {
                        0
                    } else {
                        NODES + 0x100 * (r.next_u32() % 8)
                    };
                    put32(c, lists + 8 * layer, r.next_u32());
                    put32(c, lists + 8 * layer + 4, head);
                }
                for node in 0..8 {
                    fill(c, &mut r, NODES + 0x100 * node, 0x40);
                }
                put32(c, SEQ_FINISHED, r.next_u32());
                let layer = r.next_u32() % 8;
                args(c, &[SELF, layer]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn arm(c: &mut Cpu) {
        hook(0x0031_4418, fake_collect, prev_cell(fake_collect));
        hook(0x0030_f2b0, fake_blend, prev_cell(fake_blend));
        hook(0x0038_9cb8, fake_light, prev_cell(fake_light));
        c.bus.write32(GATE, MAGIC);
        put32(c, REC, 0);
    }

    /// `AnimSeqList_CollectTracks` answers the wanted count of its list (the room it was given
    /// at most), and on its second call switches the controller to another lists pointer
    /// (`REC + 4`, when set): the lists pointer is read again for each layer.
    fn fake_collect(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_collect));
        }
        let list = c.g[A0][0] as u32;
        let room = c.g[A2][0] as u32;
        let want = c.bus.read32(ANS + 4 * ((list >> 3) & 15));
        let v = if room <= MAX_TRACKS {
            want % (room + 1)
        } else {
            want % 8
        };
        let calls = c.bus.read32(REC);
        c.bus.write32(REC, calls + 1);
        let switch = c.bus.read32(REC + 4);
        if calls == 1 && switch != 0 {
            c.bus.write32(SELF + AC_LAYERS, switch);
        }
        answer(c, v);
    }

    fn fake_blend(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_blend));
        }
        answer(c, 0);
    }

    /// `Irradiance_AddCameraRelativeLight` records its arguments and the scale.
    fn fake_light(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_light));
        }
        let n = c.bus.read32(REC);
        let at = REC + 0x10 + 0x10 * n;
        let (a0, a1, f12) = (c.g[A0][0] as u32, c.g[A1][0] as u32, c.f[12]);
        c.bus.write32(at, a0);
        c.bus.write32(at + 4, a1);
        c.bus.write32(at + 8, f12);
        c.bus.write32(REC, n + 1);
        answer(c, 0);
    }

    /// `AnimController_EvaluatePose`: the six lists answer counts that fit, fill the 64 tracks
    /// and exceed them (the room shrinks to 0 and then is not reduced further); the lists
    /// pointer changes under the loop on some seeds; the model and the output pass through.
    #[test]
    fn anim_controller_evaluate_pose_boundary() {
        fakes::boundary_mapped(
            a_anim_controller_evaluate_pose,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x4e38_4504 ^ 0x2598, 0);
                c.pc = 0x0031_2598;
                arm(c);
                fill(c, &mut r, SELF, 0x40);
                let lists = LISTS + 8 * (r.next_u32() % 4);
                put32(c, SELF + AC_LAYERS, lists);
                put32(c, SELF + AC_MODEL, BUF_B + 4 * (r.next_u32() % 64));
                for i in 0..16 {
                    let rnd = r.next_u32();
                    let want = pick(&mut r, &[0, 1, 5, 12, 30, 64, 100, rnd]);
                    put32(c, ANS + 4 * i, want);
                }
                if r.next_u32() % 3 == 0 {
                    put32(c, REC + 4, lists + 0x18);
                }
                let out = BUF_A + 0x10 * (r.next_u32() % 16);
                args(c, &[SELF, out]);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// `Irradiance_BuildSH`: the real `Irradiance_Clear`, `Irradiance_GetEntry` and
    /// `Irradiance_AddScaled` over a sky with 0 (nothing added), negative and 1 to 4 entries,
    /// the index inside, past the end and negative; a sun or none (the camera-relative light is
    /// a fake that records its arguments and the scale).
    #[test]
    fn irradiance_build_sh_boundary() {
        fakes::boundary_mapped(
            a_irradiance_build_sh,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x4e38_4504 ^ 0x9c38, 0);
                c.pc = 0x0038_9c38;
                arm(c);
                for i in 0..0x80 {
                    let v = r.f32(100.0);
                    put32(c, IRR - 0x40 + 4 * i, v);
                }
                for i in 0..0x90 {
                    let v = r.f32(100.0);
                    put32(c, ENTRIES - 0xa0 + 4 * i, v);
                }
                for i in 0..0x10 {
                    let v = r.f32(10.0);
                    put32(c, SKY_SET + 4 * i, v);
                }
                let count = pick(&mut r, &[u32::MAX, 0, 1, 2, 3, 4, 4]);
                put32(c, SKY_SET + SKY_COUNT_AT, count);
                put32(c, SKY_SET + 8, ENTRIES);
                let index = pick(&mut r, &[0, 1, 2, 3, 7, u32::MAX]);
                put32(c, GAME_GP + 0x12d4, index);
                let sun = pick(&mut r, &[0, 0, SUN]);
                args(c, &[IRR, sun]);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
