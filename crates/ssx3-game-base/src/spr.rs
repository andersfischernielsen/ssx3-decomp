//! Scratchpad transfers as plain copies (#411): what a normal-mode DMA on channel 8 (from the
//! scratchpad) or 9 (to it) does, done at once by the caller instead of by the DMA controller.
//!
//! The addressing is the controller's: a memory address with bit 31 set, or in the scratchpad's
//! own segment (`0x7xxx_xxxx`), is the scratchpad, any other is main RAM (its physical quadword,
//! `& 0x01ff_fff0`); a scratchpad address wraps at
//! 16 KiB per quadword. Overlapping copies within the scratchpad follow each channel (below). Nothing is left in the channel registers: a transfer is complete when
//! the call returns, so there is nothing to wait for.

use ssx3_ee_rt::Cpu;

const SPR_BASE: u32 = 0x7000_0000;
const SPR_MASK: u32 = 0x3ff0;
const RAM_MASK: u32 = 0x01ff_fff0;
const QWORD: u32 = 16;

/// The bus address of a DMA memory address (`MADR`).
fn memory(madr: u32) -> u32 {
    if madr & 0x8000_0000 != 0 || madr >> 28 == 7 {
        scratch(madr)
    } else {
        madr & RAM_MASK
    }
}

/// The bus address of a scratchpad offset (`SADR`), wrapped.
fn scratch(sadr: u32) -> u32 {
    SPR_BASE | (sadr & SPR_MASK)
}

/// Channel 9: `qwords` quadwords from `madr` into the scratchpad at `sadr`.
pub fn to_scratchpad(c: &mut Cpu, madr: u32, sadr: u32, qwords: u32) {
    copy(
        c,
        qwords,
        |i| memory(madr.wrapping_add(i * QWORD)),
        |i| scratch(sadr.wrapping_add(i * QWORD)),
    );
}

/// Channel 8: `qwords` quadwords from the scratchpad at `sadr` to `madr`.
///
/// One quadword at a time: an overlapping copy within the scratchpad (a memory address with bit
/// 31) repeats what it has already written, as channel 8 does.
pub fn from_scratchpad(c: &mut Cpu, sadr: u32, madr: u32, qwords: u32) {
    for i in 0..qwords {
        let v = c.bus.read128(scratch(sadr.wrapping_add(i * QWORD)));
        c.bus.write128(memory(madr.wrapping_add(i * QWORD)), v);
    }
}

/// Channel 9 reads the whole source before it writes: an overlapping copy within the
/// scratchpad moves the original quadwords.
fn copy(c: &mut Cpu, qwords: u32, from: impl Fn(u32) -> u32, to: impl Fn(u32) -> u32) {
    let data: Vec<u128> = (0..qwords).map(|i| c.bus.read128(from(i))).collect();
    for (i, v) in (0..qwords).zip(data) {
        c.bus.write128(to(i), v);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fill(c: &mut Cpu, at: u32, n: u32, seed: u32) {
        for i in 0..n {
            let v = u128::from(seed.wrapping_mul(0x9e37_79b9) ^ i) * 0x0001_0000_0001_0001;
            c.bus.write128(at + i * QWORD, v);
        }
    }

    #[test]
    fn to_and_from_the_scratchpad_wrap_like_the_controller() {
        let mut c = Cpu::detached();
        fill(&mut c, 0x0010_0000, 8, 1);
        to_scratchpad(&mut c, 0x2010_0000, 0x3fe0, 4);
        assert_eq!(c.bus.read128(0x7000_3fe0), c.bus.read128(0x0010_0000));
        assert_eq!(c.bus.read128(0x7000_3ff0), c.bus.read128(0x0010_0010));
        assert_eq!(c.bus.read128(0x7000_0000), c.bus.read128(0x0010_0020));
        assert_eq!(c.bus.read128(0x7000_0010), c.bus.read128(0x0010_0030));
        from_scratchpad(&mut c, 0x3ff0, 0x0020_0008, 2);
        assert_eq!(c.bus.read128(0x0020_0000), c.bus.read128(0x7000_3ff0));
        assert_eq!(c.bus.read128(0x0020_0010), c.bus.read128(0x7000_0000));
    }

    #[test]
    fn bit_31_addresses_the_scratchpad() {
        let mut c = Cpu::detached();
        fill(&mut c, 0x7000_0100, 2, 7);
        to_scratchpad(&mut c, 0x8000_0100, 0x200, 2);
        assert_eq!(c.bus.read128(0x7000_0200), c.bus.read128(0x7000_0100));
        assert_eq!(c.bus.read128(0x7000_0210), c.bus.read128(0x7000_0110));
    }
}
