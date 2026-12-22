//! Scratchpad transfer channels and the renderer's ring of scratch buffers.

use crate::abi::{self, arg, arg64};
use crate::call::{call_ptr, Flow, Unwound};
use crate::events::deliver_event_here;
use crate::guest::Addr;
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, SP, V0, V1};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

const TO_SPR: u32 = 0x0037_1d10;
const FROM_SPR: u32 = 0x0037_1dd8;
const BEGIN: u32 = 0x0038_f460;
const END: u32 = 0x0038_f598;
const NEXT: u32 = 0x0038_f6a8;
const WAIT_FROM_SPR: u32 = 0x0038_f768;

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

const WAIT_BEFORE: u32 = 4;
const WAIT_AFTER: u32 = 2;
const START: u32 = 0x100;
const MMIO: u32 = 0x1000_0000;
const MADR: u32 = 0x10;
const QWC: u32 = 0x20;
const SADR: u32 = 0x80;
const SPR_MASK: u32 = 0x3fff;

struct Channel {
    control: Addr,
    before: u32,
    after: u32,
}

const UPLOAD: Channel = Channel {
    control: Addr(0x1000_d400),
    before: 0x0037_1d38,
    after: 0x0037_1db0,
};
const DOWNLOAD: Channel = Channel {
    control: Addr(0x1000_d000),
    before: 0x0037_1e00,
    after: 0x0037_1e78,
};

/// Return the address left by the poll. Only a busy first read enters the
/// loop, where events can complete the transfer. Bound it as in lightman.
fn wait_idle(c: &mut Cpu, control: Addr, head: u32) -> Result<u32, Unwound> {
    const HSYNC: u64 = 294_912_000 * 1001 / 60_000 / 263;
    const MAX_ROUNDS: u32 = 0x4000;
    if control.lw(c) as u32 & START == 0 {
        return Ok(MMIO);
    }
    let mut rounds = 0;
    while control.lw(c) as u32 & START != 0 {
        if rounds == MAX_ROUNDS {
            (c.hooks.fatal)(c, head, "Scratchpad DMA channel never idles");
            return Err(Unwound);
        }
        rounds += 1;
        c.cycles += c.next_event.saturating_sub(c.cycles).clamp(1, HSYNC);
        if c.cycles >= c.next_event {
            deliver_event_here(c, head);
        }
    }
    Ok(control.0)
}

/// Program a normal-mode transfer. The DMA controller handles alignment,
/// wrapping and quadword count truncation, including transfers within SPR.
fn transfer(
    c: &mut Cpu,
    channel: Channel,
    memory: u32,
    scratch: u32,
    count: u32,
    flags: u32,
) -> Result<(u32, u32), Unwound> {
    let control = channel.control;
    if flags & WAIT_BEFORE != 0 {
        wait_idle(c, control, channel.before)?;
    }
    control.off(MADR).sw(c, memory as u64);
    control.off(SADR).sw(c, (scratch & SPR_MASK) as u64);
    control.off(QWC).sw(c, count as u64);
    control.sw(c, START as u64);
    if flags & WAIT_AFTER != 0 {
        Ok((0, wait_idle(c, control, channel.after)?))
    } else {
        Ok((START, control.0))
    }
}

fn finish_dma(c: &mut Cpu, result: Result<(u32, u32), Unwound>) {
    if let Ok((status, address)) = result {
        abi::set_ret(c, status);
        abi::set_word(c, V1, address);
        abi::ret(c);
    }
}

/// Upload main memory into the renderer's scratchpad through channel 9.
fn a_dma_to(c: &mut Cpu) {
    let [memory, scratch, count, flags] = [0, 1, 2, 3].map(|i| arg(c, i));
    let result = transfer(c, UPLOAD, memory, scratch, count, flags);
    finish_dma(c, result);
}

/// Download a completed buffer through channel 8.
fn a_dma_from(c: &mut Cpu) {
    let [scratch, memory, count, flags] = [0, 1, 2, 3].map(|i| arg(c, i));
    let result = transfer(c, DOWNLOAD, memory, scratch, count, flags);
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

/// Only the stack depth crosses a call. Keep the interrupted SP and PC
/// when a callee unwinds.
pub(crate) fn with_stack(c: &mut Cpu, size: u32, run: impl FnOnce(&mut Cpu) -> Flow) {
    let ra = abi::reg(c, RA);
    let sp = abi::r32(c, SP);
    abi::set_word(c, SP, sp.wrapping_sub(size));
    if run(c).is_ok() {
        abi::set_word(c, SP, sp);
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
    Ok(abi::reg(c, V0))
}

fn qwords(bytes: u32) -> u64 {
    (bytes as i32 >> 4) as i64 as u64
}

/// Claim the next scratch buffer and remember its main-memory partner.
/// A negative size requests the stream's full capacity.
fn begin(c: &mut Cpu, stream: u64, memory: u64, bytes: i64, flags: u32) -> Flow {
    if flags & WAIT_BEFORE != 0 {
        call(
            c,
            WAIT_FROM_SPR,
            0x0038_f490,
            &[stream, memory, bytes as u64, WAIT_BEFORE as u64],
        )?;
    }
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
    abi::set_reg(c, V0, packet);
    abi::set_word(c, V1, slot.0);
    Ok(())
}

fn a_begin(c: &mut Cpu) {
    let [stream, memory, bytes, flags] = [0, 1, 2, 3].map(|i| arg64(c, i));
    with_stack(c, 0x40, |c| {
        begin(c, stream, memory, bytes as i64, flags as u32)
    });
}

/// Reserve a buffer without waiting and pass the wait flags to the upload.
fn begin_upload(c: &mut Cpu, stream: u64, memory: u64, bytes: u64, flags: u64) -> Flow {
    let packet = call(c, BEGIN, 0x0038_f524, &[stream, memory, bytes, 0])?;
    call(
        c,
        TO_SPR,
        0x0038_f53c,
        &[memory, packet, qwords(bytes as u32), flags],
    )?;
    abi::set_reg(c, V0, packet);
    Ok(())
}

fn a_begin_upload(c: &mut Cpu) {
    let [stream, memory, bytes, flags] = [0, 1, 2, 3].map(|i| arg64(c, i));
    with_stack(c, 0x50, |c| begin_upload(c, stream, memory, bytes, flags));
}

/// Finish a buffer. Empty blocks advance without a transfer. A download
/// can replace the index, buffer count and destination table.
fn end(c: &mut Cpu, stream: u64, bytes: u64, flags: u64) -> Flow {
    let ring = Addr(stream as u32);
    if bytes == 0 {
        let waits = flags as u32 & (WAIT_BEFORE | WAIT_AFTER);
        if waits != 0 {
            abi::set_ret(c, waits);
            call(c, WAIT_FROM_SPR, 0x0038_f5cc, &[stream, bytes, flags])?;
        }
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
        let memory = slot.off(MEMORY);
        let destination = memory.lw(c);
        let source = slot.off(SCRATCH).lw(c);
        abi::set_ret(c, slot.0);
        abi::set_word(c, V1, memory.0);
        call(
            c,
            FROM_SPR,
            0x0038_f61c,
            &[source, destination, length, flags],
        )?;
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
    let [stream, bytes, flags] = [0, 1, 2].map(|i| arg64(c, i));
    with_stack(c, 0x40, |c| end(c, stream, bytes, flags));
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
    let [stream, cursor, flags] = [0, 1, 2].map(|i| arg64(c, i));
    with_stack(c, 0x10, |c| end_aligned(c, stream, cursor as u32, flags));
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

/// Upload to the global scratch buffer and return its current address.
fn upload(c: &mut Cpu, source: u64, bytes: u32, flags: u64, buffer: Addr) -> Flow {
    let size = qwords(bytes);
    let destination = buffer.lw(c);
    abi::set_reg(c, V0, size);
    call(c, TO_SPR, 0x0038_f724, &[source, destination, size, flags])?;
    let current = buffer.lw(c);
    abi::set_reg(c, V0, current);
    Ok(())
}

fn a_upload(c: &mut Cpu) {
    let buffer = Addr(abi::r32(c, GP)).off(UPLOAD_GP);
    let [source, bytes, flags] = [0, 1, 2].map(|i| arg64(c, i));
    with_stack(c, 0x10, |c| upload(c, source, bytes as u32, flags, buffer));
}

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::{fakes, fill, fresh, DATA, GAME_GP, SP as STACK};
    use ssx3_ee::s12;
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3};
    use ssx3_ps2::platform::machine_of;
    use std::ptr::addr_of_mut;

    const GATE: u32 = DATA + 0x65_1000;
    const MAGIC: u32 = 0x38f4_1dd8;
    const STOP: u32 = GATE + 4;
    const MODE: u32 = GATE + 8;
    const CALLS: u32 = GATE + 12;
    const DEPTH: u32 = GATE + 16;
    const RING: u32 = GATE + 0x144;
    const RAM: u32 = GATE + 0x680;
    const OUT: u32 = GATE + 0x800;
    const GLOBAL: u32 = GAME_GP + 0x2a94;
    const STREAM: u64 = 0xabcd_9876_0000_0000 | RING as u64;
    const SOURCE: u64 = 0x1fe2_0123_0000_0000 | RAM as u64;

    fn journal(c: &mut Cpu) {
        for (i, reg) in [V0, V1, SP].into_iter().enumerate() {
            let value = abi::gpr128(c, reg);
            c.bus.write128(OUT + i as u32 * 16, value);
        }
        c.bus.write32(OUT + 48, c.pc);
        c.bus.write32(OUT + 52, c.f[0]);
        c.bus.write64(OUT + 56, c.lo[0]);
        c.bus.write64(OUT + 64, c.hi[0]);
        let stop = c.bus.read32(STOP);
        if stop != 0 {
            assert_eq!(c.bus.read32(CALLS), stop);
            assert_eq!(c.pc, 0xdead_0000 + stop * 16);
            assert_eq!(abi::r32(c, SP), STACK - c.bus.read32(DEPTH));
        }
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
            c.bus.write64(at + 8 + i as u32 * 8, c.g[reg][0]);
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
            0x0038_f768 => {
                c.bus.write32(RING + 8, 2);
                c.bus.write32(RING + 12, 1);
                c.bus.write32(RING + 16, 0x37);
            }
            0x0038_f460 | 0x0038_f598 => c.bus.write32(receiver + 4, 7),
            0x0038_f6a8 => c.bus.write32(receiver + 0x24, 0xdead_1234),
            0x0037_1d10 => {
                let destination = 0x7000_0000 | (arg(c, 1) & 0x3ff0);
                c.sw(destination, 0x81ae_0420);
                c.bus.write32(GLOBAL, 0xb001_a440);
            }
            0x0037_1dd8 => {
                let dst = arg(c, 1);
                c.sw(dst, 0x7aa9_0013);
                if mode & 1 != 0 {
                    c.bus.write32(RING + 4, 2);
                    c.bus.write32(RING + 12, 2);
                    c.bus.write32(RING + 0x28, 0x8765_7744);
                }
            }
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
                        return fakes::fall_back(c, fakes::prev_cell($fake), s12::$old);
                    }
                    record_call(c, $target);
                }
                fakes::hook(addr_of_mut!(s12::$slot), $fake, fakes::prev_cell($fake));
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
        hook!(
            fake_wait,
            OVERRIDE_0038F768,
            f_0038f768__generated,
            0x0038_f768
        );
        hook!(
            fake_to,
            OVERRIDE_00371D10,
            f_00371d10__generated,
            0x0037_1d10
        );
        hook!(
            fake_from,
            OVERRIDE_00371DD8,
            f_00371dd8__generated,
            0x0037_1dd8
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

    // Negative sizes use capacity even if the low word is positive. An
    // optional wait changes both that capacity and the chosen buffer.
    #[test]
    fn spr_stream_begin_block_boundary() {
        install();
        fakes::boundary(
            |c| {
                s12::f_0038f460__generated(c);
                journal(c);
            },
            |c| {
                a_begin(c);
                journal(c);
            },
            60,
            &|c, seed| {
                let case = seed % 3;
                setup(
                    c,
                    seed,
                    0x0038_f460,
                    0x40,
                    u32::from(case == 2),
                    seed / 3 % 2,
                );
                c.g[A2][0] = [0, 0x2f, u64::MAX, 0x8000_0000, 0x8000_0000_0000_0010]
                    [(seed / 6 % 5) as usize];
                c.g[A3][0] = if case == 0 { 0xaa02 } else { 0xaa06 };
                c.bus.write32(RING + 4, if seed / 30 == 0 { 3 } else { 0 });
            },
        );
    }

    // Stop at reserve or upload, with either callee leaving v0 untouched.
    #[test]
    fn spr_stream_begin_block_upload_boundary() {
        install();
        fakes::boundary(
            |c| {
                s12::f_0038f4f8__generated(c);
                journal(c);
            },
            |c| {
                a_begin_upload(c);
                journal(c);
            },
            36,
            &|c, seed| {
                setup(c, seed, 0x0038_f4f8, 0x50, seed % 3, seed / 3 % 4);
                c.g[A2][0] = [0x31, u64::MAX, 0x1_8000_0001][(seed / 12 % 3) as usize];
                c.g[A3][0] = 0xace0_0246_0000_0006;
            },
        );
    }

    // Empty blocks can wait and advance. Non-empty blocks re-read the
    // destination after the transfer, even with a zero low word.
    // Run each case from both the first and the second ring slot.
    #[test]
    fn spr_stream_end_block_boundary() {
        install();
        fakes::boundary(
            |c| {
                s12::f_0038f598__generated(c);
                journal(c);
            },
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
                    (0, 6, 2),
                    (0x1_0000_0000, 4, 0),
                    (0x37, 2, 0),
                    (u64::MAX, 7, 1),
                    (0x8000_0001, 4, 0),
                ][(seed % 10) as usize];
                setup(c, seed, 0x0038_f598, 0x40, stop, seed / 10 % 4);
                c.bus.write32(RING + 12, seed / 80);
                c.g[A1][0] = size;
                c.g[A2][0] = 0x12cd_0011_0000_0000 | flags;
                if seed / 40 % 2 != 0 {
                    c.bus.write32(RING + 4, 0);
                }
            },
        );
    }

    // Every low nibble, negative differences, aligned zero and wraparound.
    #[test]
    fn spr_stream_end_block_aligned_boundary() {
        install();
        fakes::boundary(
            |c| {
                s12::f_0038f668__generated(c);
                journal(c);
            },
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

    #[test]
    fn spr_stream_upload_boundary() {
        install();
        fakes::boundary(
            |c| {
                s12::f_0038f708__generated(c);
                journal(c);
            },
            |c| {
                a_upload(c);
                journal(c);
            },
            20,
            &|c, seed| {
                setup(c, seed, 0x0038_f708, 0x10, seed % 2, seed / 2 % 2);
                c.g[A0][0] = SOURCE;
                c.g[A1][0] = [0, 15, 16, 0x8000_0010, u64::MAX][(seed / 4 % 5) as usize];
                c.g[A2][0] = 0xabbc_3210_0000_0006;
                c.bus.write32(GLOBAL, 0x7000_0030);
            },
        );
    }

    // Signed remainder, zero divisor, MIN / -1 and overflow of the index.
    #[test]
    fn spr_stream_next_index_boundary() {
        fakes::boundary_mapped(
            |c| {
                s12::f_0038f6a8__generated(c);
                journal(c);
            },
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

    fn release_dma(c: &mut Cpu) -> bool {
        c.bus.write32(OUT + 0x80, c.pc);
        let hw = &mut machine_of(&mut c.bus.plat).hw;
        hw.ch[8].chcr = 0;
        hw.ch[9].chcr = 0;
        c.next_event = u64::MAX;
        false
    }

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
        // Unaligned tails, wrap at the SPR boundary, overlap in either
        // direction, bit 31 and segment 7 are both scratchpad aliases.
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
        if seed / 32 != 0 {
            machine_of(&mut c.bus.plat).hw.ch[channel].chcr = 0x100;
            c.next_event = 64;
            c.hooks.event = release_dma;
        }
    }

    fn observe_dma(c: &mut Cpu) {
        journal(c);
        // The boundary harness compares RAM, so publish the entire SPR
        // along with both channels' registers and the completion bits.
        for i in 0..0x400 {
            let word = c.bus.read128(0x7000_0000 + i * 16);
            c.bus.write128(OUT + 0x400 + i * 16, word);
        }
        for (i, base) in [0x1000_d000, 0x1000_d400].into_iter().enumerate() {
            for (j, off) in [0, 0x10, 0x20, 0x80].into_iter().enumerate() {
                let value = c.bus.read32(base + off);
                c.bus
                    .write32(OUT + 0x90 + i as u32 * 16 + j as u32 * 4, value);
            }
        }
        let status = c.bus.read32(0x1000_e010);
        c.bus.write32(OUT + 0xb0, status);
    }

    #[test]
    fn dma_to_scratchpad_boundary() {
        fakes::boundary_mapped(
            |c| {
                s12::f_00371d10__generated(c);
                observe_dma(c);
            },
            |c| {
                a_dma_to(c);
                observe_dma(c);
            },
            64,
            &|c, seed| setup_dma(c, seed, 9),
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn dma_from_scratchpad_boundary() {
        fakes::boundary_mapped(
            |c| {
                s12::f_00371dd8__generated(c);
                observe_dma(c);
            },
            |c| {
                a_dma_from(c);
                observe_dma(c);
            },
            64,
            &|c, seed| setup_dma(c, seed, 8),
            fakes::kernel_map,
            &[],
        );
    }

    // Normal-mode SPR DMA completes synchronously. Exercise the post-start
    // busy and stuck cases directly with an outstanding transfer.
    #[test]
    fn dma_wait_completion_and_timeout() {
        for (channel, control, head) in [(8, DOWNLOAD, 0x0037_1e78), (9, UPLOAD, 0x0037_1db0)] {
            let mut c = fresh();
            machine_of(&mut c.bus.plat).hw.ch[channel].chcr = 0x100;
            c.next_event = 40_000;
            c.hooks.event = release_dma;
            let poll = wait_idle(&mut c, control.control, control.after).unwrap();
            assert_eq!(poll, control.control.0);
            assert_eq!(c.bus.read32(OUT + 0x80), head);
            assert_eq!(c.cycles, 40_000);
            machine_of(&mut c.bus.plat).hw.ch[channel].chcr = 0x100;
            c.hooks.fatal = |c, pc, _| c.bus.write32(OUT + 0x84, pc);
            assert!(wait_idle(&mut c, control.control, control.after).is_err());
            assert_eq!(c.bus.read32(OUT + 0x84), head);
            assert_eq!(
                c.cycles,
                40_000 + 0x4000 * (294_912_000u64 * 1001 / 60_000 / 263)
            );
        }
    }
}
