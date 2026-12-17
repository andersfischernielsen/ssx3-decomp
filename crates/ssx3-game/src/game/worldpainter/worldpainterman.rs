//! `src/worldpainter/worldpainterman.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

#[cfg(test)]
use ssx3_ee as ee;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;

use ssx3_ee_rt::funcs::GuestFn;
#[cfg(test)]
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// World painter files.

pub(crate) mod rctx {}

// ---------------------------------------------------------------------------
// cWorldPainterMan_DebugDrawCurrent (0x2bb6e0)

// ---------------------------------------------------------------------------
// cWorldPainterMan_DebugDraw (0x2bb6b8)

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::Rng;
    use crate::difftest::DATA;

    use crate::difftest::fakes::machine;

    // ------------------------------------------------ cWorldPainterMan_DebugDraw

    /// Control word of this module's gated fakes (they only act when the
    /// machine's RAM holds the magic here).
    pub(crate) const OC762_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC762_MAGIC: u32 = 0x4f43_3736;

    /// Start a test machine: scrambled registers, fakes armed.
    pub(crate) fn oc762_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let r = machine(c, seed, salt, calls);
        c.bus.write32(OC762_CTRL, OC762_MAGIC);
        r
    }

    use crate::difftest::fakes;

    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    // cWorldPainterMan_AllocFiles: callees WPFile_dtor, WPFile_ctor, operator new, free.

    // cWorldPainterMan_SetFileData: callee WPFile_SetData.

    /// Gate word value: a test's fakes run only while their gate word holds it.
    pub(crate) const OC1549_MAGIC: u32 = 0x1549_c0de;

    /// A gated fake of one callee's override slot. With its gate word set, it
    /// logs the call to `target` and returns the word at `gate + mail` in v0;
    /// with the gate off it runs the body the slot held before.
    macro_rules! oc1549_gated_fake {
        ($fake:ident, $prev:ident, $gate:expr, $mail:expr, $gen:path, $target:expr) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $fake(c: &mut Cpu) {
                if c.bus.read32($gate) != OC1549_MAGIC {
                    return fakes::fall_back(c, &$prev, $gen);
                }
                fakes::fake_call(c, $target);
                c.g[V0][0] = c.bus.read32($gate + $mail) as u64;
            }
        };
    }
    pub(crate) use oc1549_gated_fake;

    // cWorldPainterMan_dtor's callees: WPFile_dtor, the free and the delete.

    // cWorldPainterMan_Update's callee WPFile_PollLoad (the poll is faked).

    // cWorldPainterMan_LoadFile's callee WPFile_BeginLoad (faked).

    /// Gate word of this module's gated fakes (in the machine's RAM).
    pub(crate) const OC1550_CTRL: u32 = DATA + 0x1_0000;

    pub(crate) const OC1550_MAGIC: u32 = 0x1550_c0de;

    pub(crate) static OC1550_PREV_CSTR_PLUS: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1550_PREV_STR_PLUS: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1550_PREV_ASYNC_LOAD: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1550_PREV_BX_DTOR: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1550_PREV_MEM_FREE: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1550_PREV_STATIC_INIT: AtomicUsize = AtomicUsize::new(0);

    pub(crate) fn oc1550_gated(c: &mut Cpu) -> bool {
        c.bus.read32(OC1550_CTRL) == OC1550_MAGIC
    }

    /// `cBXString_OpPlusCStrStr`: a logged fake while the gate is set.
    pub(crate) fn oc1550_fake_cstr_plus(c: &mut Cpu) {
        if !oc1550_gated(c) {
            return fakes::fall_back(c, &OC1550_PREV_CSTR_PLUS, ee::s10::f_003186d0__generated);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0031_86d0, ra);
    }

    /// `cBXString_OpPlusStrCStr`: a logged fake while the gate is set.
    pub(crate) fn oc1550_fake_str_plus(c: &mut Cpu) {
        if !oc1550_gated(c) {
            return fakes::fall_back(c, &OC1550_PREV_STR_PLUS, ee::s10::f_00318630__generated);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0031_8630, ra);
    }

    /// `cBXString` destructor: a logged fake while the gate is set.
    pub(crate) fn oc1550_fake_bx_dtor(c: &mut Cpu) {
        if !oc1550_gated(c) {
            return fakes::fall_back(c, &OC1550_PREV_BX_DTOR, ee::s10::f_00318260__generated);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0031_8260, ra);
    }

    /// `AsyncFile_Load`: a logged fake. Mailbox word +4 picks the handle: 1
    /// returns 0, 2 returns -1, anything else the fake's pointer (positive).
    pub(crate) fn oc1550_fake_async_load(c: &mut Cpu) {
        if !oc1550_gated(c) {
            return fakes::fall_back(c, &OC1550_PREV_ASYNC_LOAD, ee::s14::f_003df690__generated);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x003d_f690, ra);
        if c.pc == ra {
            match c.bus.read32(OC1550_CTRL + 4) {
                1 => c.g[V0][0] = 0,
                2 => c.g[V0][0] = u64::MAX,
                _ => {}
            }
        }
    }

    /// `EA_MemFree`: a logged fake while the gate is set.
    pub(crate) fn oc1550_fake_mem_free(c: &mut Cpu) {
        if !oc1550_gated(c) {
            return fakes::fall_back(c, &OC1550_PREV_MEM_FREE, ee::s10::f_00317e98__generated);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0031_7e98, ra);
    }

    /// `cWorldPainterMan_StaticInitDestroy`: a logged fake while the gate is set.
    pub(crate) fn oc1550_fake_static_init(c: &mut Cpu) {
        if !oc1550_gated(c) {
            return fakes::fall_back(c, &OC1550_PREV_STATIC_INIT, ee::s08::f_002bbc38__generated);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x002b_bc38, ra);
    }

    pub(crate) fn oc1550_install() {
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_003186D0),
            oc1550_fake_cstr_plus,
            &OC1550_PREV_CSTR_PLUS,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00318630),
            oc1550_fake_str_plus,
            &OC1550_PREV_STR_PLUS,
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003DF690),
            oc1550_fake_async_load,
            &OC1550_PREV_ASYNC_LOAD,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00318260),
            oc1550_fake_bx_dtor,
            &OC1550_PREV_BX_DTOR,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E98),
            oc1550_fake_mem_free,
            &OC1550_PREV_MEM_FREE,
        );
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002BBC38),
            oc1550_fake_static_init,
            &OC1550_PREV_STATIC_INIT,
        );
    }
}
