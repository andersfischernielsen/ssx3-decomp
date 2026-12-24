//! `src/bx/memblockman.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;

use ssx3_ee_rt::funcs::GuestFn;

#[cfg(test)]
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Pool allocator.

/// `gp`-relative offsets of the pool free-list heads, smallest first.
pub(crate) mod pool {}

/// `gp`-relative globals used here.
pub(crate) mod g {}

/// Cross-shard call targets (the generator emits `call_indirect` for them).
pub(crate) mod table {}

// ---------------------------------------------------------------------------
// Memory manager.

// ---------------------------------------------------------------------------
// VU0 context.

// ---------------------------------------------------------------------------
// SSXApp_SetMainThreadPriority / PS2ExecMan_v14.

// ---------------------------------------------------------------------------
// Engine and input.

// ---------------------------------------------------------------------------
// Misc small leaves.

// ---------------------------------------------------------------------------
// VU0 helper.

// ---------------------------------------------------------------------------
// PS2ExecMan_VBlankEndIntc (0x31a490)

pub(crate) mod cd_tray {}

// ---------------------------------------------------------------------------
// PS2ExecMan_WaitFrame (0x31aa58)

// -- 0x0031abd0 PS2ExecMan_VBlankSignal --------------------------------------

// ---------------------------------------------------------------------------
// ssx_IopInit (0x319610)

// ---------------------------------------------------------------------------
// ssx_UnloadIopModule (0x319790)

// ---------------------------------------------------------------------------
// ssx_ExitMsifRpc (0x319800)

// ---------------------------------------------------------------------------
// ssx_IopReboot (0x319820)

// ---------------------------------------------------------------------------
// 0x003198a0 ssx_PowerOffThread
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// 0x00319910 ssx_PowerOffSignalSema
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// 0x0031ab30 PS2ExecMan_RunCallbackSync
// ---------------------------------------------------------------------------

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::fakes;

    use crate::difftest::DATA;
    use crate::difftest::Rng;

    // ------------------------------------------------------------- engine

    // ---------------------------------------------------------- memory / UI

    // ------------------------------------------------------------- VU0 unit

    // -- 0x0031abd0 PS2ExecMan_VBlankSignal ------------------------------------

    /// The graphics manager and its tables in the graphics tests.
    pub(crate) const OC689_GFX: u32 = DATA + 0x0001_0000;

    pub(crate) fn oc689_put_cstr(c: &mut Cpu, addr: u32, s: &[u8]) {
        for (i, b) in s.iter().enumerate() {
            c.bus.write8(addr + i as u32, *b);
        }
        c.bus.write8(addr + s.len() as u32, 0);
    }

    /// The fixture of `PS2GraphicsMan_BuildDisplayModeTable`: the built-in
    /// table at `0x44b440` (8 modes) with sizes and depth fields.
    #[allow(dead_code)]
    pub(crate) fn oc689_build_table_setup(c: &mut Cpu, seed: u32) -> Rng {
        let mut r = fakes::machine(c, seed, 0x0689_000b, 16);
        c.pc = 0x0037_bb10;
        c.g[A0][0] = OC689_GFX as u64;
        oc689_put_cstr(c, 0x0049_28e8, b"%d %d %d");
        for i in 0..8u32 {
            let m = 0x0044_b440 + 0xa4 * i;
            c.bus
                .write32(m + 0x88, [640, 512, 320][(r.next_u32() % 3) as usize]);
            c.bus
                .write32(m + 0x8c, [448, 480, 240][(r.next_u32() % 3) as usize]);
            let big = r.next_u32() % 4 != 0;
            c.bus.write32(
                m + 0x90,
                if big {
                    0x3b + r.next_u32() % 8
                } else {
                    r.next_u32() % 4
                },
            );
            c.bus.write32(
                m + 0x94,
                if big {
                    0x3b + r.next_u32() % 8
                } else {
                    r.next_u32() % 3
                },
            );
            c.bus.write32(m + 0x98, r.next_u32() % 0x40);
        }
        r
    }

    macro_rules! oc1486_fakes {
        ($($name:ident, $addr:expr, $slot:path, $gen:path;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(OC1486_CTRL) != OC1486_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($name), $gen);
                    }
                    fakes::fake_call(c, $addr);
                }
            )*
        };
    }

    oc1486_fakes! {}

    // sceSifInitRpc

    // sceSifInitIopHeap

    // sceCdInit

    // sceCdMmode

    // sceFsReset

    // sceSifMExitRpc

    // sceSifStopModule

    // sceSifUnloadModule

    // ssx_BuildModulePath
}
