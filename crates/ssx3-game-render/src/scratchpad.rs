//! Scratchpad transfers and the renderer's ring of scratch buffers.
//!
//! A transfer to or from the scratchpad is a plain copy (#411, `ssx3_game_base::spr`): it is
//! complete when the call returns, so no DMA channel register is written or polled and a wait
//! for a channel to go idle has nothing to wait for.

use crate::abi::{self, arg, arg64};
use crate::call::{Flow, Unwound, call_ptr};
use crate::guest::Addr;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, V0, V1};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::spr;

const TO_SPR: u32 = 0x0037_1d10;
const FROM_SPR: u32 = 0x0037_1dd8;
const BEGIN: u32 = 0x0038_f460;
const END: u32 = 0x0038_f598;
const NEXT: u32 = 0x0038_f6a8;

/// SprStream_BeginBlock called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_begin(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0038f460;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_begin)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (stream, memory, bytes) = (
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
        );
        let (packet, slot) = begin(c, stream, memory, bytes as i64);
        abi::set_reg(c, V0, packet);
        abi::set_word(c, V1, slot);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SprStream_EndBlock called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_end(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0038f598;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_end)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (stream, bytes, flags) = (
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
        );
        call_and_return(c, |c| end(c, stream, bytes, flags));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SprStream_EndBlockAligned called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_end_aligned(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0038f668;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_end_aligned)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (stream, cursor, flags) = (
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
        );
        call_and_return(c, |c| end_aligned(c, stream, cursor as u32, flags));
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SprStream_Upload called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_upload(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0038f708;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_upload)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let buffer = Addr(abi::r32(c, GP)).off(UPLOAD_GP);
        let (source, bytes, flags) = (
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
        );
        let current = upload(c, source, bytes as u32, flags, buffer);
        abi::set_reg(c, V0, current);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (TO_SPR, a_dma_to, "Dma_ToScratchpad"),
    (FROM_SPR, a_dma_from, "Dma_FromScratchpad"),
    (BEGIN, a_begin, "SprStream_BeginBlock"),
    (0x0038_f4f8, a_begin_upload, "SprStream_BeginBlockUpload"),
    (END, a_end, "SprStream_EndBlock"),
    (0x0038_f668, a_end_aligned, "SprStream_EndBlockAligned"),
    (NEXT, a_next, "SprStream_NextIndex"),
    (0x0038_f708, a_upload, "SprStream_Upload"),
];

/// Transfer flag: wait for the transfer to finish. (Flag 4, wait for the channel to go idle
/// first, has nothing to wait for either.)
const WAIT_AFTER: u32 = 2;
/// `CHCR.STR`: what the old body left as its status when it did not wait for the transfer.
const START: u32 = 0x100;
/// The DMA register segment: what the old body's idle poll left as its address.
const MMIO: u32 = 0x1000_0000;
/// The channel's `QWC` register holds 16 bits of the count.
const QWC_MASK: u32 = 0xffff;

/// Which way a scratchpad transfer goes (the old body's DMA channel).
#[derive(Clone, Copy)]
enum Direction {
    /// Main memory into the scratchpad (channel 9).
    ToScratchpad,
    /// The scratchpad out to main memory (channel 8).
    FromScratchpad,
}

impl Direction {
    /// The channel's `CHCR` address: where the old body left its address after a transfer it
    /// did not wait for.
    fn control(self) -> u32 {
        match self {
            Self::ToScratchpad => 0x1000_d400,
            Self::FromScratchpad => 0x1000_d000,
        }
    }
}

/// What `Dma_ToScratchpad` and `Dma_FromScratchpad` leave in `v0` and `v1`: the status and
/// address of the old body's last channel poll, the same constants now that the transfer is
/// done when the call returns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DmaResult {
    /// `v0`: 0 after a wait for the transfer, else `CHCR.STR` (0x100).
    pub status: u32,
    /// `v1`: the DMA segment after a wait, else the channel's `CHCR` address.
    pub address: u32,
}

/// Copy `count` quadwords between `memory` and the scratchpad at `scratch`, with the
/// controller's addressing (`spr`): `count` keeps the 16 bits `QWC` holds. Nothing is ever in
/// flight, so neither wait flag waits; they only choose the result words.
fn transfer(
    c: &mut Cpu,
    direction: Direction,
    memory: u32,
    scratch: u32,
    count: u32,
    flags: u32,
) -> DmaResult {
    let qwords = count & QWC_MASK;
    match direction {
        Direction::ToScratchpad => spr::to_scratchpad(c, memory, scratch, qwords),
        Direction::FromScratchpad => spr::from_scratchpad(c, scratch, memory, qwords),
    }
    if flags & WAIT_AFTER != 0 {
        DmaResult {
            status: 0,
            address: MMIO,
        }
    } else {
        DmaResult {
            status: START,
            address: direction.control(),
        }
    }
}

/// `Dma_ToScratchpad(memory, scratch, qwords, flags)` (0x371d10): `qwords` quadwords from
/// `memory` into the scratchpad at `scratch`.
pub fn dma_to_scratchpad(
    c: &mut Cpu,
    memory: u32,
    scratch: u32,
    qwords: u32,
    flags: u32,
) -> DmaResult {
    transfer(c, Direction::ToScratchpad, memory, scratch, qwords, flags)
}

/// `Dma_FromScratchpad(scratch, memory, qwords, flags)` (0x371dd8): `qwords` quadwords from the
/// scratchpad at `scratch` to `memory`.
pub fn dma_from_scratchpad(
    c: &mut Cpu,
    scratch: u32,
    memory: u32,
    qwords: u32,
    flags: u32,
) -> DmaResult {
    transfer(c, Direction::FromScratchpad, memory, scratch, qwords, flags)
}

fn finish_dma(c: &mut Cpu, result: DmaResult) {
    abi::set_ret(c, result.status);
    abi::set_word(c, V1, result.address);
    abi::ret(c);
}

fn a_dma_to(c: &mut Cpu) {
    let [memory, scratch, count, flags] = [0, 1, 2, 3].map(|i| arg(c, i));
    let result = dma_to_scratchpad(c, memory, scratch, count, flags);
    finish_dma(c, result);
}

fn a_dma_from(c: &mut Cpu) {
    let [scratch, memory, count, flags] = [0, 1, 2, 3].map(|i| arg(c, i));
    let result = dma_from_scratchpad(c, scratch, memory, count, flags);
    finish_dma(c, result);
}

const BUFFERS: u32 = 4;
const BEGIN_INDEX: u32 = 8;
const END_INDEX: u32 = 0xc;
const CAPACITY: u32 = 0x10;
const SCRATCH: u32 = 0x14;
const MEMORY: u32 = 0x20;
const LENGTH: u32 = 0x2c;
const UPLOAD_GP: u32 = 0x2a94;

/// Run a body that calls out (each call sets `ra`), then return to the
/// caller unless a callee unwound. No guest stack: nothing the body or its
/// callees read lives there.
pub(crate) fn call_and_return(c: &mut Cpu, run: impl FnOnce(&mut Cpu) -> Flow) {
    let ra = abi::reg(c, RA);
    if run(c).is_ok() {
        abi::set_reg(c, RA, ra);
        abi::ret(c);
    }
}

/// The stream forwards whole pointers and flags. Leave unlisted arguments
/// as the preceding call left them.
fn call(c: &mut Cpu, target: u32, ret: u32, args: &[u64]) -> Result<u64, Unwound> {
    for (i, &value) in args.iter().enumerate() {
        abi::set_reg(c, A0 + i, value);
    }
    call_ptr(c, target, ret)?;
    Ok(c.g[V0][0])
}

fn qwords(bytes: u32) -> u64 {
    (bytes as i32 >> 4) as i64 as u64
}

/// `SprStream_BeginBlock(stream, memory, bytes, flags)`: claim the next scratch buffer and
/// remember its main-memory partner; a negative size requests the stream's full capacity.
/// Returns the buffer's scratch address (`v0`) and its ring slot (`v1`).
///
/// With flag 4 the old body first waited for channel 8 (`Dma_WaitFromScratchpad`):
/// nothing is ever in flight (#411), so there is nothing to wait for.
fn begin(c: &mut Cpu, stream: u64, memory: u64, bytes: i64) -> (u64, u32) {
    let ring = Addr(stream as u32);
    let length = if bytes < 0 {
        ring.off(CAPACITY).lw(c)
    } else {
        qwords(bytes as u32)
    };
    let index = ring.off(BEGIN_INDEX).read_u32(c);
    let count = ring.off(BUFFERS).read_u32(c);
    let next = index.wrapping_add(1);
    let (_, wrapped) = abi::div(c, next, count);
    ring.off(BEGIN_INDEX).write_u32(c, wrapped);
    let slot = ring.off(index << 2);
    slot.off(MEMORY).sw(c, memory);
    slot.off(LENGTH).sw(c, length);
    let packet = slot.off(SCRATCH).lw(c);
    (packet, slot.0)
}

fn a_begin(c: &mut Cpu) {
    let (stream, memory, bytes) = (arg64(c, 0), arg64(c, 1), arg64(c, 2));
    let (packet, slot) = begin(c, stream, memory, bytes as i64);
    abi::set_reg(c, V0, packet);
    abi::set_word(c, V1, slot);
    abi::ret(c);
}

/// `SprStream_BeginBlockUpload(stream, memory, bytes, flags)`: reserve a buffer without
/// waiting, copy `memory` into it (the flags go to the transfer) and return its scratch
/// address.
fn begin_upload(
    c: &mut Cpu,
    stream: u64,
    memory: u64,
    bytes: u64,
    flags: u64,
) -> Result<u64, Unwound> {
    let packet = call(c, BEGIN, 0x0038_f524, &[stream, memory, bytes, 0])?;
    let size = qwords(bytes as u32);
    dma_to_scratchpad(c, memory as u32, packet as u32, size as u32, flags as u32);
    Ok(packet)
}

fn a_begin_upload(c: &mut Cpu) {
    let [stream, memory, bytes, flags] = [0, 1, 2, 3].map(|i| arg64(c, i));
    call_and_return(c, |c| {
        let packet = begin_upload(c, stream, memory, bytes, flags)?;
        abi::set_reg(c, V0, packet);
        Ok(())
    });
}

/// `SprStream_EndBlock(stream, bytes, flags)`: finish a buffer. An empty block advances
/// without a transfer; the old body first waited for channel 8 when `flags` asked for a wait,
/// which nothing in flight makes a no-op (#411). A full block is copied out to its partner,
/// and the copy can land on the ring itself: the index, buffer count and destination table are
/// read again after it.
fn end(c: &mut Cpu, stream: u64, bytes: u64, flags: u64) -> Flow {
    let ring = Addr(stream as u32);
    if bytes == 0 {
        let index = ring.off(END_INDEX).read_u32(c);
        let slot = ring.off(index << 2);
        abi::set_ret(c, slot.0);
        let address = slot.off(MEMORY).lw(c);
        call(c, NEXT, 0x0038_f5e4, &[stream])?;
        abi::set_reg(c, V0, address);
    } else {
        let length = qwords(bytes as u32);
        let index = ring.off(END_INDEX).read_u32(c);
        let slot = ring.off(index << 2);
        let destination = slot.off(MEMORY).lw(c);
        let source = slot.off(SCRATCH).lw(c);
        dma_from_scratchpad(
            c,
            source as u32,
            destination as u32,
            length as u32,
            flags as u32,
        );
        let index = ring.off(END_INDEX).read_u32(c);
        let count = ring.off(BUFFERS).read_u32(c);
        let (_, wrapped) = abi::div(c, index.wrapping_add(1), count);
        let base = ring.off(MEMORY).off(index << 2).read_u32(c);
        ring.off(END_INDEX).write_u32(c, wrapped);
        abi::set_ret(c, base.wrapping_add((length as u32) << 4));
        abi::set_word(c, V1, count);
    }
    Ok(())
}

fn a_end(c: &mut Cpu) {
    let (stream, bytes, flags) = (arg64(c, 0), arg64(c, 1), arg64(c, 2));
    call_and_return(c, |c| end(c, stream, bytes, flags));
}

/// Round the distance from the selected scratch buffer up to a quadword.
fn end_aligned(c: &mut Cpu, stream: u64, cursor: u32, flags: u64) -> Flow {
    let ring = Addr(stream as u32);
    let index = ring.off(END_INDEX).read_u32(c);
    let slot = ring.off(index << 2);
    let start = slot.off(SCRATCH).lw(c);
    let bytes = cursor.wrapping_sub(start as u32);
    let aligned = bytes.wrapping_add(15) & !15;
    abi::set_ret(c, bytes);
    abi::set_word(c, V1, slot.0);
    call(c, END, 0x0038_f698, &[stream, sx(aligned), flags, start])?;
    Ok(())
}

fn a_end_aligned(c: &mut Cpu) {
    let (stream, cursor, flags) = (arg64(c, 0), arg64(c, 1), arg64(c, 2));
    call_and_return(c, |c| end_aligned(c, stream, cursor as u32, flags));
}

/// Advance the stream's read index using the signed remainder.
fn next(c: &mut Cpu, ring: Addr) -> (u32, u32) {
    let index = ring.off(END_INDEX);
    let next = index.read_u32(c).wrapping_add(1);
    let count = ring.off(BUFFERS).read_u32(c);
    let (_, wrapped) = abi::div(c, next, count);
    index.write_u32(c, wrapped);
    (next, count)
}

fn a_next(c: &mut Cpu) {
    let ring = Addr(arg(c, 0));
    let (index, count) = next(c, ring);
    abi::set_ret(c, index);
    abi::set_word(c, V1, count);
    abi::ret(c);
}

/// `SprStream_Upload(source, bytes, flags)`: copy `source` into the global scratch buffer
/// (`gp + 0x2a94`) and return the buffer's address, read again after the copy.
fn upload(c: &mut Cpu, source: u64, bytes: u32, flags: u64, buffer: Addr) -> u64 {
    let size = qwords(bytes);
    let destination = buffer.lw(c);
    dma_to_scratchpad(
        c,
        source as u32,
        destination as u32,
        size as u32,
        flags as u32,
    );
    buffer.lw(c)
}

fn a_upload(c: &mut Cpu) {
    let buffer = Addr(abi::r32(c, GP)).off(UPLOAD_GP);
    let (source, bytes, flags) = (arg64(c, 0), arg64(c, 1), arg64(c, 2));
    let current = upload(c, source, bytes as u32, flags, buffer);
    abi::set_reg(c, V0, current);
    abi::ret(c);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{DATA, GAME_GP, Rng, SP as STACK, fakes, fill, fresh};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, SP};

    const WAIT_FROM_SPR: u32 = 0x0038_f768;
    const GATE: u32 = DATA + 0x65_1000;
    const MAGIC: u32 = 0x38f4_1dd8;
    const STOP: u32 = GATE + 4;
    const MODE: u32 = GATE + 8;
    const CALLS: u32 = GATE + 12;
    const DEPTH: u32 = GATE + 16;
    const RING: u32 = GATE + 0x144;
    const RAM: u32 = GATE + 0x680;
    const OUT: u32 = GATE + 0x800;
    /// The whole scratchpad, copied by the journal (the boundary compares RAM only).
    const SPR_COPY: u32 = OUT + 0x400;
    const GLOBAL: u32 = GAME_GP + 0x2a94;
    const STREAM: u64 = 0xabcd_9876_0000_0000 | RING as u64;
    const SOURCE: u64 = 0x1fe2_0123_0000_0000 | RAM as u64;

    /// The transfers and channel 8's wait are plain Rust calls on the typed side (#411): the
    /// old body's calls of them are not compared. On the old side they run the installed ports,
    /// and what they do (the copy) is in the RAM and scratchpad the journal compares.
    fn map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            TO_SPR | FROM_SPR | WAIT_FROM_SPR => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    fn journal_with(c: &mut Cpu, with_v1: bool) {
        let stop = c.bus.read32(STOP);
        for (i, reg) in [V0, V1, SP].into_iter().enumerate() {
            // `sp` after an unwind: the old body left its frame open, the typed one has none.
            if (reg == SP && stop != 0) || (reg == V1 && !with_v1) {
                continue;
            }
            let value = abi::gpr128(c, reg);
            c.bus.write128(OUT + i as u32 * 16, value);
        }
        c.bus.write32(OUT + 48, c.pc);
        c.bus.write32(OUT + 52, c.f[0]);
        c.bus.write64(OUT + 56, c.lo[0]);
        c.bus.write64(OUT + 64, c.hi[0]);
        if stop != 0 {
            assert_eq!(c.bus.read32(CALLS), stop);
            assert_eq!(c.pc, 0xdead_0000 + stop * 16);
        }
        for i in 0..0x400 {
            let word = c.bus.read128(0x7000_0000 + i * 16);
            c.bus.write128(SPR_COPY + i * 16, word);
        }
    }

    fn journal(c: &mut Cpu) {
        journal_with(c, true);
    }

    /// For the stream functions that end with an upload: their `v1` is what the transfer left,
    /// a leftover no caller reads (they return one word), and native code leaves none.
    fn journal_v0(c: &mut Cpu) {
        journal_with(c, false);
    }

    fn record_call(c: &mut Cpu, target: u32) {
        assert_eq!(c.pc, target);
        let n = c.bus.read32(CALLS) + 1;
        assert!(n <= 2);
        c.bus.write32(CALLS, n);
        let at = OUT + n * 0x100;
        c.bus.write32(at, target);
        c.bus.write32(at + 4, c.f[0]);
        for (i, reg) in [V0, V1, SP, RA].into_iter().enumerate() {
            let value = if reg == SP {
                // At or below the fixture's `sp` (the old body's frame, or none): one token.
                assert!(abi::r32(c, SP) <= STACK);
                0
            } else {
                c.g[reg][0]
            };
            c.bus.write64(at + 8 + i as u32 * 8, value);
        }
        for i in 0..8 {
            let value = arg64(c, i);
            c.bus.write64(at + 40 + i as u32 * 8, value);
        }
        for i in 12..=15 {
            c.bus.write32(at + 104 + (i as u32 - 12) * 4, c.f[i]);
        }
        let mode = c.bus.read32(MODE);
        if mode & (1 << (n - 1)) != 0 {
            c.g[V0][0] = 0x8123_4567_7000_01a0 | (n as u64) << 12;
            c.g[V1][0] = 0xa123_4567_8999_a0ff;
            c.f[0] = 0x42c4_0000;
        }
        // Mutate fields which the caller must read again or must have saved.
        let receiver = arg(c, 0);
        match target {
            0x0038_f460 | 0x0038_f598 => c.bus.write32(receiver + 4, 7),
            0x0038_f6a8 => c.bus.write32(receiver + 0x24, 0xdead_1234),
            _ => unreachable!(),
        }
        for i in 0..8 {
            c.g[A0 + i][0] = 0x5abc_0000 + i as u64;
        }
        if c.bus.read32(STOP) == n {
            c.pc = 0xdead_0000 + n * 16;
        } else {
            abi::ret(c);
        }
    }

    fn install() {
        macro_rules! hook {
            ($fake:ident, $slot:ident, $old:ident, $target:expr) => {{
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c);
                    }
                    record_call(c, $target);
                }
                fakes::hook(ssx3_game_base::ports::named(stringify!(s12::$slot)), $fake);
            }};
        }
        hook!(
            fake_begin,
            OVERRIDE_0038F460,
            f_0038f460__generated,
            0x0038_f460
        );
        hook!(
            fake_end,
            OVERRIDE_0038F598,
            f_0038f598__generated,
            0x0038_f598
        );
        hook!(
            fake_next,
            OVERRIDE_0038F6A8,
            f_0038f6a8__generated,
            0x0038_f6a8
        );
    }

    fn setup(c: &mut Cpu, seed: u32, entry: u32, depth: u32, stop: u32, mode: u32) {
        let mut rng = fakes::machine(c, seed, entry as u64, 0);
        c.pc = entry;
        fill(c, &mut rng, RING, 16);
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(STOP, stop);
        c.bus.write32(DEPTH, depth);
        c.bus.write32(MODE, mode);
        c.bus.write32(CALLS, 0);
        c.bus.write32(RING + 4, 3);
        c.bus.write32(RING + 8, 1);
        c.bus.write32(RING + 12, 0);
        for i in 0..3 {
            c.bus.write32(RING + 0x14 + i * 4, 0x7000_0130 + i * 0x100);
            c.bus.write32(RING + 0x20 + i * 4, RAM + i * 16);
        }
        c.g[A0][0] = STREAM;
        c.g[A1][0] = SOURCE;
    }

    /// Random words in the transfers' main memory and in the whole scratchpad, so that every
    /// copy shows.
    fn fill_memory(c: &mut Cpu, seed: u32) {
        let mut rng = Rng(0x5c4a_7c11_d00d_0001 ^ (u64::from(seed) << 8));
        fill(c, &mut rng, RAM, 64);
        for chunk in c.bus.spr.chunks_exact_mut(4) {
            chunk.copy_from_slice(&rng.next_u32().to_le_bytes());
        }
    }

    // Negative sizes use capacity even if the low word is positive. Flag 4 (the old body's
    // wait for channel 8) changes nothing; a zero buffer count is the zero divisor.
    #[test]
    fn spr_stream_begin_block_boundary() {
        install();
        fakes::boundary_mapped(
            |c| {
                a_begin(c);
                journal(c);
            },
            40,
            &|c, seed| {
                setup(c, seed, 0x0038_f460, 0x40, 0, 0);
                c.g[A2][0] = [0, 0x2f, u64::MAX, 0x8000_0000, 0x8000_0000_0000_0010]
                    [(seed / 2 % 5) as usize];
                c.g[A3][0] = if seed % 2 == 0 { 0xaa02 } else { 0xaa06 };
                c.bus
                    .write32(RING + 4, if seed / 10 % 2 == 0 { 3 } else { 0 });
            },
            map,
            &[],
        );
    }

    // Stop at the reserve or not, with the reserve answering a packet or leaving v0 untouched;
    // uploads of 3, 0xffff (a negative size: the 16-bit count) and 0 quadwords.
    #[test]
    fn spr_stream_begin_block_upload_boundary() {
        install();
        fakes::boundary_mapped(
            |c| {
                a_begin_upload(c);
                journal_v0(c);
            },
            36,
            &|c, seed| {
                setup(c, seed, 0x0038_f4f8, 0x50, seed % 2, seed / 2 % 2);
                fill_memory(c, seed);
                c.g[A2][0] = [0x31, u64::MAX, 0x1_8000_0001][(seed / 4 % 3) as usize];
                c.g[A3][0] = 0xace0_0246_0000_0006;
            },
            map,
            &[],
        );
    }

    /// The ring as a download that lands on it (at `RING - 4`, quadword aligned) writes it:
    /// another buffer count, read index and destination table.
    const RING_IMAGE: [u32; 12] = [
        0x1111_0000,
        0x2222_0000,
        2,
        1,
        2,
        0x40,
        0x7000_0130,
        0x7000_0230,
        0x7000_0330,
        RAM,
        RAM + 16,
        0x8765_7744,
    ];

    // Empty blocks advance, with or without flags that once waited, and can stop at the advance.
    // Non-empty blocks (a zero low word is one) download 3, 0 or 0xffff quadwords and re-read
    // the ring after the transfer: in mode 2 the download lands on the ring itself. Run each
    // case from both the first and the second ring slot.
    #[test]
    fn spr_stream_end_block_boundary() {
        install();
        fakes::boundary_mapped(
            |c| {
                a_end(c);
                journal(c);
            },
            160,
            &|c, seed| {
                let (size, flags, stop): (u64, u64, u32) = [
                    (0, 1, 0),
                    (0, 1, 1),
                    (0, 2, 0),
                    (0, 2, 1),
                    (0, 4, 0),
                    (0, 6, 1),
                    (0x1_0000_0000, 4, 0),
                    (0x37, 2, 0),
                    (u64::MAX, 7, 0),
                    (0x8000_0001, 4, 0),
                ][(seed % 10) as usize];
                let mode = seed / 10 % 4;
                setup(c, seed, 0x0038_f598, 0x40, stop, mode);
                fill_memory(c, seed);
                let index = seed / 80;
                c.bus.write32(RING + 12, index);
                c.g[A1][0] = size;
                c.g[A2][0] = 0x12cd_0011_0000_0000 | flags;
                if seed / 40 % 2 != 0 {
                    c.bus.write32(RING + 4, 0);
                }
                if mode & 2 != 0 {
                    c.bus.write32(RING + 0x20 + index * 4, RING - 4);
                    let at = (0x130 + index * 0x100) as usize;
                    for (i, word) in RING_IMAGE.into_iter().enumerate() {
                        let o = at + i * 4;
                        c.bus.spr[o..o + 4].copy_from_slice(&word.to_le_bytes());
                    }
                }
            },
            map,
            &[],
        );
    }

    // Every low nibble, negative differences, aligned zero and wraparound.
    #[test]
    fn spr_stream_end_block_aligned_boundary() {
        install();
        fakes::boundary(
            |c| {
                a_end_aligned(c);
                journal(c);
            },
            80,
            &|c, seed| {
                setup(c, seed, 0x0038_f668, 0x10, seed / 20 % 2, seed / 40 % 2);
                let offset = match seed % 20 {
                    16 => u32::MAX,
                    17 => 0x7fff_ffff,
                    18 => 0x8000_0000,
                    19 => 0xffff_ffe0,
                    n => n,
                };
                c.g[A1][0] = 0x7000_0230u32.wrapping_add(offset) as u64;
                c.g[A2][0] = 0xabc3_0123_0000_0004;
                c.bus.write32(RING + 12, 1);
            },
        );
    }

    // Sizes of 0, 0 (15 bytes), 1, 1 (the 16-bit count of a negative size) and 0xffff
    // quadwords, into a buffer at the start and at the end of the scratchpad.
    #[test]
    fn spr_stream_upload_boundary() {
        fakes::boundary_mapped(
            |c| {
                a_upload(c);
                journal_v0(c);
            },
            20,
            &|c, seed| {
                setup(c, seed, 0x0038_f708, 0x10, 0, 0);
                fill_memory(c, seed);
                c.g[A0][0] = SOURCE;
                c.g[A1][0] = [0, 15, 16, 0x8000_0010, u64::MAX][(seed % 5) as usize];
                c.g[A2][0] = 0xabbc_3210_0000_0006;
                c.bus
                    .write32(GLOBAL, [0x7000_0030, 0x7000_3fe0][(seed / 5 % 2) as usize]);
            },
            map,
            &[],
        );
    }

    // Signed remainder, zero divisor, MIN / -1 and overflow of the index.
    #[test]
    fn spr_stream_next_index_boundary() {
        fakes::boundary_mapped(
            |c| {
                a_next(c);
                journal(c);
            },
            20,
            &|c, seed| {
                setup(c, seed, 0x0038_f6a8, 0, 0, 0);
                c.bus
                    .write32(RING + 4, [3, 0, u32::MAX, 0xffff_fffd][(seed % 4) as usize]);
                c.bus.write32(
                    RING + 12,
                    [0, 2, 0x7fff_ffff, u32::MAX, 0xffff_fff9][(seed / 4 % 5) as usize],
                );
            },
            fakes::kernel_map,
            &[],
        );
    }

    // The old body programs the channel and the DMA model copies (and completes) inside the
    // `CHCR` write; the typed side copies. The channel is idle at entry: every kicker completes
    // its transfer before it returns, so the old body's wait loops are never entered.
    fn setup_dma(c: &mut Cpu, seed: u32, channel: usize) {
        let entry = if channel == 9 {
            0x0037_1d10
        } else {
            0x0037_1dd8
        };
        let mut rng = fakes::machine(c, seed, entry, 0);
        c.pc = entry as u32;
        fill(c, &mut rng, RAM, 64);
        for chunk in c.bus.spr.chunks_exact_mut(4) {
            chunk.copy_from_slice(&rng.next_u32().to_le_bytes());
        }
        // Unaligned tails, wrap at the SPR boundary, the 16-bit count, overlap within the
        // scratchpad (the whole source is read before it is written), and bit 31 and segment 7
        // as scratchpad aliases.
        let (memory, scratch, count): (u32, u32, u32) = [
            (RAM, 0x7050_1230, 0),
            (RAM + 1, 0x7000_7ff7, 4),
            (RAM + 15, 0xffff_c12f, 1),
            (RAM + 8, 0x3ffc, 0xffff_0002),
            (0x7000_0040, 0x7000_0050, 5),
            (0x8000_0067, 0x4052, 5),
            (0x7000_0080, 0x7000_0080, 3),
            (RAM, 0x7000_3fff, 0x1_0003),
        ][(seed % 8) as usize];
        let (src, dst) = if channel == 9 {
            (memory, scratch)
        } else {
            (scratch, memory)
        };
        c.g[A0][0] = 0xa123_3210_0000_0000 | src as u64;
        c.g[A1][0] = 0x35ac_7910_0000_0000 | dst as u64;
        c.g[A2][0] = sx(count);
        c.g[A3][0] = 0x9999_0001 | ((seed / 8 % 4) << 1) as u64;
    }

    #[test]
    fn dma_to_scratchpad_boundary() {
        fakes::boundary_mapped(
            |c| {
                a_dma_to(c);
                journal(c);
            },
            32,
            &|c, seed| setup_dma(c, seed, 9),
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn dma_from_scratchpad_boundary() {
        fakes::boundary_mapped(
            |c| {
                a_dma_from(c);
                journal(c);
            },
            32,
            &|c, seed| setup_dma(c, seed, 8),
            fakes::kernel_map,
            &[],
        );
    }

    fn channel_registers(c: &mut Cpu) -> ([[u32; 4]; 2], u32) {
        let registers = [0x1000_d000u32, 0x1000_d400]
            .map(|base| [0, 0x10, 0x20, 0x80].map(|off| c.bus.read32(base + off)));
        (registers, c.bus.read32(0x1000_e010))
    }

    // A transfer is a copy: no channel register (CHCR, MADR, QWC, SADR) or D_STAT changes.
    #[test]
    fn transfers_write_no_channel_register() {
        let mut c = fresh();
        let before = channel_registers(&mut c);
        let value = 0x0123_4567_89ab_cdef_fedc_ba98_7654_3210;
        c.bus.write128(RAM, value);
        let waited = dma_to_scratchpad(&mut c, RAM, 0x7000_0040, 1, 6);
        assert_eq!(
            waited,
            DmaResult {
                status: 0,
                address: MMIO
            }
        );
        assert_eq!(c.bus.read128(0x7000_0040), value);
        let kicked = dma_from_scratchpad(&mut c, 0x40, RAM + 0x10, 0x1_0001, 4);
        assert_eq!(
            kicked,
            DmaResult {
                status: START,
                address: 0x1000_d000
            }
        );
        assert_eq!(c.bus.read128(RAM + 0x10), value);
        assert_eq!(channel_registers(&mut c), before);
    }
}
