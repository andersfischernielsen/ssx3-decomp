//! `src/ealib/seg_2dcae8.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::Callee;
use ssx3_ee as ee;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;
#[cfg(test)]
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
#[cfg(test)]
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// Callees of the EA file, stream, timer and thread ports below (those
/// defined in other units are re-exported from there).
pub(crate) mod callee {}

/// EE kernel calls of the thread and timer ports (libkernel's syscall
/// stubs, called through the function table).
pub(crate) mod kernel {}

// ---------------------------------------------------------------------------
// EA timer.

pub(crate) mod big_find_entry_callee {}

// ---------------------------------------------------------------------------
// EAFile_FreeRequest (0x3de7b0)

// ---------------------------------------------------------------------------
// 0x00416404 strchr

// ---------------------------------------------------------------------------
// StreamFile_OnClose (0x3e0118)

pub(crate) const EAFS_MUTEX_LOCK: Callee = Callee {
    addr: 0x003e_5700,
    f: ee::s14::f_003e5700,
};

pub(crate) const EAFS_MUTEX_UNLOCK: Callee = Callee {
    addr: 0x003e_5760,
    f: ee::s14::f_003e5760,
};

// ---------------------------------------------------------------------------
// StreamFile_IssueRead
// ---------------------------------------------------------------------------

pub(crate) const SFIR_MEM_COPY: Callee = Callee {
    addr: 0x003e_6574,
    f: ee::s14::f_003e6574,
};

// ---------------------------------------------------------------------------
// EAThread_Yield (0x3e5398)

pub(crate) mod oc445_callee {}

// ---------------------------------------------------------------------------
// EATimer_Init / EATimer_AddCallback.

// ---------------------------------------------------------------------------
// EA stream file, timer and thread ports.

/// Native resume of `thread_yieldticks` (converted from the `entries` body): any entry
/// other than 0x003e52b0, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
// @@FN@@

// @@FN@@
#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::events::driven;
    use crate::difftest::Rng;
    use crate::difftest::DATA;

    // ------------------------------------------------------- StreamFile_OnClose

    pub(crate) use crate::game::sound::soundsys::tests::OC371_SEQ;

    /// Script a sequence of `v0` for calls to `target` (the last value
    /// repeats; at most 8; two sequences).
    pub(crate) fn oc371_sequence(c: &mut Cpu, target: u32, values: &[u32]) {
        let mut seq = OC371_SEQ;
        if c.bus.read32(seq) != 0 && c.bus.read32(seq) != target {
            seq += 0x40;
        }
        c.bus.write32(seq, target);
        c.bus.write32(seq + 4, 0);
        c.bus.write32(seq + 8, values.len().min(8) as u32);
        for (i, v) in values.iter().take(8).enumerate() {
            c.bus.write32(seq + 0x10 + 4 * i as u32, *v);
        }
    }

    use crate::difftest::fakes;

    pub(crate) use crate::game::ui::uitext::tests::OC445_CTRL;
    pub(crate) use crate::game::ui::uitext::tests::OC445_MAGIC;
    pub(crate) use crate::game::ui::uitext::tests::OC445_NEW_COUNT;
    pub(crate) use crate::game::ui::uitext::tests::OC445_RESULT_NEXT;
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    /// What `UIList_GetAt` returns.
    pub(crate) const OC445_GET_AT: u32 = OC445_CTRL + 0xc;

    /// `UIScreen_CreateObject` results (16 words).
    pub(crate) const OC445_RESULTS: u32 = OC445_CTRL + 0x10;

    /// Where the fake `operator new` puts its blocks (0x1000 apart).
    pub(crate) const OC445_NEW_AREA: u32 = DATA + 0x8_0000;

    pub(crate) const OC445_K_PLAIN: u32 = 0;

    pub(crate) const OC445_K_NEW: u32 = 1;

    pub(crate) const OC445_K_RESULT: u32 = 2;

    pub(crate) const OC445_K_GET_AT: u32 = 3;

    /// The logging fake, then a result by kind.
    pub(crate) fn oc445_fake(c: &mut Cpu, addr: u32, kind: u32) {
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, addr, ra);
        if c.pc != ra {
            return;
        }
        match kind {
            OC445_K_NEW => {
                let n = c.bus.read32(OC445_NEW_COUNT);
                c.bus.write32(OC445_NEW_COUNT, n + 1);
                c.g[V0][0] = sx(OC445_NEW_AREA + 0x1000 * (n & 7));
            }
            OC445_K_RESULT => {
                let i = c.bus.read32(OC445_RESULT_NEXT);
                c.bus.write32(OC445_RESULT_NEXT, i + 1);
                let r = c.bus.read32(OC445_RESULTS + 4 * (i & 0xf));
                c.g[V0][0] = sx(r);
            }
            OC445_K_GET_AT => {
                let r = c.bus.read32(OC445_GET_AT);
                c.g[V0][0] = sx(r);
            }
            _ => {}
        }
    }

    macro_rules! oc445_fakes {
        ($($name:ident $prev:ident $addr:literal $shard:ident $slot:ident $gen:ident $kind:expr;)*) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(OC445_CTRL) != OC445_MAGIC {
                        return fakes::fall_back(c, &$prev, ee::$shard::$gen);
                    }
                    oc445_fake(c, $addr, $kind)
                }
            )*
            pub(crate) fn oc445_install_fakes() {
                $(
                    fakes::hook(addr_of_mut!(ee::$shard::$slot), $name, &$prev);
                )*
            }
        };
    }

    oc445_fakes! {
        oc445_f_sprintf OC445_P_SPRINTF 0x0041_7828 s15 OVERRIDE_00417828 f_00417828__generated OC445_K_PLAIN;
        oc445_f_new OC445_P_NEW 0x0031_7e30 s10 OVERRIDE_00317E30 f_00317e30__generated OC445_K_NEW;
        oc445_f_memset OC445_P_MEMSET 0x0041_6210 s15 OVERRIDE_00416210 f_00416210__generated OC445_K_PLAIN;
        oc445_f_free OC445_P_FREE 0x0025_23a8 s06 OVERRIDE_002523A8 f_002523a8__generated OC445_K_PLAIN;
        oc445_f_fill OC445_P_FILL 0x003e_6448 s14 OVERRIDE_003E6448 f_003e6448__generated OC445_K_PLAIN;
        oc445_f_free_strings OC445_P_FREE_STRINGS 0x003a_0b38 s13 OVERRIDE_003A0B38 f_003a0b38__generated OC445_K_PLAIN;
        oc445_f_create_object OC445_P_CREATE_OBJECT 0x0039_d078 s13 OVERRIDE_0039D078 f_0039d078__generated OC445_K_RESULT;
        oc445_f_push_back OC445_P_PUSH_BACK 0x0039_7910 s13 OVERRIDE_00397910 f_00397910__generated OC445_K_PLAIN;
        oc445_f_get_at OC445_P_GET_AT 0x0039_7870 s13 OVERRIDE_00397870 f_00397870__generated OC445_K_GET_AT;
    }

    use crate::difftest::events::check_events;
    use crate::difftest::events::schedule;

    thread_local! {
        /// `pc` of the first event a generated body delivers.
        static FIRST_EVENT: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }

    pub(crate) use crate::game::lib::eafile::tests::oc697_slot;
    pub(crate) use crate::game::lib::eafile::tests::OC697_CTRL;
    pub(crate) use crate::game::lib::eafile::tests::OC697_MAGIC;
    pub(crate) use crate::game::lib::eafile::tests::OC697_SCRIPT;
    pub(crate) use crate::game::lib::eafile::tests::OC697_SECTORS;
    pub(crate) use crate::game::lib::eafile::tests::OC697_SECT_NEXT;
    pub(crate) use crate::game::lib::eafile::tests::OC697_SECT_ON;

    pub(crate) use crate::game::lib::eafile::tests::oc697_open;
    pub(crate) use crate::game::lib::eafile::tests::oc697_reset_scripts;

    pub(crate) use crate::game::lib::eafile::ea_file_cd_reset;
    pub(crate) use crate::game::lib::eafile::ea_file_cd_scan_dir;
    pub(crate) use crate::game::lib::eafile::tests::oc697_scan_setup;

    /// The logging fake (every register to the call log, maybe an unwind),
    /// then the scripted result and the sector copy.
    pub(crate) fn oc697_fake_call(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let dest = c.g[A2][0] as u32;
        fakes::fake(c, addr, ra);
        if c.pc != ra {
            return;
        }
        let base = OC697_SCRIPT + oc697_slot(addr) * 0x40;
        let n = c.bus.read32(base);
        if n != 0 {
            let i = c.bus.read32(base + 4);
            c.bus.write32(base + 4, i.wrapping_add(1));
            let v = c.bus.read32(base + 8 + 4 * (i % n));
            c.g[V0][0] = sx(v);
        }
        if addr == 0x0040_1df8 && c.bus.read32(OC697_SECT_ON) != 0 {
            let i = c.bus.read32(OC697_SECT_NEXT);
            c.bus.write32(OC697_SECT_NEXT, i.wrapping_add(1));
            let src = OC697_SECTORS + if i == 0 { 0 } else { 0x800 };
            for w in 0..0x200 {
                let v = c.bus.read32(src + 4 * w);
                c.bus.write32(dest + 4 * w, v);
            }
        }
    }

    macro_rules! oc697_fakes {
        ($($fake:ident, $prev:ident, $addr:literal, $slot:path, $gen:path;)*) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC697_CTRL) != OC697_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc697_fake_call(c, $addr)
                }
            )*
            pub(crate) fn oc697_hook_all() {
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc697_fakes! {
        oc697_fake_cd_init, OC697_PREV_CD_INIT, 0x0040_1718,
            ee::s15::OVERRIDE_00401718, ee::s15::f_00401718__generated;
        oc697_fake_cd_mmode, OC697_PREV_CD_MMODE, 0x0040_2450,
            ee::s15::OVERRIDE_00402450, ee::s15::f_00402450__generated;
        oc697_fake_cd_disk_ready, OC697_PREV_CD_DISK_READY, 0x0040_1bf0,
            ee::s15::OVERRIDE_00401BF0, ee::s15::f_00401bf0__generated;
        oc697_fake_cd_read, OC697_PREV_CD_READ, 0x0040_1df8,
            ee::s15::OVERRIDE_00401DF8, ee::s15::f_00401df8__generated;
        oc697_fake_cd_sync, OC697_PREV_CD_SYNC, 0x0040_13e8,
            ee::s15::OVERRIDE_004013E8, ee::s15::f_004013e8__generated;
        oc697_fake_cd_get_error, OC697_PREV_CD_GET_ERROR, 0x0040_2300,
            ee::s15::OVERRIDE_00402300, ee::s15::f_00402300__generated;
        oc697_fake_wait_sema, OC697_PREV_WAIT_SEMA, 0x0042_3de0,
            ee::s15::OVERRIDE_00423DE0, ee::s15::f_00423de0__generated;
        oc697_fake_delay_ticks, OC697_PREV_DELAY_TICKS, 0x003e_35b0,
            ee::s14::OVERRIDE_003E35B0, ee::s14::f_003e35b0__generated;
        oc697_fake_complete_request, OC697_PREV_COMPLETE_REQUEST, 0x003d_e420,
            ee::s14::OVERRIDE_003DE420, ee::s14::f_003de420__generated;
    }

    driven!(oc697_reset_gen, ee::s14::f_003e3618__generated);

    driven!(oc697_reset_hand, ea_file_cd_reset);

    /// `EAFile_CdReset` on a running thread with events due in the poll
    /// loops (read retry, busy sync, error retry).
    #[test]
    fn ea_file_cd_reset_events() {
        check_events(oc697_reset_gen, oc697_reset_hand, 96, &|c, seed| {
            let mut r = Rng(0x003e_3618 ^ (seed as u64).wrapping_mul(0x9e37_79b9));
            oc697_open(c, u32::MAX);
            oc697_reset_scripts(c, 1 + seed / 3 % 2, 2 + seed / 6 % 11);
            c.bus.write32(0x0045_0c60, r.next_u32());
            schedule(c, &mut r, seed, 0x003e_3618)
        });
    }

    driven!(oc697_scan_gen, ee::s14::f_003e3758__generated);

    driven!(oc697_scan_hand, ea_file_cd_scan_dir);

    /// `EAFile_CdScanDir` on a running thread with events due at its back
    /// edges (the record walk, the next sector).
    #[test]
    fn ea_file_cd_scan_dir_events() {
        check_events(oc697_scan_gen, oc697_scan_hand, 60, &|c, seed| {
            let mut r = Rng(0x003e_3758 ^ (seed as u64).wrapping_mul(0x9e37_79b9));
            oc697_open(c, u32::MAX);
            oc697_scan_setup(c, seed, &mut r);
            schedule(c, &mut r, seed, 0x003e_3758)
        });
    }

    // -------------------------------------------------------------------
    // THREAD_yieldticks

    // -------------------------------------------------------------------
    // libcdvd_ReadRpcEndCallback
}
