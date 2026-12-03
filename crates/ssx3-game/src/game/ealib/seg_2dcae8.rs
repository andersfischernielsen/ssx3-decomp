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

    thread_local! {
        /// `pc` of the first event a generated body delivers.
        static FIRST_EVENT: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }

    // -------------------------------------------------------------------
    // THREAD_yieldticks

    // -------------------------------------------------------------------
    // libcdvd_ReadRpcEndCallback
}
