//! `src/util/locale.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;
use crate::call::call_ptr;
use crate::call::guest;
use crate::call::Frame;
pub(crate) use crate::game::fe::feasyncfile::p as p_5;
use crate::guest::Addr;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// Direct and cross-shard callees, by guest address.
pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Locale.

// ---------------------------------------------------------------------------
// Front-end states.

/// `void FELocale_LoadTable(self, int lang)` (0x1959a8): lazily create the
/// locale file object for a language index.
pub fn fe_locale_load_table(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 8;
        let frame = Frame::open(c, 0x40);
        c.g[A1][0] = sx(r32(c, A1) << 24);
        frame.save(c, S0, 0x30);
        frame.save(c, S1, 0x20);
        c.g[S0][0] = sx(((r32(c, A1) as i32) >> 24) as u32);
        frame.save(c, S2, 0x10);
        let negative = (c.g[S0][0] as i64) < 0;
        frame.save_ra(c, 0);
        // The negative and the allocating paths both fall through to the
        // `+1` at the join; only a non-null existing entry skips it.
        let mut one = true;
        if !negative {
            c.cycles += 6;
            c.g[V1][0] = sx(p_5(r32(c, A0), 8));
            c.g[S2][0] = sx(r32(c, S0) << 2);
            c.g[S1][0] = sx(p_5(r32(c, V1), r32(c, S2)));
            c.g[V0][0] = Addr(r32(c, S1)).lw(c);
            if c.g[V0][0] == 0 {
                c.cycles += 21;
                c.g[A1][0] = sx(0x0046_03f0);
                c.g[A0][0] = 0x14;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
                call_ptr(c, 0x0031_7d70, 0x001959f8)?;
                c.g[V1][0] = sx(0x0044_0000);
                c.g[A0][0] = sx(0x0044_0000);
                Addr(r32(c, S1)).sw(c, c.g[V0][0]);
                c.g[V1][0] = sx(r32(c, V1).wrapping_add(0x1138));
                c.g[A0][0] = sx(r32(c, A0).wrapping_add(0x1188));
                c.g[V1][0] = sx(p_5(r32(c, S2), r32(c, V1)));
                c.g[A0][0] = sx(p_5(r32(c, S0), r32(c, A0)));
                c.g[A1][0] = Addr(r32(c, V1)).lw(c);
                c.g[A2][0] = Addr(r32(c, A0)).lb(c);
                c.g[A3][0] = sx(0xffff_ffff);
                c.g[A0][0] = c.g[V0][0];
                Addr(r32(c, V0)).sb(c, c.g[A3][0]);
                Addr(p_5(r32(c, V0), 4)).sw(c, 0);
                Addr(p_5(r32(c, V0), 0xc)).sw(c, 0);
                call_ptr(c, 0x002c_6e98, 0x00195a34)?;
            } else {
                one = false;
            }
        }
        if one {
            c.cycles += 1;
        }
        frame.restore(c, S0, 0x30);
        c.cycles += 5;
        frame.restore(c, S1, 0x20);
        frame.restore(c, S2, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// FE locale.

// ---------------------------------------------------------------------------
// cFEStateAudioOptions_Init (0x0000196148).

#[cfg(test)]
pub(crate) mod tests {

    /// Gate word value: a test's fakes run only while their gate word holds it.
    pub(crate) const OC1498_MAGIC: u32 = 0x1498_c0de;

    /// A gated fake of one callee's override slot. With its gate word set, it
    /// logs the call to `target` (returning to `ra`) and returns the word at
    /// `gate + mail` in v0; with the gate off it runs the body the slot held
    /// before.
    macro_rules! oc1498_gated_fake {
        ($fake:ident, $prev:ident, $gate:expr, $mail:expr, $gen:path, $target:expr) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $fake(c: &mut Cpu) {
                if c.bus.read32($gate) != OC1498_MAGIC {
                    return fakes::fall_back(c, &$prev, $gen);
                }
                fakes::fake_call(c, $target);
                c.g[V0][0] = c.bus.read32($gate + $mail) as u64;
            }
        };
    }
    pub(crate) use oc1498_gated_fake;

    // FELocale_v03: callees UnloadAllTables, LoadTable, LoadFETables, LoadGameTables.
}
