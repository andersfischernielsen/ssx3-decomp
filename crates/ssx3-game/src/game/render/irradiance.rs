//! `src/render/irradiance.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;

use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] =
    &[(0x0038_acd0, irradiance_load_811, "Irradiance_Load")];

// ---------------------------------------------------------------------------
// Render / FE.

// ---------------------------------------------------------------------------
// Irradiance_Load (0x0038acd0).
//
/// `void cIrradianceDataBase_Load(db)` (`Irradiance_Load`, 0x0038acd0): load the
/// irradiance file, allocate the index table (`count * 8`) and the sample array
/// (`count * 0xa0`), copy both from the file image and release the file buffer.
/// The normal entry, converted from the generated body
/// (a `match pc` / labelled-block body: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn irradiance_load_811(c: &mut Cpu) {
    // no resume points: the generated body ignores `c.pc` and always starts at the
    // entry, so every pc runs the body below (the guard is not needed).
    guest(c, |c| {
        'b_38ad90: {
            c.cycles += 45;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x60));
            c.g[A1][0] = 0x100;
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
            c.g[S0][0] = c.g[A0][0];
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x40));
            c.g[A0][0] = 0x490000;
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x30));
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x20));
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x10));
            c.sd(c.g[SP][0] as u32, c.g[RA][0]);
            c.g[RA][0] = sx(0x0038ad00);
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x2e68));
            call_ptr(c, 0x003e18c8, 0x0038ad00)?;
            c.sw(c.g[S0][0] as u32, c.g[V0][0]);
            c.g[S2][0] = 0xa0;
            c.g[A1][0] = 0x490000;
            c.g[S3][0] = sx((c.g[V0][0] as u32).wrapping_add(0x4));
            c.g[V1][0] = c.lw(c.g[V0][0] as u32);
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2e80));
            c.g[A2][0] = 0u64;
            c.g[A3][0] = 0u64;
            c.g[S1][0] = sx((c.g[V1][0] as u32) << 3);
            c.mult(0, 18, 3, 18);
            c.sw((c.g[S0][0] as u32).wrapping_add(0x4), c.g[V1][0]);
            c.g[RA][0] = sx(0x0038ad34);
            c.g[A0][0] = c.g[S1][0];
            call_ptr(c, 0x00317e30, 0x0038ad34)?;
            c.g[S4][0] = sx((c.g[S3][0] as u32).wrapping_add(c.g[S1][0] as u32));
            c.g[A1][0] = 0x490000;
            c.g[A3][0] = 0u64;
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2e90));
            c.g[A0][0] = c.g[S2][0];
            c.g[A2][0] = 0x2000000;
            c.g[RA][0] = sx(0x0038ad54);
            c.sw((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V0][0]);
            call_ptr(c, 0x00317e30, 0x0038ad54)?;
            c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xc));
            c.g[A1][0] = c.g[S3][0];
            c.g[A2][0] = c.g[S1][0];
            c.g[RA][0] = sx(0x0038ad68);
            c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
            call_ptr(c, 0x0041605c, 0x0038ad68)?;
            c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
            c.g[A1][0] = c.g[S4][0];
            c.g[RA][0] = sx(0x0038ad78);
            c.g[A2][0] = c.g[S2][0];
            call_ptr(c, 0x0041605c, 0x0038ad78)?;
            c.g[A0][0] = c.lw(c.g[S0][0] as u32);
            let t = c.g[A0][0] == 0u64;
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
            if t {
                break 'b_38ad90;
            } else {
                c.cycles += 3;
                c.g[RA][0] = sx(0x0038ad8c);
                call_ptr(c, 0x00317e98, 0x0038ad8c)?;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                break 'b_38ad90;
            }
        }
        c.cycles += 7;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
        c.pc = t;
        return Ok(());
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;
    use crate::difftest::fakes::machine;
    pub(crate) use crate::game::ui::uiengine::tests::oc811_install_fakes;

    use crate::difftest::DATA;

    use ssx3_ee as ee;

    use crate::difftest::fakes::LOG_RESULTS;

    pub(crate) use crate::game::ui::uiengine::tests::OC811_CTRL;
    pub(crate) use crate::game::ui::uiengine::tests::OC811_MAGIC;
    pub(crate) use crate::game::ui::uiengine::tests::OC811_MAIL;

    /// Irradiance_Load: the loader, both allocations, both copies and the
    /// release of the file buffer (skipped when the loader returns 0), with
    /// the callees faked; fake call n unwinds on some seeds.
    #[test]
    fn irradiance_load_matches() {
        oc811_install_fakes();
        check(
            ee::s12::f_0038acd0__generated,
            irradiance_load_811,
            48,
            &|c, seed| {
                let mut r = machine(c, seed, 0x0038_acd0, 6);
                c.pc = 0x0038_acd0;
                c.bus.write32(OC811_CTRL, OC811_MAGIC);
                c.bus.write32(OC811_MAIL, (seed % 4 == 0) as u32);
                let file = DATA + 0x1000;
                c.bus.write32(file, r.next_u32() % 7);
                c.bus.write32(LOG_RESULTS, file);
                c.g[A0][0] = DATA as u64;
                for w in 0..4 {
                    c.bus.write32(DATA + 4 * w, r.next_u32());
                }
            },
        );
    }
}
