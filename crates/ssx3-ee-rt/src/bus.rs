//! The EE physical bus: main RAM, scratchpad, and memory-mapped hardware.
//!
//! Virtual → physical: the game runs with the standard PS2 kernel TLB setup,
//! so `0x0000_0000..0x01FF_FFFF` is RAM, `0x2000_0000`/`0x3000_0000` are the
//! uncached aliases, `0x7000_0000` is the scratchpad, and kseg0/kseg1
//! (`0x8000_0000`/`0xA000_0000`) map RAM and the I/O space directly.
//! I/O goes to the [`Platform`].

use std::borrow::Cow;

use crate::platform::{NullPlatform, Platform};

pub const RAM_SIZE: usize = 32 * 1024 * 1024;
pub const SPR_SIZE: usize = 16 * 1024;
/// VU0 data memory: 4 KiB at `0x1100_4000`, mirrored up to `0x1100_7fff`.
pub const VU0_DATA_SIZE: usize = 4 * 1024;
/// What [`Bus::mark`] marks written.
const PAGE: usize = 4096;

/// RAM pages (4 KiB) written since the last [`take_written`]: every store
/// into RAM marks its page ([`mark_written`]; the bus and the DMA paths do),
/// so the frame snapshots copy only what changed.
static WRITTEN: [std::sync::atomic::AtomicBool; RAM_SIZE / PAGE] =
    [const { std::sync::atomic::AtomicBool::new(false) }; RAM_SIZE / PAGE];

/// Mark the RAM page holding byte offset `o` written.
#[inline(always)]
pub fn mark_written(o: usize) {
    if let Some(p) = WRITTEN.get(o >> 12) {
        p.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// OR the pages written since the last call into `bits` (one bit per page)
/// and clear them.
pub fn take_written(bits: &mut [u64]) {
    for (i, p) in WRITTEN.iter().enumerate() {
        if p.load(std::sync::atomic::Ordering::Relaxed)
            && p.swap(false, std::sync::atomic::Ordering::Relaxed)
        {
            bits[i >> 6] |= 1 << (i & 63);
        }
    }
}

pub struct Bus {
    pub ram: Vec<u8>,
    /// Test builds only (`dirty-pages`): one bit per 4 KiB RAM page written
    /// through the bus, so differential tests compare only touched pages.
    #[cfg(feature = "dirty-pages")]
    pub dirty: Vec<u64>,
    pub spr: Vec<u8>,
    /// VU0 data memory, plain memory like the scratchpad (#411): EE code uploads matrices
    /// and planes there and reads them back; a VU0 microprogram (tests only) gets it lent
    /// ([`crate::vu0::Vu0::vcallms`]).
    pub vu0_data: Vec<u8>,
    /// IOP RAM (2 MiB), visible to the EE at 0x1C00_0000.
    /// The hardware model behind memory-mapped I/O (and VU0, see
    /// [`Cpu::vu0`](crate::Cpu::vu0)).
    pub plat: Box<dyn Platform>,
    /// Accesses to unmodelled addresses, for diagnostics.
    pub unmapped: u64,
    pub last_unmapped: u32,
    /// The bytes live typed objects own ([`crate::guard`], feature `guard`).
    pub guard: crate::guard::Guard,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Ram(usize),
    Spr(usize),
    Vu0(usize),
    Io(u32),
    None,
}

#[inline(always)]
fn target(addr: u32) -> Target {
    if addr < 0x0200_0000 {
        return Target::Ram(addr as usize);
    }
    match addr >> 28 {
        0x2 | 0x3 if addr & 0x0FFF_FFFF < 0x0200_0000 => Target::Ram((addr & 0x01FF_FFFF) as usize),
        0x7 => Target::Spr((addr & 0x3FFF) as usize),
        0x8..=0xB => {
            let p = addr & 0x1FFF_FFFF;
            if p < 0x0200_0000 {
                Target::Ram(p as usize)
            } else {
                io(p)
            }
        }
        0x1 => io(addr),
        _ => Target::None,
    }
}

/// A physical address above RAM: VU0 data memory, else the platform's I/O.
#[inline(always)]
fn io(p: u32) -> Target {
    if p & !0x3fff == 0x1100_4000 {
        Target::Vu0((p & 0xfff) as usize)
    } else {
        Target::Io(p)
    }
}

/// The RAM offset of the `len` bytes at `addr` when a block copy may take them at once: all of
/// them plain RAM, and no feature that looks at each byte.
fn ram_span(addr: u32, len: usize) -> Option<usize> {
    if cfg!(any(feature = "guard", feature = "census")) {
        return None;
    }
    match target(addr) {
        Target::Ram(o) if len > 0 && len <= RAM_SIZE - o => Some(o),
        _ => None,
    }
}

macro_rules! rd {
    ($buf:expr, $o:expr, $t:ty, $n:expr) => {{
        let o = $o;
        <$t>::from_le_bytes($buf[o..o + $n].try_into().unwrap())
    }};
}

impl Bus {
    /// An I/O write with VU0 data memory lent to the platform ([`Platform::lend_vu0_data`]).
    #[inline]
    fn io_write(&mut self, f: impl FnOnce(&mut dyn Platform, &mut [u8], &mut [u8])) {
        self.plat.lend_vu0_data(&mut self.vu0_data);
        f(&mut *self.plat, &mut self.ram, &mut self.spr);
        self.plat.lend_vu0_data(&mut self.vu0_data);
    }
}

impl Default for Bus {
    fn default() -> Self {
        Self::new(Box::new(NullPlatform::default()))
    }
}

impl Bus {
    pub fn new(plat: Box<dyn Platform>) -> Self {
        Self {
            ram: vec![0; RAM_SIZE],
            #[cfg(feature = "dirty-pages")]
            dirty: vec![0; RAM_SIZE / PAGE / 64],
            spr: vec![0; SPR_SIZE],
            vu0_data: vec![0; VU0_DATA_SIZE],
            plat,
            unmapped: 0,
            last_unmapped: 0,
            guard: Default::default(),
        }
    }

    /// Fast instruction fetch (RAM only; anything else returns a `break`).
    #[inline(always)]
    pub fn fetch(&self, addr: u32) -> u32 {
        match target(addr) {
            Target::Ram(o) => {
                let o = o & (RAM_SIZE - 1) & !3;
                rd!(self.ram, o, u32, 4)
            }
            _ => 0x0000_000D,
        }
    }

    fn miss(&mut self, addr: u32) {
        self.unmapped += 1;
        self.last_unmapped = addr;
    }

    pub fn read8(&mut self, addr: u32) -> u8 {
        match target(addr) {
            Target::Ram(o) => {
                crate::census::read(o, 1);
                self.guard.check(o, 1, false);
                self.ram[o]
            }
            Target::Spr(o) => self.spr[o],
            Target::Vu0(o) => self.vu0_data[o],
            Target::Io(p) => (self.plat.read32(p & !3) >> ((p & 3) * 8)) as u8,
            Target::None => {
                self.miss(addr);
                0
            }
        }
    }

    pub fn read16(&mut self, addr: u32) -> u16 {
        match target(addr & !1) {
            Target::Ram(o) => {
                crate::census::read(o, 2);
                self.guard.check(o, 2, false);
                rd!(self.ram, o, u16, 2)
            }
            Target::Spr(o) => rd!(self.spr, o, u16, 2),
            Target::Vu0(o) => rd!(self.vu0_data, o, u16, 2),
            Target::Io(p) => (self.plat.read32(p & !3) >> ((p & 2) * 8)) as u16,
            Target::None => {
                self.miss(addr);
                0
            }
        }
    }

    pub fn read32(&mut self, addr: u32) -> u32 {
        match target(addr & !3) {
            Target::Ram(o) => {
                crate::census::read(o, 4);
                self.guard.check(o, 4, false);
                rd!(self.ram, o, u32, 4)
            }
            Target::Spr(o) => rd!(self.spr, o, u32, 4),
            Target::Vu0(o) => rd!(self.vu0_data, o, u32, 4),
            Target::Io(p) => self.plat.read32(p),
            Target::None => {
                self.miss(addr);
                0
            }
        }
    }

    pub fn read64(&mut self, addr: u32) -> u64 {
        match target(addr & !7) {
            Target::Ram(o) => {
                crate::census::read(o, 8);
                self.guard.check(o, 8, false);
                rd!(self.ram, o, u64, 8)
            }
            Target::Spr(o) => rd!(self.spr, o, u64, 8),
            Target::Vu0(o) => rd!(self.vu0_data, o, u64, 8),
            Target::Io(p) => self.plat.read64(p),
            Target::None => {
                self.miss(addr);
                0
            }
        }
    }

    pub fn read128(&mut self, addr: u32) -> u128 {
        match target(addr & !15) {
            Target::Ram(o) => {
                crate::census::read(o, 16);
                self.guard.check(o, 16, false);
                rd!(self.ram, o, u128, 16)
            }
            Target::Spr(o) => rd!(self.spr, o, u128, 16),
            Target::Vu0(o) => rd!(self.vu0_data, o, u128, 16),
            Target::Io(p) => self.plat.read128(p),
            Target::None => {
                self.miss(addr);
                0
            }
        }
    }

    /// Record a RAM write at offset `o` (the snapshot pages; test builds:
    /// the touched pages too).
    #[inline(always)]
    pub fn mark(&mut self, o: usize) {
        mark_written(o);
        crate::census::write(o, 1);
        #[cfg(feature = "dirty-pages")]
        {
            let page = o >> 12;
            self.dirty[page >> 6] |= 1 << (page & 63);
        }
    }

    pub fn write8(&mut self, addr: u32, v: u8) {
        match target(addr) {
            Target::Ram(o) => {
                self.guard.check(o, 1, true);
                self.mark(o);
                self.ram[o] = v;
            }
            Target::Spr(o) => self.spr[o] = v,
            Target::Vu0(o) => self.vu0_data[o] = v,
            Target::Io(p) => self.io_write(|plat, ram, spr| plat.write8(p, v, ram, spr)),
            Target::None => self.miss(addr),
        }
    }

    pub fn write16(&mut self, addr: u32, v: u16) {
        match target(addr & !1) {
            Target::Ram(o) => {
                self.guard.check(o, 2, true);
                self.mark(o);
                self.ram[o..o + 2].copy_from_slice(&v.to_le_bytes());
            }
            Target::Spr(o) => self.spr[o..o + 2].copy_from_slice(&v.to_le_bytes()),
            Target::Vu0(o) => self.vu0_data[o..o + 2].copy_from_slice(&v.to_le_bytes()),
            Target::Io(p) => self.io_write(|plat, ram, spr| plat.write16(p, v, ram, spr)),
            Target::None => self.miss(addr),
        }
    }

    pub fn write32(&mut self, addr: u32, v: u32) {
        match target(addr & !3) {
            Target::Ram(o) => {
                self.guard.check(o, 4, true);
                self.mark(o);
                self.ram[o..o + 4].copy_from_slice(&v.to_le_bytes());
            }
            Target::Spr(o) => self.spr[o..o + 4].copy_from_slice(&v.to_le_bytes()),
            Target::Vu0(o) => self.vu0_data[o..o + 4].copy_from_slice(&v.to_le_bytes()),
            Target::Io(p) => self.io_write(|plat, ram, spr| plat.write32(p, v, ram, spr)),
            Target::None => self.miss(addr),
        }
    }

    pub fn write64(&mut self, addr: u32, v: u64) {
        match target(addr & !7) {
            Target::Ram(o) => {
                self.guard.check(o, 8, true);
                self.mark(o);
                self.ram[o..o + 8].copy_from_slice(&v.to_le_bytes());
            }
            Target::Spr(o) => self.spr[o..o + 8].copy_from_slice(&v.to_le_bytes()),
            Target::Vu0(o) => self.vu0_data[o..o + 8].copy_from_slice(&v.to_le_bytes()),
            Target::Io(p) => self.io_write(|plat, ram, spr| plat.write64(p, v, ram, spr)),
            Target::None => self.miss(addr),
        }
    }

    pub fn write128(&mut self, addr: u32, v: u128) {
        match target(addr & !15) {
            Target::Ram(o) => {
                self.guard.check(o, 16, true);
                self.mark(o);
                self.ram[o..o + 16].copy_from_slice(&v.to_le_bytes());
            }
            Target::Spr(o) => self.spr[o..o + 16].copy_from_slice(&v.to_le_bytes()),
            Target::Vu0(o) => self.vu0_data[o..o + 16].copy_from_slice(&v.to_le_bytes()),
            Target::Io(p) => self.io_write(|plat, ram, spr| plat.write128(p, v, ram, spr)),
            Target::None => self.miss(addr),
        }
    }

    /// Copy bytes into guest memory (loader / HLE use; no side effects).
    pub fn write_bytes(&mut self, addr: u32, bytes: &[u8]) {
        if let Some(o) = ram_span(addr, bytes.len()) {
            let end = o + bytes.len();
            for page in o / PAGE..end.div_ceil(PAGE) {
                self.mark(page * PAGE);
            }
            self.ram[o..end].copy_from_slice(bytes);
            return;
        }
        for (i, b) in bytes.iter().enumerate() {
            let a = addr.wrapping_add(i as u32);
            match target(a) {
                Target::Ram(o) => {
                    self.guard.bulk(o, 1, true);
                    self.mark(o);
                    self.ram[o] = *b;
                }
                Target::Spr(o) => self.spr[o] = *b,
                Target::Vu0(o) => self.vu0_data[o] = *b,
                _ => {}
            }
        }
    }

    /// Read bytes from guest memory (HLE use; no side effects).
    pub fn read_bytes(&self, addr: u32, len: usize) -> Vec<u8> {
        self.bytes(addr, len).into_owned()
    }

    /// [`Bus::read_bytes`] without the copy where RAM has the bytes in one piece.
    pub(crate) fn bytes(&self, addr: u32, len: usize) -> Cow<'_, [u8]> {
        if let Some(o) = ram_span(addr, len) {
            return Cow::Borrowed(&self.ram[o..o + len]);
        }
        (0..len)
            .map(|i| match target(addr.wrapping_add(i as u32)) {
                Target::Ram(o) => {
                    self.guard.bulk(o, 1, false);
                    self.ram[o]
                }
                Target::Spr(o) => self.spr[o],
                Target::Vu0(o) => self.vu0_data[o],
                _ => 0,
            })
            .collect()
    }

    /// Read a NUL-terminated string from guest memory.
    pub fn read_cstr(&self, addr: u32) -> String {
        let mut out = Vec::new();
        let mut a = addr;
        while out.len() < 4096 {
            let b = match target(a) {
                Target::Ram(o) => self.ram[o],
                Target::Spr(o) => self.spr[o],
                _ => 0,
            };
            if b == 0 {
                break;
            }
            out.push(b);
            a = a.wrapping_add(1);
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    pub fn ram_u32(&self, addr: u32) -> u32 {
        let o = (addr & 0x01FF_FFFC) as usize;
        rd!(self.ram, o, u32, 4)
    }

    pub fn set_ram_u32(&mut self, addr: u32, v: u32) {
        let o = (addr & 0x01FF_FFFC) as usize;
        self.mark(o);
        self.ram[o..o + 4].copy_from_slice(&v.to_le_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAST: u32 = RAM_SIZE as u32 - 2;

    /// Where a block of four bytes starts, and what each of them is: a RAM offset, a scratchpad
    /// offset, or nothing (`None`: reads as 0, a write is lost).
    const BLOCKS: [(u32, [Option<Result<usize, usize>>; 4]); 14] = {
        const fn ram(o: usize) -> [Option<Result<usize, usize>>; 4] {
            [
                Some(Ok(o)),
                Some(Ok(o + 1)),
                Some(Ok(o + 2)),
                Some(Ok(o + 3)),
            ]
        }
        const END: [Option<Result<usize, usize>>; 4] =
            [Some(Ok(RAM_SIZE - 2)), Some(Ok(RAM_SIZE - 1)), None, None];
        [
            (0, ram(0)),
            (0x10_0001, ram(0x10_0001)),
            (0x10_0ffe, ram(0x10_0ffe)),
            // The uncached aliases, kseg0 and kseg1.
            (0x2010_0001, ram(0x10_0001)),
            (0x3010_0001, ram(0x10_0001)),
            (0x8010_0001, ram(0x10_0001)),
            (0xa010_0001, ram(0x10_0001)),
            // Up to the last byte of RAM, and over it: unmapped, or registers behind kseg0.
            (LAST - 2, ram(RAM_SIZE - 4)),
            (
                LAST - 1,
                [
                    Some(Ok(RAM_SIZE - 3)),
                    Some(Ok(RAM_SIZE - 2)),
                    Some(Ok(RAM_SIZE - 1)),
                    None,
                ],
            ),
            (LAST, END),
            (0x8000_0000 + LAST, END),
            // The scratchpad wraps in itself, and the address space from nothing into RAM.
            (
                0x7000_3ffe,
                [
                    Some(Err(0x3ffe)),
                    Some(Err(0x3fff)),
                    Some(Err(0)),
                    Some(Err(1)),
                ],
            ),
            (0xffff_fffe, [None, None, Some(Ok(0)), Some(Ok(1))]),
            // Registers: no access reaches them.
            (0x1000_0000, [None; 4]),
        ]
    };

    #[test]
    fn blocks_are_read_byte_for_byte() {
        let mut bus = Bus::default();
        for (at, bytes) in BLOCKS {
            for (i, byte) in bytes.into_iter().enumerate() {
                match byte {
                    Some(Ok(o)) => bus.ram[o] = 0x11 + i as u8,
                    Some(Err(o)) => bus.spr[o] = 0x11 + i as u8,
                    None => (),
                }
            }
            let want = [0, 1, 2, 3].map(|i| bytes[i].map_or(0, |_| 0x11 + i as u8));
            assert_eq!(bus.read_bytes(at, 4), want, "{at:#x}");
            assert_eq!(bus.read_bytes(at, 0), [], "{at:#x}");
        }
        assert_eq!(bus.unmapped, 0, "no side effects");
    }

    /// Not a whole number of words, across a page, with other bytes on both sides.
    #[test]
    fn odd_blocks_are_copied_whole() {
        let mut bus = Bus::default();
        bus.ram.fill(0xee);
        bus.write_bytes(0x10_0ffe, &[1, 2, 3, 4, 5]);
        assert_eq!(bus.ram[0x10_0ffd..0x10_1004], [0xee, 1, 2, 3, 4, 5, 0xee]);
        assert_eq!(bus.read_bytes(0x10_0ffe, 5), [1, 2, 3, 4, 5]);
    }

    /// The guard and the census see every byte of a block.
    #[test]
    fn builds_that_look_at_each_byte_copy_bytes() {
        let each = cfg!(any(feature = "guard", feature = "census"));
        assert_eq!(ram_span(0x10_0001, 4).is_none(), each);
    }

    #[test]
    fn blocks_are_written_byte_for_byte() {
        for (at, bytes) in BLOCKS {
            let mut bus = Bus::default();
            bus.ram.fill(0xee);
            bus.spr.fill(0xee);
            bus.write_bytes(at, &[1, 2, 3, 4]);
            bus.write_bytes(at, &[]);
            for (i, byte) in bytes.into_iter().enumerate() {
                match byte {
                    Some(Ok(o)) => assert_eq!(bus.ram[o], 1 + i as u8, "{at:#x} + {i}"),
                    Some(Err(o)) => assert_eq!(bus.spr[o], 1 + i as u8, "{at:#x} + {i}"),
                    None => (),
                }
            }
            let written = bytes.iter().flatten().count();
            let changed = bus.ram.iter().chain(&bus.spr).filter(|&&b| b != 0xee);
            assert_eq!(changed.count(), written, "{at:#x}: nothing else");
            assert_eq!(bus.unmapped, 0, "no side effects");
        }
    }

    /// The frame snapshots copy only the pages marked written.
    #[test]
    fn a_block_marks_every_page_it_touches() {
        // Pages no other test of this crate writes.
        let first = 0x1f0;
        let page = |n: usize| (first + n) * PAGE;
        let mut bus = Bus::default();
        let mut marked = |at: usize, len: usize| -> Vec<usize> {
            take_written(&mut [0; RAM_SIZE / PAGE / 64]);
            bus.write_bytes(at as u32, &vec![1; len]);
            let mut bits = [0u64; RAM_SIZE / PAGE / 64];
            take_written(&mut bits);
            let pages = |bits: &[u64]| -> Vec<usize> {
                let set = |n: &usize| bits[(first + n) >> 6] >> ((first + n) & 63) & 1 != 0;
                (0..6).filter(set).collect()
            };
            #[cfg(feature = "dirty-pages")]
            {
                assert_eq!(pages(&bus.dirty), pages(&bits));
                bus.dirty.fill(0);
            }
            pages(&bits)
        };
        assert_eq!(marked(page(1) + 5, 1), [1]);
        assert_eq!(marked(page(2) - 1, 2), [1, 2]);
        assert_eq!(marked(page(1) + 5, 2 * PAGE), [1, 2, 3]);
        assert_eq!(marked(page(1), 2 * PAGE), [1, 2], "ends with a page");
        assert_eq!(marked(page(1) + 5, 0), []);
    }
}
