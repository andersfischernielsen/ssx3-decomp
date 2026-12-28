//! The front end's bolt-file cache (`docs/plans/typed-state.md`, `target/gate/native/lo/sm/plan.md`):
//! `cFEBoltFileManager`, embedded in `cRealFE` at `+0x1a70`. Ten banks of 256 slots of 0x120 bytes,
//! then the totals.
//!
//! - [`BoltSlot`] (`tBoltFile`, 0x120, **partial**): the words around the file name. The name
//!   (`+0x4..+0x104`) is not owned by any object: `strcpy`/`strcmp`/`strcasecmp` and the async
//!   loader use it by pointer, so it stays guest bytes and a store of a slot never touches it.
//! - [`BoltTotals`] (0x30, every byte a field): the bytes held, the load-thread count and the
//!   per-bank stamp counters, at `manager + 0xb4000`.
//!
//! Every helper is keyed by an address and never adopts: the typed object when one lives there,
//! else a view over the guest bytes. [`adopt_bolt_manager`] is for the creator (`BoltFile_CacheInit`).

use std::ops::Range;

use ssx3_ee_rt::Cpu;

/// Banks in the cache.
pub const BANKS: u32 = 10;
/// Slots in a bank.
pub const SLOTS: u32 = 256;
/// One slot (`tBoltFile`).
pub const SLOT_SIZE: u32 = 0x120;
/// One bank.
pub const BANK_SIZE: u32 = SLOTS * SLOT_SIZE;
/// The totals' offset in the manager.
pub const TOTALS: u32 = BANKS * BANK_SIZE;
/// The totals' size.
pub const TOTALS_SIZE: u32 = 0x30;
/// The manager's size (the slots and the totals).
pub const MANAGER_SIZE: u32 = TOTALS + TOTALS_SIZE;
/// The file name inside a slot (not owned by [`BoltSlot`]).
pub const NAME: u32 = 0x4;
/// The file name's length.
pub const NAME_LEN: u32 = 0x100;

ssx3_ee_rt::guest_struct! {
    /// `tBoltFile`, without its file name.
    pub struct BoltSlot: 0x120 {
        0x000 =>
            /// `flags`: 0 idle, 1 done, 2 loading, 3 queued.
            pub flags: i32,
        0x104 =>
            /// `dataPtr`.
            pub data: u32,
        0x108 =>
            /// `asyncFileHandle`.
            pub async_handle: i32,
        0x10c =>
            /// `async`.
            pub is_async: i32,
        0x110 =>
            /// `fileType`: -1 after init; 8 model part, 9 picture, 10 reward texture, 11 part
            /// texture.
            pub file_type: i32,
        0x114 =>
            /// `refCount`.
            pub ref_count: i32,
        0x118 =>
            /// `fileSize`.
            pub file_size: i32,
        0x11c =>
            /// `stamp`: compared unsigned.
            pub stamp: u32,
    }
    partial: true
}

ssx3_ee_rt::guest_struct! {
    /// The cache's totals, at `manager + 0xb4000`.
    pub struct BoltTotals: 0x30 {
        0x00 =>
            /// `mMemUsed`: signed.
            pub mem_used: i32,
        0x04 =>
            /// `mNumLoadThreads`: tested signed (`<= 0`).
            pub num_load_threads: i32,
        0x08 =>
            /// `mNextStamp[10]`: one counter per bank.
            pub next_stamp: [u32; 10],
    }
}

/// The address of slot `index` of bank `bank` of the manager at `mgr` (32-bit products and sums,
/// as the old accessor computed them).
pub fn slot_addr(mgr: u32, bank: u32, index: u32) -> u32 {
    mgr.wrapping_add(bank.wrapping_mul(BANK_SIZE))
        .wrapping_add(index.wrapping_mul(SLOT_SIZE))
}

/// The address of the totals of the manager at `mgr`.
pub fn totals_addr(mgr: u32) -> u32 {
    mgr.wrapping_add(TOTALS)
}

/// Adopt the banks `banks` (a sub-range of `0..BANKS`; the slots of each) of the manager at
/// `mgr`, and its totals. Fixtures adopt only the banks a test uses.
pub fn adopt_bolt_banks(c: &mut Cpu, mgr: u32, banks: Range<u32>) {
    for bank in banks {
        for index in 0..SLOTS {
            c.object::<BoltSlot>(slot_addr(mgr, bank, index));
        }
    }
    c.object::<BoltTotals>(totals_addr(mgr));
}

/// Write back and drop the objects of [`adopt_bolt_banks`].
pub fn release_bolt_banks(c: &mut Cpu, mgr: u32, banks: Range<u32>) {
    for bank in banks {
        for index in 0..SLOTS {
            c.release_object(slot_addr(mgr, bank, index));
        }
    }
    c.release_object(totals_addr(mgr));
}

/// Adopt the manager at `mgr`: its 2560 slots and its totals (at `BoltFile_CacheInit`).
pub fn adopt_bolt_manager(c: &mut Cpu, mgr: u32) {
    adopt_bolt_banks(c, mgr, 0..BANKS);
}

/// Write back and drop every object of the manager at `mgr` (for old bodies that read the block
/// as guest bytes).
pub fn release_bolt_manager(c: &mut Cpu, mgr: u32) {
    release_bolt_banks(c, mgr, 0..BANKS);
}

/// Read the slot at `slot` (typed when live, else the guest words).
pub fn read_bolt_slot<R>(c: &mut Cpu, slot: u32, f: impl FnOnce(&BoltSlot) -> R) -> R {
    c.read_object(slot, f)
}

/// Change the slot at `slot` (typed when live, else the guest words, written back at once). Only
/// the named fields are written: the file name is never touched.
pub fn with_bolt_slot<R>(c: &mut Cpu, slot: u32, f: impl FnOnce(&mut BoltSlot) -> R) -> R {
    c.with_view(slot, f)
}

/// Read the totals at `totals` (that is [`totals_addr`] of the manager).
pub fn read_bolt_totals<R>(c: &mut Cpu, totals: u32, f: impl FnOnce(&BoltTotals) -> R) -> R {
    c.read_object(totals, f)
}

/// Change the totals at `totals` (that is [`totals_addr`] of the manager).
pub fn with_bolt_totals<R>(c: &mut Cpu, totals: u32, f: impl FnOnce(&mut BoltTotals) -> R) -> R {
    c.with_view(totals, f)
}

#[cfg(test)]
mod tests {
    use super::*;
    const M: u32 = 0x0100_0000;

    fn pattern(n: u32, seed: u32) -> Vec<u8> {
        (0..n).map(|i| (i * 7 + seed) as u8).collect()
    }

    #[test]
    fn check_layout() {
        BoltSlot::check_layout();
        BoltTotals::check_layout();
        assert_eq!(BoltSlot::SIZE, SLOT_SIZE);
        assert_eq!(BoltTotals::SIZE, TOTALS_SIZE);
        assert_eq!(BANK_SIZE, 0x12000);
        assert_eq!(TOTALS, 0xb4000);
        assert_eq!(MANAGER_SIZE, 0xb4030);
        let named: usize = BoltTotals::FIELDS.iter().map(|f| f.2).sum();
        assert_eq!(named, TOTALS_SIZE as usize, "every byte is a field");
        // The slot's fields stop short of the name.
        for f in BoltSlot::FIELDS {
            assert!(f.1 + f.2 <= NAME as usize || f.1 >= (NAME + NAME_LEN) as usize);
        }
        assert_eq!(NAME + NAME_LEN, 0x104);
        assert_eq!(slot_addr(M, 0, 0), M);
        assert_eq!(slot_addr(M, 3, 5), M + 3 * 0x12000 + 5 * 0x120);
        assert_eq!(slot_addr(M, 9, 255) + SLOT_SIZE, totals_addr(M));
        assert_eq!(slot_addr(0xffff_ff00, 1, 0), 0x0001_1f00);
    }

    #[test]
    fn totals_round_trip() {
        let mut c = Cpu::detached();
        let at = totals_addr(M);
        let bytes = pattern(TOTALS_SIZE, 5);
        c.bus.write_bytes(at, &bytes);
        c.object::<BoltTotals>(at);
        c.flush_objects();
        assert_eq!(c.bus.read_bytes(at, 0x30), bytes);
        let t = c.object::<BoltTotals>(at);
        t.mem_used = -7;
        t.num_load_threads = 3;
        t.next_stamp[9] = 0x8000_0001;
        c.flush_objects();
        assert_eq!(c.bus.read32(at) as i32, -7);
        assert_eq!(c.bus.read32(at + 4), 3);
        assert_eq!(c.bus.read32(at + 0x2c), 0x8000_0001);
        assert_eq!(
            c.bus.read_bytes(at + 8, 0x24),
            bytes[8..0x2c].to_vec(),
            "the other stamps are untouched"
        );
        c.release_object(at);
        assert_eq!(c.bus.read_bytes(at, 0x30).len(), 0x30);
    }

    #[test]
    fn slot_round_trip() {
        let mut c = Cpu::detached();
        let at = slot_addr(M, 2, 17);
        let bytes = pattern(SLOT_SIZE, 11);
        c.bus.write_bytes(at, &bytes);
        let first = read_bolt_slot(&mut c, at, |s| (s.flags, s.stamp));
        c.object::<BoltSlot>(at);
        assert_eq!(read_bolt_slot(&mut c, at, |s| (s.flags, s.stamp)), first);
        c.flush_objects();
        assert_eq!(c.bus.read_bytes(at, SLOT_SIZE as usize), bytes);
    }

    /// A partial `BoltSlot` writes its named words and leaves the name alone, typed or view.
    #[test]
    fn partial_bolt_slot_leaves_the_name_alone() {
        for adopt in [false, true] {
            let mut c = Cpu::detached();
            let at = slot_addr(M, 9, 255);
            let bytes = pattern(SLOT_SIZE, 3);
            c.bus.write_bytes(at, &bytes);
            let mut expect = bytes.clone();
            if adopt {
                c.object::<BoltSlot>(at);
            }
            with_bolt_slot(&mut c, at, |s| {
                s.flags = 3;
                s.data = 0x1234;
                s.async_handle = -1;
                s.is_async = 1;
                s.file_type = 11;
                s.ref_count = 2;
                s.file_size = 0x4000;
                s.stamp = 0xffff_fff0;
            });
            // The file name changes behind the object's back (strcpy by pointer).
            c.bus.write_bytes(at + NAME, &[0x41; 8]);
            expect[NAME as usize..NAME as usize + 8].copy_from_slice(&[0x41; 8]);
            for (off, v) in [
                (0x000, 3u32),
                (0x104, 0x1234),
                (0x108, -1i32 as u32),
                (0x10c, 1),
                (0x110, 11),
                (0x114, 2),
                (0x118, 0x4000),
                (0x11c, 0xffff_fff0),
            ] {
                expect[off..off + 4].copy_from_slice(&v.to_le_bytes());
            }
            c.flush_objects();
            assert_eq!(
                c.bus.read_bytes(at, SLOT_SIZE as usize),
                expect,
                "adopt {adopt}"
            );
            assert_eq!(read_bolt_slot(&mut c, at, |s| s.stamp), 0xffff_fff0);
            assert_eq!(read_bolt_slot(&mut c, at, |s| s.async_handle), -1);
        }
    }

    #[test]
    fn manager_adopts_and_releases_its_banks() {
        let mut c = Cpu::detached();
        let bytes = pattern(0x300, 9);
        c.bus.write_bytes(slot_addr(M, 1, 0), &bytes);
        adopt_bolt_banks(&mut c, M, 1..2);
        assert!(c.live_object::<BoltSlot>(slot_addr(M, 1, 255)).is_some());
        assert!(c.live_object::<BoltSlot>(slot_addr(M, 0, 0)).is_none());
        assert!(c.live_object::<BoltSlot>(slot_addr(M, 2, 0)).is_none());
        assert!(c.live_object::<BoltTotals>(totals_addr(M)).is_some());
        with_bolt_slot(&mut c, slot_addr(M, 1, 1), |s| s.ref_count = 9);
        release_bolt_banks(&mut c, M, 1..2);
        assert!(c.live_object::<BoltSlot>(slot_addr(M, 1, 0)).is_none());
        assert_eq!(c.bus.read32(slot_addr(M, 1, 1) + 0x114), 9);
    }
}
