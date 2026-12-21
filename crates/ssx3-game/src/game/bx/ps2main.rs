//! `src/bx/ps2main.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Callee;

use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// 4x4 adjugate.

// ---------------------------------------------------------------------------
// Mat4_Determinant (0x31b178)
// ---------------------------------------------------------------------------

/// `ssx_main` (0x0031af80): hand port of the whole resumable body (every entry
/// of the generated `match pc`, so a resume after an unwound callee or event
/// continues natively). Every register, cycle and call is kept.
pub fn ssx_main(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        // The main body charges all 34 cycles up front (the `__entries` twin
        // charges them block by block); a body entered at the start does the same.
        let mut pre = false;
        loop {
            match pc {
                0x0031af80 => {
                    c.cycles += 34;
                    pre = true;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x40));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[S1][0] = c.g[A0][0];
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.sd(c.g[SP][0] as u32, c.g[RA][0]);
                    c.g[RA][0] = sx(0x0031afa0);
                    c.g[S2][0] = c.g[A1][0];
                    call_ptr(c, 0x0040fc90, 0x0031afa0)?;
                    pc = 0x0031afa0;
                    continue;
                }
                0x0031afa0 => {
                    if !pre {
                        c.cycles += 2;
                    }
                    c.g[RA][0] = sx(0x0031afa8);
                    Callee {
                        addr: 0x0031adb0,
                        f: ee::s10::ssx_SystemInit,
                    }
                    .call(c, 0x0031afa8)?;
                    pc = 0x0031afa8;
                    continue;
                }
                0x0031afa8 => {
                    if !pre {
                        c.cycles += 7;
                    }
                    c.g[A1][0] = 0x490000;
                    c.g[A0][0] = 0x10000;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2518));
                    c.g[A2][0] = 0u64;
                    c.g[A3][0] = 0u64;
                    c.g[RA][0] = sx(0x0031afc4);
                    c.g[A0][0] = c.g[A0][0] | 0x42c0;
                    Callee {
                        addr: 0x00317d70,
                        f: ee::s10::EA_MemAllocNamed,
                    }
                    .call(c, 0x0031afc4)?;
                    pc = 0x0031afc4;
                    continue;
                }
                0x0031afc4 => {
                    if !pre {
                        c.cycles += 3;
                    }
                    c.g[S0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x0031afd0);
                    c.g[A0][0] = c.g[S0][0];
                    Callee {
                        addr: 0x00317458,
                        f: ee::s10::PS2ExecMan_ctor,
                    }
                    .call(c, 0x0031afd0)?;
                    pc = 0x0031afd0;
                    continue;
                }
                0x0031afd0 => {
                    if !pre {
                        c.cycles += 8;
                    }
                    c.g[V1][0] = 0x490000;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x2a74));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x2498));
                    c.g[A1][0] = c.g[S0][0];
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V1][0]);
                    c.g[A2][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x0031aff0);
                    c.g[A3][0] = c.g[S2][0];
                    Callee {
                        addr: 0x00316d60,
                        f: ee::s10::App_Run_MainLoop,
                    }
                    .call(c, 0x0031aff0)?;
                    pc = 0x0031aff0;
                    continue;
                }
                0x0031aff0 => {
                    if !pre {
                        c.cycles += 6;
                    }
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x0031af80, 0x0031b008);
                    return Ok(());
                }
            }
        }
    });
}

// ---------------------------------------------------------------------------
// 0x0031adb0 ssx_SystemInit
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// 0x0031b008 ssx_LoadExecPS2
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// 0x0031b9b0 Quat_RotateTowards
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// 0x0031bcb0 Quat_Slerp
// ---------------------------------------------------------------------------

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::fakes;

    use crate::difftest::RA as TEST_RA;
    use crate::difftest::SP as TEST_SP;

    pub(crate) use crate::game::util::menu::tests::oc1564_install;
    pub(crate) use crate::game::util::menu::tests::oc1564_machine;

    /// `ssx_main(argc, argv)`: the program entry; initialises the system,
    /// builds the `PS2ExecMan` and runs the application main loop. Entries:
    /// the start and every return point after a call.
    #[test]
    fn ssx_main_matches() {
        oc1564_install();
        const ENTRIES: [u32; 6] = [
            0x0031_af80,
            0x0031_afa0,
            0x0031_afa8,
            0x0031_afc4,
            0x0031_afd0,
            0x0031_aff0,
        ];
        fakes::covered(ee::s10::f_0031af80__generated, ssx_main, 60, &|c, seed| {
            oc1564_machine(c, seed, 0x0031_af80, 5, false);
            let entry = ENTRIES[(seed % 6) as usize];
            if entry != 0x0031_af80 {
                c.bus.write64(TEST_SP, TEST_RA as u64);
            }
            c.pc = entry;
        });
    }

    // Callees of the ports, in the shard they generate to.
}
